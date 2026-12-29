//! Non-blocking in-memory event distribution and replay.

use std::{
    collections::{HashSet, VecDeque, hash_map::RandomState},
    hash::BuildHasher,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, params};
use tokio::sync::broadcast;

use crate::{DomainEvent, EventDraft, EventType};

pub const DEFAULT_RING_CAPACITY: usize = 10_000;
const DEFAULT_SUBSCRIBER_CAPACITY: usize = 1_024;
const PERSISTENCE_QUEUE_CAPACITY: usize = 65_536;
const PERSISTENCE_BATCH_SIZE: usize = 512;
const CLEANUP_BATCH_SIZE: u64 = 10_000;
const MAX_CLEANUP_CHUNKS: usize = 8;

#[derive(Clone, Copy, Debug)]
pub struct EventPersistencePolicy {
    pub max_size_bytes: u64,
    pub max_events: u64,
    pub cleanup_interval: Duration,
    pub transaction_retention: Duration,
    pub register_read_retention: Duration,
    pub critical_retention: Duration,
    pub register_read_sample_rate: u64,
}

impl Default for EventPersistencePolicy {
    fn default() -> Self {
        Self {
            max_size_bytes: 1_024 * 1_024 * 1_024,
            max_events: 1_000_000,
            cleanup_interval: Duration::from_secs(60),
            transaction_retention: Duration::from_secs(24 * 60 * 60),
            register_read_retention: Duration::from_secs(60 * 60),
            critical_retention: Duration::from_secs(30 * 24 * 60 * 60),
            register_read_sample_rate: 100,
        }
    }
}

struct PersistedEvent {
    event_id: u64,
    timestamp_wall_ns: u64,
    event_type: String,
    event_json: String,
}

enum PersistenceMessage {
    Event(PersistedEvent),
    /// Carries the last assigned event ID, also when that event was dropped.
    Shutdown(u64),
}

#[derive(Default)]
struct PersistenceHealth {
    dropped_events: AtomicU64,
    failed_batches: AtomicU64,
}

/// Snapshot of `SQLite` persistence health. Telemetry loss never stops the simulator.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PersistenceStatus {
    pub enabled: bool,
    pub dropped_events: u64,
    pub failed_batches: u64,
}

impl PersistenceStatus {
    #[must_use]
    pub const fn degraded(&self) -> bool {
        self.dropped_events > 0 || self.failed_batches > 0
    }
}

struct PersistenceWorker {
    sender: SyncSender<PersistenceMessage>,
    handle: Mutex<Option<JoinHandle<()>>>,
    last_event_id: AtomicU64,
    health: Arc<PersistenceHealth>,
}

fn write_batch(
    connection: &mut Connection,
    pending: &[PersistedEvent],
    policy: EventPersistencePolicy,
) -> Result<(), rusqlite::Error> {
    let transaction = connection.transaction()?;
    {
        let mut statement = transaction.prepare_cached(
            "INSERT INTO domain_events(event_id, timestamp_wall_ns, event_type, event_json)
             VALUES (?1, ?2, ?3, ?4)",
        )?;
        for event in pending {
            let persist_payload = event.event_type != "register_read"
                || event.event_id % policy.register_read_sample_rate.max(1) == 0;
            if persist_payload {
                statement.execute(params![
                    i64::try_from(event.event_id).unwrap_or(i64::MAX),
                    i64::try_from(event.timestamp_wall_ns).unwrap_or(i64::MAX),
                    event.event_type,
                    event.event_json
                ])?;
            }
            write_meta(
                &transaction,
                "last_event_id",
                i64::try_from(event.event_id).unwrap_or(i64::MAX),
            )?;
        }
    }
    transaction.commit()
}

