//! Bounded in-memory WebSocket event ring buffer synced with `/api/v1/events`.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::StreamExt as _;
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message;

use crate::http_client::Endpoint;

pub const DEFAULT_EVENT_BUFFER_CAPACITY: usize = 2000;
pub const DEFAULT_QUERY_LIMIT: usize = 50;
pub const MAX_QUERY_LIMIT: usize = 500;

/// Thread-safe ring buffer of recent VDS4E domain events.
#[derive(Debug)]
pub struct EventBuffer {
    inner: Mutex<EventBufferState>,
    capacity: usize,
}

#[derive(Debug, Default)]
struct EventBufferState {
    stream_id: Option<String>,
    last_event_id: Option<u64>,
    connected: bool,
    resync_count: u64,
    dropped_count: u64,
    events: VecDeque<Value>,
}

impl EventBuffer {
    #[must_use]
    pub fn new(capacity: usize) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(EventBufferState::default()),
            capacity: capacity.max(1),
        })
    }

    /// Returns the `(stream_id, last_event_id)` cursor to resume from.
    #[must_use]
    pub fn cursor(&self) -> (Option<String>, Option<u64>) {
        let state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (state.stream_id.clone(), state.last_event_id)
    }

    fn set_connected(&self, connected: bool) {
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.connected = connected;
    }

    /// Applies one raw JSON text message received from `/api/v1/events`.
    pub fn ingest_json(&self, text: &str) {
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return;
        };
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if let Some(stream) = value.get("event_stream") {
            if let Some(stream_id) = stream.get("stream_id").and_then(Value::as_str) {
                state.stream_id = Some(stream_id.to_owned());
            }
            return;
        }

        if let Some(resync) = value.get("resync_required") {
            state.resync_count = state.resync_count.saturating_add(1);
            if let Some(new_stream_id) = resync.get("stream_id").and_then(Value::as_str) {
                state.stream_id = Some(new_stream_id.to_owned());
                state.events.clear();
                state.last_event_id = resync
                    .get("resume_event_id")
                    .and_then(Value::as_u64)
                    .map(|id| id.saturating_sub(1));
            }
            return;
        }

        if let Some(batch) = value.as_array() {
            for event in batch {
                if let Some(event_id) = event.get("event_id").and_then(Value::as_u64) {
                    state.last_event_id = Some(match state.last_event_id {
                        Some(prev) => prev.max(event_id),
                        None => event_id,
                    });
                }
                if state.events.len() >= self.capacity {
                    state.events.pop_front();
                    state.dropped_count = state.dropped_count.saturating_add(1);
                }
                state.events.push_back(event.clone());
            }
        }
    }

    /// Queries buffered events with optional filters and bounded limit.
    #[must_use]
    pub fn query(
        &self,
        device_id: Option<&str>,
        event_type: Option<&str>,
        since_event_id: Option<u64>,
        limit: Option<usize>,
    ) -> Value {
        let clamped_limit = limit
            .unwrap_or(DEFAULT_QUERY_LIMIT)
            .clamp(1, MAX_QUERY_LIMIT);
        let state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let mut matched: Vec<Value> = state
            .events
            .iter()
            .rev()
            .filter(|event| {
                if let Some(since) = since_event_id
                    && event
                        .get("event_id")
                        .and_then(Value::as_u64)
                        .is_none_or(|id| id <= since)
                {
                    return false;
                }
                if let Some(filter_device) = device_id
                    && event.get("device_id").and_then(Value::as_str) != Some(filter_device)
                {
                    return false;
                }
                if let Some(filter_type) = event_type
                    && event.get("event_type").and_then(Value::as_str) != Some(filter_type)
                {
                    return false;
                }
                true
            })
            .take(clamped_limit)
            .cloned()
            .collect();
        matched.reverse();

        json!({
            "connected": state.connected,
            "stream_id": state.stream_id,
            "last_event_id": state.last_event_id,
            "buffered_count": state.events.len(),
            "dropped_count": state.dropped_count,
            "resync_count": state.resync_count,
            "returned_count": matched.len(),
            "limit": clamped_limit,
            "events": matched,
        })
    }
}

/// Spawns a background task that subscribes to `/api/v1/events` and reconnects
/// with capped exponential backoff until `shutdown` fires.
pub fn spawn_subscriber(
    endpoint: Endpoint,
    buffer: Arc<EventBuffer>,
    mut shutdown: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut backoff = Duration::from_millis(250);
        let max_backoff = Duration::from_secs(5);

        loop {
            if *shutdown.borrow() {
                break;
            }
            let (stream_id, last_event_id) = buffer.cursor();
            let ws_url = endpoint.events_ws_url(stream_id.as_deref(), last_event_id);
            match tokio_tungstenite::connect_async(&ws_url).await {
                Ok((mut socket, _)) => {
                    buffer.set_connected(true);
                    backoff = Duration::from_millis(250);
                    loop {
                        tokio::select! {
                            changed = shutdown.changed() => {
                                if changed.is_err() || *shutdown.borrow() {
                                    buffer.set_connected(false);
                                    return;
                                }
                            }
                            frame = socket.next() => {
                                match frame {
                                    Some(Ok(Message::Text(text))) => buffer.ingest_json(text.as_str()),
                                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                                    Some(Ok(_)) => {}
                                }
                            }
                        }
                    }
                    buffer.set_connected(false);
                }
                Err(_) => {
                    buffer.set_connected(false);
                }
            }

            tokio::select! {
                () = tokio::time::sleep(backoff) => {}
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
            }
            backoff = (backoff * 2).min(max_backoff);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_tracks_stream_and_filters() {
        let buffer = EventBuffer::new(3);
        buffer.ingest_json(r#"{"event_stream":{"stream_id":"s1"}}"#);
        buffer.ingest_json(
            r#"[
              {"event_id":1,"event_type":"register_read","device_id":"bme280"},
              {"event_id":2,"event_type":"register_write","device_id":"bme280"},
              {"event_id":3,"event_type":"fault_triggered","device_id":"flash"},
              {"event_id":4,"event_type":"register_write","device_id":"bme280"}
            ]"#,
        );
        let result = buffer.query(Some("bme280"), Some("register_write"), Some(1), Some(10));
        assert_eq!(result["stream_id"], "s1");
        assert_eq!(result["last_event_id"], 4);
        assert_eq!(result["buffered_count"], 3);
        assert_eq!(result["dropped_count"], 1);
        assert_eq!(result["returned_count"], 2);
        assert_eq!(result["events"][0]["event_id"], 2);
        assert_eq!(result["events"][1]["event_id"], 4);
    }

    #[test]
    fn resync_with_new_stream_id_clears_buffer() {
        let buffer = EventBuffer::new(10);
        buffer.ingest_json(r#"{"event_stream":{"stream_id":"s1"}}"#);
        buffer.ingest_json(r#"[{"event_id":10,"event_type":"device_reset"}]"#);
        buffer.ingest_json(
            r#"{"resync_required":{"after_event_id":10,"resume_event_id":1,"stream_id":"s2"}}"#,
        );
        let (stream_id, last_id) = buffer.cursor();
        assert_eq!(stream_id.as_deref(), Some("s2"));
        assert_eq!(last_id, Some(0));
        let result = buffer.query(None, None, None, None);
        assert_eq!(result["buffered_count"], 0);
        assert_eq!(result["resync_count"], 1);
    }
}