fn write_meta(connection: &Connection, key: &str, value: i64) -> Result<(), rusqlite::Error> {
    connection
        .prepare_cached(
            "INSERT INTO event_store_meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )?
        .execute(params![key, value])?;
    Ok(())
}

fn read_meta(connection: &Connection, key: &str) -> Result<Option<i64>, rusqlite::Error> {
    connection
        .query_row(
            "SELECT value FROM event_store_meta WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()
}

/// Marks the store as closed after its last assigned event ID.
fn close_store(connection: &mut Connection, last_event_id: u64) -> Result<(), rusqlite::Error> {
    let last_event_id = i64::try_from(last_event_id).unwrap_or(i64::MAX);
    let transaction = connection.transaction()?;
    write_meta(&transaction, "last_event_id", last_event_id)?;
    write_meta(&transaction, "closed_at_event_id", last_event_id)?;
    transaction.commit()
}

/// Returns the stored stream ID, or stores a new one when event IDs could be
/// used twice: a store that was not closed may have lost its newest events.
fn open_stream(connection: &mut Connection, last_event_id: u64) -> Result<i64, rusqlite::Error> {
    // The mark must be gone from the disk before the first new event is sent.
    connection.execute_batch("PRAGMA synchronous=FULL;")?;
    let transaction = connection.transaction()?;
    let closed_at = read_meta(&transaction, "closed_at_event_id")?;
    let continues = closed_at.is_some_and(|id| u64::try_from(id) == Ok(last_event_id));
    let stream_id = match read_meta(&transaction, "stream_id")? {
        Some(stream_id) if continues => stream_id,
        _ => {
            let stream_id = random_stream_id();
            write_meta(&transaction, "stream_id", stream_id)?;
            stream_id
        }
    };
    transaction.execute(
        "DELETE FROM event_store_meta WHERE key = 'closed_at_event_id'",
        [],
    )?;
    transaction.commit()?;
    connection.execute_batch("PRAGMA synchronous=NORMAL;")?;
    Ok(stream_id)
}

/// The standard library seeds each `RandomState` from the operating system.
fn random_stream_id() -> i64 {
    RandomState::new().hash_one(SystemTime::now()).cast_signed()
}

fn format_stream_id(stream_id: i64) -> String {
    format!("{stream_id:016x}")
}

impl PersistenceWorker {
    fn start(connection: Connection, policy: EventPersistencePolicy, last_event_id: u64) -> Self {
        let (sender, receiver) = mpsc::sync_channel(PERSISTENCE_QUEUE_CAPACITY);
        let health = Arc::new(PersistenceHealth::default());
        let worker_health = Arc::clone(&health);
        let handle = thread::Builder::new()
            .name("vds-event-persistence".to_owned())
            .spawn(move || {
                let mut connection = connection;
                let mut pending = Vec::with_capacity(PERSISTENCE_BATCH_SIZE);
                let mut last_cleanup = std::time::Instant::now();
                loop {
                    let mut shutdown = None;
                    match receiver.recv() {
                        Ok(PersistenceMessage::Event(event)) => pending.push(event),
                        Ok(PersistenceMessage::Shutdown(last_id)) => shutdown = Some(last_id),
                        Err(_) => break,
                    }
                    while pending.len() < PERSISTENCE_BATCH_SIZE {
                        match receiver.try_recv() {
                            Ok(PersistenceMessage::Event(event)) => pending.push(event),
                            Ok(PersistenceMessage::Shutdown(last_id)) => {
                                shutdown = Some(last_id);
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                    if !pending.is_empty() {
                        if let Err(error) = write_batch(&mut connection, &pending, policy) {
                            worker_health.failed_batches.fetch_add(1, Ordering::Relaxed);
                            worker_health.dropped_events.fetch_add(
                                u64::try_from(pending.len()).unwrap_or(u64::MAX),
                                Ordering::Relaxed,
                            );
                            tracing_stderr(&format!("event persistence batch failed: {error}"));
                        }
                        pending.clear();
                    }
                    if last_cleanup.elapsed() >= policy.cleanup_interval {
                        if let Err(error) = cleanup_events(&mut connection, policy) {
                            worker_health.failed_batches.fetch_add(1, Ordering::Relaxed);
                            tracing_stderr(&format!("event retention cleanup failed: {error}"));
                        }
                        last_cleanup = std::time::Instant::now();
                    }
                    if let Some(last_id) = shutdown {
                        if let Err(error) = close_store(&mut connection, last_id) {
                            tracing_stderr(&format!("closing the event store failed: {error}"));
                        }
                        break;
                    }
                }
            })
            .expect("event persistence worker should start");
        Self {
            sender,
            handle: Mutex::new(Some(handle)),
            last_event_id: AtomicU64::new(last_event_id),
            health,
        }
    }

    /// Queues one event without ever blocking; overflow is counted and dropped.
    fn persist(&self, event: &DomainEvent) {
        self.last_event_id.store(event.event_id, Ordering::Relaxed);
        let Ok(event_json) = serde_json::to_string(event) else {
            self.health.dropped_events.fetch_add(1, Ordering::Relaxed);
            return;
        };
        let message = PersistenceMessage::Event(PersistedEvent {
            event_id: event.event_id,
            timestamp_wall_ns: event.timestamp_wall_ns,
            event_type: event.event_type.as_str().to_owned(),
            event_json,
        });
        match self.sender.try_send(message) {
            Ok(()) => {}
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
                self.health.dropped_events.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    fn status(&self) -> PersistenceStatus {
        PersistenceStatus {
            enabled: true,
            dropped_events: self.health.dropped_events.load(Ordering::Relaxed),
            failed_batches: self.health.failed_batches.load(Ordering::Relaxed),
        }
    }
}

/// Reads a non-negative `SQLite` integer as `u64` (`rusqlite` no longer maps `u64`).
fn read_u64(row: &rusqlite::Row<'_>) -> rusqlite::Result<u64> {
    let value: i64 = row.get(0)?;
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(0, value))
}

fn tracing_stderr(message: &str) {
    eprintln!("vds-events: {message}");
}

fn cutoff_ns(retention: Duration) -> i64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let cutoff = now.saturating_sub(retention.as_nanos());
    i64::try_from(cutoff).unwrap_or(i64::MAX)
}

fn delete_chunk(
    connection: &Connection,
    predicate: &str,
    cutoff: i64,
) -> Result<usize, rusqlite::Error> {
    connection.execute(
        &format!(
            "DELETE FROM domain_events WHERE event_id IN (
               SELECT event_id FROM domain_events
               WHERE {predicate} AND timestamp_wall_ns < ?1
               ORDER BY event_id LIMIT ?2
             )"
        ),
        params![
            cutoff,
            i64::try_from(CLEANUP_BATCH_SIZE).unwrap_or(i64::MAX)
        ],
    )
}

fn delete_expired(
    connection: &Connection,
    predicate: &str,
    cutoff: i64,
) -> Result<(), rusqlite::Error> {
    let cleanup_batch_size = usize::try_from(CLEANUP_BATCH_SIZE).unwrap_or(usize::MAX);
    for _ in 0..MAX_CLEANUP_CHUNKS {
        if delete_chunk(connection, predicate, cutoff)? < cleanup_batch_size {
            break;
        }
    }
    Ok(())
}

fn cleanup_events(
    connection: &mut Connection,
    policy: EventPersistencePolicy,
) -> Result<(), rusqlite::Error> {
    let transaction = connection.transaction()?;
    delete_expired(
        &transaction,
        "event_type = 'register_read'",
        cutoff_ns(policy.register_read_retention),
    )?;
    delete_expired(
        &transaction,
        "event_type IN ('transaction_started', 'transaction_completed', 'operation_started', 'operation_completed', 'signal_changed')",
        cutoff_ns(policy.transaction_retention),
    )?;
    delete_expired(
        &transaction,
        "event_type NOT IN ('register_read', 'transaction_started', 'transaction_completed', 'operation_started', 'operation_completed', 'signal_changed')",
        cutoff_ns(policy.critical_retention),
    )?;
    let count = transaction.query_row("SELECT COUNT(*) FROM domain_events", [], |row| {
        read_u64(row)
    })?;
    let mut overflow = count.saturating_sub(policy.max_events);
    for _ in 0..MAX_CLEANUP_CHUNKS {
        if overflow == 0 {
            break;
        }
        let requested = overflow.min(CLEANUP_BATCH_SIZE);
        let deleted = transaction.execute(
            "DELETE FROM domain_events WHERE event_id IN (
               SELECT event_id FROM domain_events ORDER BY event_id LIMIT ?1
             )",
            [i64::try_from(requested).unwrap_or(i64::MAX)],
        )? as u64;
        overflow = overflow.saturating_sub(deleted);
        if deleted < requested {
            break;
        }
    }
    let page_count = transaction.query_row("PRAGMA page_count", [], read_u64)?;
    let freelist_count = transaction.query_row("PRAGMA freelist_count", [], read_u64)?;
    let page_size = transaction.query_row("PRAGMA page_size", [], read_u64)?;
    let logical_size = page_count
        .saturating_sub(freelist_count)
        .saturating_mul(page_size);
    if logical_size > policy.max_size_bytes {
        transaction.execute(
            "DELETE FROM domain_events WHERE event_id IN (
               SELECT event_id FROM domain_events ORDER BY event_id LIMIT ?1
             )",
            [i64::try_from(CLEANUP_BATCH_SIZE).unwrap_or(i64::MAX)],
        )?;
    }
    transaction.commit()?;
    if logical_size > policy.max_size_bytes {
        connection.execute_batch(
            "PRAGMA wal_checkpoint(TRUNCATE);
             PRAGMA incremental_vacuum(1000);",
        )?;
    }
    Ok(())
}

impl Drop for PersistenceWorker {
    fn drop(&mut self) {
        let last_event_id = self.last_event_id.load(Ordering::Relaxed);
        let _ = self
            .sender
            .send(PersistenceMessage::Shutdown(last_event_id));
        if let Some(handle) = self
            .handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = handle.join();
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct EventFilter {
    pub event_types: Option<HashSet<EventType>>,
    pub device_id: Option<String>,
    pub scenario_run_id: Option<String>,
}

impl EventFilter {
    fn matches(&self, event: &DomainEvent) -> bool {
        self.event_types
            .as_ref()
            .is_none_or(|types| types.contains(&event.event_type))
            && self
                .device_id
                .as_ref()
                .is_none_or(|id| event.device_id.as_ref() == Some(id))
            && self
                .scenario_run_id
                .as_ref()
                .is_none_or(|id| event.scenario_run_id.as_ref() == Some(id))
    }
}

pub struct EventBus {
    stream_id: String,
    next_id: AtomicU64,
    capacity: usize,
    events: Arc<Mutex<VecDeque<Arc<DomainEvent>>>>,
    sender: broadcast::Sender<Arc<DomainEvent>>,
    persistence: Option<PersistenceWorker>,
}

impl EventBus {
    #[must_use]
    /// Creates a bounded event bus.
    ///
    /// # Panics
    /// Panics when either capacity is zero.
    pub fn new(capacity: usize, subscriber_capacity: usize) -> Self {
        assert!(capacity > 0, "event ring capacity must be positive");
        assert!(
            subscriber_capacity > 0,
            "subscriber capacity must be positive"
        );
        let (sender, _) = broadcast::channel(subscriber_capacity);
        Self {
            stream_id: format_stream_id(random_stream_id()),
            next_id: AtomicU64::new(1),
            capacity,
            events: Arc::new(Mutex::new(VecDeque::with_capacity(capacity))),
            sender,
            persistence: None,
        }
    }

    /// Opens a SQLite-backed event bus and restores the newest retained events.
    ///
    /// # Errors
    /// Returns an error when the database cannot be opened, initialized, or read.
    ///
    /// # Panics
    /// Panics when either capacity is zero.
    pub fn persistent(
        path: impl AsRef<Path>,
        capacity: usize,
        subscriber_capacity: usize,
    ) -> Result<Self, rusqlite::Error> {
        Self::persistent_with_policy(
            path,
            capacity,
            subscriber_capacity,
            EventPersistencePolicy::default(),
        )
    }

    /// Opens a SQLite-backed event bus with an explicit retention and sampling policy.
    ///
    /// # Errors
    /// Returns an error when the database cannot be opened, initialized, or read.
    ///
    /// # Panics
    /// Panics when either the event ring capacity or subscriber capacity is zero.
    pub fn persistent_with_policy(
        path: impl AsRef<Path>,
        capacity: usize,
        subscriber_capacity: usize,
        policy: EventPersistencePolicy,
    ) -> Result<Self, rusqlite::Error> {
        assert!(capacity > 0, "event ring capacity must be positive");
        assert!(
            subscriber_capacity > 0,
            "subscriber capacity must be positive"
        );
        let mut connection = Connection::open(path)?;
        connection.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             CREATE TABLE IF NOT EXISTS domain_events (
               event_id INTEGER PRIMARY KEY,
               timestamp_wall_ns INTEGER NOT NULL,
               event_type TEXT NOT NULL DEFAULT '',
               event_json TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS event_store_meta (
               key TEXT PRIMARY KEY,
               value INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_domain_events_wall_time
               ON domain_events(timestamp_wall_ns);",
        )?;
        connection.execute(
            "CREATE INDEX IF NOT EXISTS idx_domain_events_type_time
             ON domain_events(event_type, timestamp_wall_ns)",
            [],
        )?;
        let mut statement = connection.prepare(
            "SELECT event_json FROM domain_events
             ORDER BY event_id DESC LIMIT ?1",
        )?;
        let rows = statement.query_map([i64::try_from(capacity).unwrap_or(i64::MAX)], |row| {
            row.get::<_, String>(0)
        })?;
        let mut restored = rows
            .filter_map(Result::ok)
            .filter_map(|json| serde_json::from_str::<DomainEvent>(&json).ok())
            .collect::<Vec<_>>();
        restored.reverse();
        let maximum_id = connection.query_row(
            "SELECT MAX(
               COALESCE((SELECT MAX(event_id) FROM domain_events), 0),
               COALESCE((SELECT value FROM event_store_meta WHERE key = 'last_event_id'), 0)
             )",
            [],
            read_u64,
        )?;
        let next_id = maximum_id.saturating_add(1);
        let (sender, _) = broadcast::channel(subscriber_capacity);
        drop(statement);
        // Without the stored ID every client resyncs, which is always safe.
        let stream_id = open_stream(&mut connection, maximum_id).unwrap_or_else(|error| {
            tracing_stderr(&format!("event stream ID is not stored: {error}"));
            random_stream_id()
        });
        Ok(Self {
            stream_id: format_stream_id(stream_id),
            next_id: AtomicU64::new(next_id),
            capacity,
            events: Arc::new(Mutex::new(restored.into_iter().map(Arc::new).collect())),
            sender,
            persistence: Some(PersistenceWorker::start(connection, policy, maximum_id)),
        })
    }

    #[must_use]
    /// Assigns an ID, retains, and broadcasts one domain event without waiting.
    ///
    /// # Panics
    /// Panics only if the process exhausts the `u64` event ID space.
    pub fn publish(&self, draft: EventDraft) -> Arc<DomainEvent> {
        let mut events = self
            .events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let id = self
            .next_id
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .expect("domain event ID space exhausted");
        let event = Arc::new(DomainEvent::from_draft(id, draft));
        if let Some(persistence) = &self.persistence {
            persistence.persist(event.as_ref());
        }
        if events.len() == self.capacity {
            events.pop_front();
        }
        events.push_back(Arc::clone(&event));
        // Sending while the ring lock is held preserves the same total order in
        // replay storage and live delivery. Broadcast send is synchronous and
        // never waits for subscribers.
        let _ = self.sender.send(Arc::clone(&event));
        drop(events);
        event
    }

    /// Reports persistence health; in-memory buses are never degraded.
    #[must_use]
    pub fn persistence_status(&self) -> PersistenceStatus {
        self.persistence
            .as_ref()
            .map_or_else(PersistenceStatus::default, PersistenceWorker::status)
    }

    /// Identifies the event ID sequence. It changes whenever the IDs restart, and
    /// stays the same while they continue in a store that was closed properly.
    #[must_use]
    pub fn stream_id(&self) -> &str {
        &self.stream_id
    }

    #[must_use]
    pub fn events_after(&self, event_id: u64) -> Vec<Arc<DomainEvent>> {
        self.events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|event| event.event_id > event_id)
            .cloned()
            .collect()
    }

    /// Replays the retained events after `after_event_id`, then follows live ones.
    ///
    /// Zero stands for a new consumer. An ID that this bus has not assigned yet
    /// comes from an earlier bus whose IDs were not stored: the subscription
    /// reports a gap and starts at the oldest retained event.
    #[must_use]
    pub fn subscribe_from(&self, after_event_id: u64) -> EventSubscription {
        self.subscribe_filtered(after_event_id, EventFilter::default())
    }

    /// Like [`Self::subscribe_from`], for a consumer that knows the stream of its
    /// cursor. Any other stream reports a gap with `ids_restarted`. An empty
    /// `stream_id` stands for an unknown stream, which only a new consumer may have.
    #[must_use]
    pub fn subscribe_in_stream(&self, stream_id: &str, after_event_id: u64) -> EventSubscription {
        let new_consumer = stream_id.is_empty() && after_event_id == 0;
        let other_stream = stream_id != self.stream_id && !new_consumer;
        self.subscribe(after_event_id, other_stream, EventFilter::default())
    }

    #[must_use]
    pub fn subscribe_filtered(
        &self,
        after_event_id: u64,
        filter: EventFilter,
    ) -> EventSubscription {
        self.subscribe(after_event_id, false, filter)
    }

    fn subscribe(
        &self,
        after_event_id: u64,
        other_stream: bool,
        filter: EventFilter,
    ) -> EventSubscription {
        let receiver = self.sender.subscribe();
        let ring = self
            .events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // IDs are assigned while the ring is locked, so this one is not in use yet.
        let next_id = self.next_id.load(Ordering::Relaxed);
        // An empty ring can also mean that the store deleted all events.
        let resume_event_id = ring.front().map_or(next_id, |event| event.event_id);
        let (last_event_id, gap) = if other_stream || after_event_id >= next_id {
            let gap = EventGap {
                after_event_id,
                resume_event_id,
                ids_restarted: true,
            };
            (resume_event_id.saturating_sub(1), Some(gap))
        } else {
            let gap = gap_before(resume_event_id, after_event_id).filter(|_| after_event_id > 0);
            (after_event_id, gap)
        };
        let replay = ring
            .iter()
            .filter(|event| event.event_id > last_event_id && filter.matches(event))
            .cloned()
            .collect();
        drop(ring);
        EventSubscription {
            replay,
            receiver,
            ring: Arc::clone(&self.events),
            last_event_id,
            filter,
            gap,
        }
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(DEFAULT_RING_CAPACITY, DEFAULT_SUBSCRIBER_CAPACITY)
    }
}

/// A break in the event sequence of a consumer that the ring could not fill.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EventGap {
    /// Last event ID the consumer saw before the break.
    pub after_event_id: u64,
    /// First event ID the consumer will receive next.
    pub resume_event_id: u64,
    /// The cursor belongs to another ID sequence, so the two IDs are unrelated.
    pub ids_restarted: bool,
}

/// The missing events between `after_event_id` and the oldest available event.
fn gap_before(resume_event_id: u64, after_event_id: u64) -> Option<EventGap> {
    (resume_event_id > after_event_id.saturating_add(1)).then_some(EventGap {
        after_event_id,
        resume_event_id,
        ids_restarted: false,
    })
}

pub struct EventSubscription {
    replay: VecDeque<Arc<DomainEvent>>,
    receiver: broadcast::Receiver<Arc<DomainEvent>>,
    ring: Arc<Mutex<VecDeque<Arc<DomainEvent>>>>,
    last_event_id: u64,
    filter: EventFilter,
    gap: Option<EventGap>,
}

impl EventSubscription {
    /// Takes the unrecoverable gap, if any, so the consumer can request a resync.
    pub fn take_gap(&mut self) -> Option<EventGap> {
        self.gap.take()
    }

    fn recover_from_ring(&mut self) {
        let ring = self
            .ring
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(gap) = ring
            .front()
            .and_then(|oldest| gap_before(oldest.event_id, self.last_event_id))
        {
            self.gap = Some(gap);
        }
        let missed = ring
            .iter()
            .filter(|event| event.event_id > self.last_event_id && self.filter.matches(event))
            .cloned()
            .collect::<Vec<_>>();
        drop(ring);
        self.replay = missed.into();
        // Everything already queued in the broadcast receiver is also in the ring.
        self.receiver = self.receiver.resubscribe();
    }

    pub async fn recv(&mut self) -> Option<Arc<DomainEvent>> {
        if let Some(event) = self.replay.pop_front() {
            self.last_event_id = event.event_id;
            return Some(event);
        }
        loop {
            match self.receiver.recv().await {
                Ok(event) if event.event_id > self.last_event_id && self.filter.matches(&event) => {
                    self.last_event_id = event.event_id;
                    return Some(event);
                }
                Ok(_) => {}
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    self.recover_from_ring();
                    if let Some(event) = self.replay.pop_front() {
                        self.last_event_id = event.event_id;
                        return Some(event);
                    }
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EventPayload;

    fn draft(value: u64) -> EventDraft {
        EventDraft {
            virtual_time_ns: value,
            device_id: None,
            scenario_run_id: None,
            payload: EventPayload::DeviceReset {
                result: "success".into(),
            },
        }
    }

    fn register_read_draft(value: u64) -> EventDraft {
        EventDraft {
            virtual_time_ns: value,
            device_id: Some("sample-device".into()),
            scenario_run_id: None,
            payload: EventPayload::RegisterRead {
                name: Some("status".into()),
                address: 0,
                value: Some(value),
            },
        }
    }

    fn temporary_store(label: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "vds4e-events-{label}-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock should follow Unix epoch")
                .as_nanos()
        ))
    }

    fn remove_temporary_store(path: &Path) {
        for candidate in [
            path.to_path_buf(),
            path.with_extension("sqlite3-wal"),
            path.with_extension("sqlite3-shm"),
        ] {
            let _ = std::fs::remove_file(candidate);
        }
    }

    #[tokio::test]
    async fn event_ids_are_ordered_and_replay_is_exclusive() {
        let bus = EventBus::new(4, 4);
        assert_eq!(bus.publish(draft(1)).event_id, 1);
        assert_eq!(bus.publish(draft(2)).event_id, 2);
        let mut subscription = bus.subscribe_from(1);
        assert_eq!(subscription.recv().await.unwrap().event_id, 2);
    }

    #[test]
    fn ring_eviction_is_fifo_and_deterministic() {
        let bus = EventBus::new(2, 2);
        for value in 1..=3 {
            let _ = bus.publish(draft(value));
        }
        assert_eq!(
            bus.events_after(0)
                .iter()
                .map(|event| event.event_id)
                .collect::<Vec<_>>(),
            [2, 3]
        );
    }

    #[test]
    fn sqlite_events_survive_reopening() {
        let path = std::env::temp_dir().join(format!(
            "vds4e-events-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock should follow Unix epoch")
                .as_nanos()
        ));
        {
            let bus = EventBus::persistent(&path, 8, 8).expect("store should open");
            assert_eq!(bus.publish(draft(42)).event_id, 1);
        }
        let restored = EventBus::persistent(&path, 8, 8).expect("store should reopen");
        assert_eq!(restored.events_after(0).len(), 1);
        assert_eq!(restored.events_after(0)[0].timestamp_virtual_ns, 42);
        assert_eq!(restored.publish(draft(43)).event_id, 2);
        std::fs::remove_file(path).expect("temporary store should be removable");
    }

    #[test]
    fn sqlite_worker_flushes_large_batches_during_shutdown() {
        let path = std::env::temp_dir().join(format!(
            "vds4e-events-batch-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock should follow Unix epoch")
                .as_nanos()
        ));
        {
            let bus = EventBus::persistent(&path, 2_048, 8).expect("store should open");
            for value in 0..2_000 {
                let _ = bus.publish(draft(value));
            }
        }
        let restored = EventBus::persistent(&path, 2_048, 8).expect("store should reopen");
        assert_eq!(restored.events_after(0).len(), 2_000);
        drop(restored);
        std::fs::remove_file(path).expect("temporary store should be removable");
    }

    #[test]
    fn sampled_register_reads_preserve_the_event_id_high_watermark() {
        let path = temporary_store("sampling");
        let policy = EventPersistencePolicy {
            register_read_sample_rate: 10,
            ..EventPersistencePolicy::default()
        };
        {
            let bus =
                EventBus::persistent_with_policy(&path, 64, 8, policy).expect("store should open");
            for value in 1..=21 {
                assert_eq!(bus.publish(register_read_draft(value)).event_id, value);
            }
        }
        let restored =
            EventBus::persistent_with_policy(&path, 64, 8, policy).expect("store should reopen");
        assert_eq!(restored.events_after(0).len(), 2);
        assert_eq!(restored.publish(draft(22)).event_id, 22);
        drop(restored);
        remove_temporary_store(&path);
    }

    #[test]
    fn a_cursor_before_deleted_events_reports_a_gap_in_an_empty_store() {
        let path = temporary_store("emptied");
        {
            let bus = EventBus::persistent(&path, 8, 8).expect("store should open");
            for value in 1..=10 {
                let _ = bus.publish(draft(value));
            }
        }
        Connection::open(&path)
            .and_then(|store| store.execute("DELETE FROM domain_events", []))
            .expect("events should be deletable");
        let restored = EventBus::persistent(&path, 8, 8).expect("store should reopen");
        assert_eq!(
            restored.subscribe_from(5).take_gap(),
            Some(EventGap {
                after_event_id: 5,
                resume_event_id: 11,
                ids_restarted: false
            })
        );
        assert!(restored.subscribe_from(10).take_gap().is_none());
        assert!(restored.subscribe_from(0).take_gap().is_none());
        assert_eq!(restored.publish(draft(11)).event_id, 11);
        drop(restored);
        remove_temporary_store(&path);
    }

    #[test]
    fn cleanup_enforces_the_maximum_event_count() {
        let path = temporary_store("retention");
        let policy = EventPersistencePolicy {
            max_events: 25,
            cleanup_interval: Duration::ZERO,
            ..EventPersistencePolicy::default()
        };
        {
            let bus =
                EventBus::persistent_with_policy(&path, 128, 8, policy).expect("store should open");
            for value in 1..=100 {
                let _ = bus.publish(draft(value));
            }
        }
        let restored =
            EventBus::persistent_with_policy(&path, 128, 8, policy).expect("store should reopen");
        assert_eq!(restored.events_after(0).len(), 25);
        assert_eq!(restored.events_after(0)[0].event_id, 76);
        drop(restored);
        remove_temporary_store(&path);
    }

    #[test]
    fn concurrent_publishers_preserve_event_id_order_in_the_ring() {
        let bus = Arc::new(EventBus::new(128, 128));
        let workers = (0..4)
            .map(|worker| {
                let bus = Arc::clone(&bus);
                std::thread::spawn(move || {
                    for offset in 0..25 {
                        let _ = bus.publish(draft(worker * 25 + offset));
                    }
                })
            })
            .collect::<Vec<_>>();
        for worker in workers {
            worker.join().unwrap();
        }
        let ids = bus
            .events_after(0)
            .iter()
            .map(|event| event.event_id)
            .collect::<Vec<_>>();
        assert_eq!(ids, (1..=100).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn slow_subscriber_does_not_block_publishers_or_other_subscribers() {
        let bus = EventBus::new(8, 2);
        let mut slow = bus.subscribe_from(0);
        let mut current = bus.subscribe_from(0);
        for value in 0..6 {
            let published = bus.publish(draft(value));
            assert_eq!(current.recv().await.unwrap().event_id, published.event_id);
        }
        // The lagged subscriber is refilled from the ring instead of silently skipping.
        for expected in 1..=6 {
            assert_eq!(slow.recv().await.unwrap().event_id, expected);
        }
        assert!(slow.take_gap().is_none());
        assert_eq!(bus.events_after(0).len(), 6);
    }

    #[test]
    fn resuming_before_the_ring_reports_a_gap() {
        let bus = EventBus::new(3, 8);
        for value in 0..8 {
            let _ = bus.publish(draft(value));
        }
        assert_eq!(
            bus.subscribe_from(2).take_gap(),
            Some(EventGap {
                after_event_id: 2,
                resume_event_id: 6,
                ids_restarted: false
            })
        );
        // The next event is still retained, and a new client missed nothing.
        assert!(bus.subscribe_from(5).take_gap().is_none());
        assert!(bus.subscribe_from(0).take_gap().is_none());
    }

    #[tokio::test]
    async fn a_cursor_beyond_the_newest_event_resumes_with_a_gap() {
        // Nothing published yet: the next event is the first one.
        let bus = EventBus::new(3, 8);
        let mut early = bus.subscribe_from(100);
        assert_eq!(
            early.take_gap(),
            Some(EventGap {
                after_event_id: 100,
                resume_event_id: 1,
                ids_restarted: true
            })
        );
        let _ = bus.publish(draft(0));
        assert_eq!(early.replay.len(), 0);
        assert_eq!(early.recv().await.unwrap().event_id, 1);

        // The retained events are replayed, then live ones follow.
        for value in 1..5 {
            let _ = bus.publish(draft(value));
        }
        let mut late = bus.subscribe_from(6);
        assert_eq!(
            late.take_gap(),
            Some(EventGap {
                after_event_id: 6,
                resume_event_id: 3,
                ids_restarted: true
            })
        );
        let _ = bus.publish(draft(5));
        for expected in 3..=6 {
            assert_eq!(late.recv().await.unwrap().event_id, expected);
        }

        // The newest event itself is a valid cursor.
        assert!(bus.subscribe_from(6).take_gap().is_none());
        assert!(EventBus::new(3, 8).subscribe_from(0).take_gap().is_none());
    }

    fn stream_id_after(path: &Path, last_event_id: u64) -> String {
        let bus = EventBus::persistent(path, 8, 8).expect("store should open");
        assert_eq!(bus.publish(draft(0)).event_id, last_event_id + 1);
        bus.stream_id().to_owned()
    }

    #[tokio::test]
    async fn a_cursor_from_another_stream_resumes_at_the_oldest_event() {
        let bus = EventBus::new(3, 8);
        for value in 0..8 {
            let _ = bus.publish(draft(value));
        }
        // The cursor is valid by number, also when it is below the oldest event.
        for (stream_id, after_event_id) in [("other", 7), ("other", 2), ("other", 0), ("", 7)] {
            let mut subscription = bus.subscribe_in_stream(stream_id, after_event_id);
            assert_eq!(
                subscription.take_gap(),
                Some(EventGap {
                    after_event_id,
                    resume_event_id: 6,
                    ids_restarted: true
                })
            );
            assert_eq!(subscription.recv().await.unwrap().event_id, 6);
        }
        assert!(bus.subscribe_in_stream("", 0).take_gap().is_none());

        let mut known = bus.subscribe_in_stream(bus.stream_id(), 7);
        assert!(known.take_gap().is_none());
        assert_eq!(known.recv().await.unwrap().event_id, 8);
        let gap = bus.subscribe_in_stream(bus.stream_id(), 2).take_gap();
        assert!(gap.is_some_and(|gap| !gap.ids_restarted));
    }

    #[test]
    fn the_stream_id_lives_as_long_as_the_event_ids_continue() {
        assert_ne!(
            EventBus::default().stream_id(),
            EventBus::default().stream_id()
        );

        let path = temporary_store("stream");
        let first = stream_id_after(&path, 0);
        assert_eq!(stream_id_after(&path, 1), first);
        assert_eq!(stream_id_after(&path, 2), first);

        remove_temporary_store(&path);
        assert_ne!(stream_id_after(&path, 0), first);
        remove_temporary_store(&path);
    }

    #[test]
    fn a_store_from_an_older_version_gets_a_stream_id() {
        let path = temporary_store("legacy");
        let _ = stream_id_after(&path, 0);
        Connection::open(&path)
            .and_then(|store| {
                store.execute(
                    "DELETE FROM event_store_meta WHERE key != 'last_event_id'",
                    [],
                )
            })
            .expect("the stream ID should be deletable");
        let added = stream_id_after(&path, 1);
        assert_eq!(stream_id_after(&path, 2), added);
        remove_temporary_store(&path);
    }

    #[test]
    fn a_store_that_refuses_the_stream_id_still_opens() {
        let path = temporary_store("refused");
        let first = stream_id_after(&path, 0);
        Connection::open(&path)
            .and_then(|store| {
                store.execute_batch(
                    "CREATE TRIGGER refuse BEFORE DELETE ON event_store_meta
                     BEGIN SELECT RAISE(ABORT, 'refused'); END",
                )
            })
            .expect("trigger should be accepted");
        let bus = EventBus::persistent(&path, 8, 8).expect("store should open");
        assert_ne!(bus.stream_id(), first);
        assert_eq!(bus.publish(draft(2)).event_id, 2);
        drop(bus);
        remove_temporary_store(&path);
    }

    #[test]
    fn a_store_that_was_not_closed_gets_a_new_stream_id() {
        let path = temporary_store("crash");
        let first = stream_id_after(&path, 0);
        // The copy looks like the store after a crash: open, without the newest event.
        let copy = temporary_store("crash-copy");
        let running = EventBus::persistent(&path, 8, 8).expect("store should open");
        assert_eq!(running.stream_id(), first);
        Connection::open(&path)
            .and_then(|store| store.execute("VACUUM INTO ?1", [copy.to_string_lossy()]))
            .expect("store should be copied");
        let _ = running.publish(draft(1));
        assert_ne!(stream_id_after(&copy, 1), first);
        drop(running);
        remove_temporary_store(&path);
        remove_temporary_store(&copy);
    }

    #[test]
    fn ids_of_dropped_events_are_not_used_again() {
        let path = temporary_store("dropped-tail");
        let bus = EventBus::persistent(&path, 8, 8).expect("store should open");
        let stream_id = bus.stream_id().to_owned();
        // A second connection takes ID 1, so the write of the bus fails.
        Connection::open(&path)
            .and_then(|store| store.execute("INSERT INTO domain_events VALUES (1, 0, '', '')", []))
            .expect("row should be insertable");
        let _ = bus.publish(draft(1));
        let _ = bus.publish(draft(2));
        drop(bus);
        assert_eq!(stream_id_after(&path, 2), stream_id);
        remove_temporary_store(&path);
    }

    #[tokio::test]
    async fn lag_beyond_the_ring_reports_an_explicit_gap() {
        let bus = EventBus::new(3, 2);
        let mut slow = bus.subscribe_from(0);
        for value in 0..8 {
            let _ = bus.publish(draft(value));
        }
        assert_eq!(slow.recv().await.unwrap().event_id, 6);
        assert_eq!(
            slow.take_gap(),
            Some(EventGap {
                after_event_id: 0,
                resume_event_id: 6,
                ids_restarted: false
            })
        );
        assert_eq!(slow.recv().await.unwrap().event_id, 7);
        assert_eq!(slow.recv().await.unwrap().event_id, 8);
    }

    #[test]
    fn persistence_overflow_is_counted_and_never_blocks_publishers() {
        let path = temporary_store("overflow");
        {
            let bus = EventBus::persistent(&path, 8, 8).expect("store should open");
            for value in 0..(PERSISTENCE_QUEUE_CAPACITY as u64 + 5_000) {
                let _ = bus.publish(draft(value));
            }
            let status = bus.persistence_status();
            assert!(status.enabled);
            assert_eq!(status.failed_batches, 0);
        }
        remove_temporary_store(&path);
    }
}
