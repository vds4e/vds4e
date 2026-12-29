//! Board topology: connections between public device signal ports.
//!
//! A topology wires a device's public output signal (`imu0.drdy`) to a named
//! line of a GPIO bank device (`gpio0.DRDY_IMU`). It never refers to registers
//! or states. Propagation is deterministic: signal changes are queued, zero-delay
//! changes drain through a FIFO at the same virtual timestamp until the system is
//! stable, and `delay_ns` connections are scheduled on virtual time.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use serde::Deserialize;

use crate::{
    clock::SimulatorClock,
    device::{Device, DeviceError},
};

const TOPOLOGY_SCHEMA: &str = include_str!("../../../schemas/topology.schema.json");

/// Resolves a device ID to a live device; used by the router while settling.
pub type DeviceLookup<'a> = &'a dyn Fn(&str) -> Result<Arc<dyn Device>, DeviceError>;

/// Phase of a signal change as seen by the router.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SignalPhase {
    /// A source port changed value and the change entered the router.
    Emitted,
    /// The change was applied to the target GPIO line.
    Delivered,
}

impl SignalPhase {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Emitted => "emitted",
            Self::Delivered => "delivered",
        }
    }
}

/// One observable step of signal propagation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SignalTransition {
    pub phase: SignalPhase,
    pub source_device: String,
    pub source_signal: String,
    pub target_device: String,
    pub target_line: String,
    pub value: bool,
    /// Configured connection delay; zero for immediate propagation.
    pub delay_ns: u64,
    /// Clock time at which the router observed this step.
    pub time_ns: u64,
}

/// A delayed delivery still travelling along a connection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PendingDelivery {
    /// Virtual time at which the level reaches the target line.
    pub due_ns: u64,
    pub value: bool,
}

/// Read-only view of one connection for control-plane inspection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConnectionSnapshot {
    pub source_device: String,
    pub source_signal: String,
    pub target_device: String,
    pub target_line: String,
    pub delay_ns: u64,
    /// Last source level the router sampled; `None` until first sampled.
    pub level: Option<bool>,
    /// Delayed deliveries not yet applied, in due order.
    pub pending: Vec<PendingDelivery>,
}

/// Receives propagation steps. Called while the router holds its internal lock,
/// so it must be cheap, must not block, and must not call back into the registry.
pub type SignalObserver = Arc<dyn Fn(&SignalTransition) + Send + Sync>;

/// Runtime safety limit for stabilization passes in one settle operation.
pub const MAX_SETTLE_PASSES: usize = 64;

/// Declarative board topology (`topology.yaml`).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Topology {
    pub schema_version: u32,
    #[serde(default)]
    pub connections: Vec<ConnectionDefinition>,
}

/// One wire from a device output signal to a GPIO line.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ConnectionDefinition {
    pub from: String,
    pub to: String,
    /// Optional virtual-time propagation delay; zero propagates immediately.
    #[serde(default)]
    pub delay_ns: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum TopologyError {
    #[error("failed to read topology '{path}': {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("topology is not valid YAML: {0}")]
    Yaml(#[from] serde_yaml::Error),
    #[error("topology has an incompatible shape: {0}")]
    Shape(#[from] serde_json::Error),
    #[error("embedded topology schema is invalid: {0}")]
    InvalidEmbeddedSchema(String),
    #[error("topology failed schema validation:\n{0}")]
    Validation(String),
    #[error("connection '{endpoint}' must have the form <device>.<name>")]
    InvalidEndpoint { endpoint: String },
    #[error("connection '{connection}': device '{device}' does not exist")]
    UnknownDevice { connection: String, device: String },
    #[error("connection '{connection}': device '{device}' has no output signal '{signal}'")]
    UnknownSignal {
        connection: String,
        device: String,
        signal: String,
    },
    #[error("connection '{connection}': '{device}.{line}' is not a device-driven GPIO line")]
    InvalidTarget {
        connection: String,
        device: String,
        line: String,
    },
    #[error("GPIO line '{target}' is driven by more than one connection")]
    MultipleDrivers { target: String },
    #[error("topology contains a connection cycle through device '{device}'")]
    Cycle { device: String },
}

impl Topology {
    /// Loads and validates a topology file.
    ///
    /// # Errors
    /// Returns an error when the file is unreadable or does not match the schema.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, TopologyError> {
        let path = path.as_ref();
        let yaml = fs::read_to_string(path).map_err(|source| TopologyError::Read {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_yaml(&yaml)
    }

    /// Parses and schema-validates topology YAML.
    ///
    /// # Errors
    /// Returns an error for invalid YAML or schema violations.
    pub fn from_yaml(yaml: &str) -> Result<Self, TopologyError> {
        let value: serde_yaml::Value = serde_yaml::from_str(yaml)?;
        let instance = serde_json::to_value(value)?;
        let schema: serde_json::Value = serde_json::from_str(TOPOLOGY_SCHEMA)
            .map_err(|error| TopologyError::InvalidEmbeddedSchema(error.to_string()))?;
        let validator = jsonschema::validator_for(&schema)
            .map_err(|error| TopologyError::InvalidEmbeddedSchema(error.to_string()))?;
        let errors = validator
            .iter_errors(&instance)
            .map(|error| format!("- {}: {}", error.instance_path(), error))
            .collect::<Vec<_>>();
        if !errors.is_empty() {
            return Err(TopologyError::Validation(errors.join("\n")));
        }
        Ok(serde_json::from_value(instance)?)
    }
}

fn split_endpoint(endpoint: &str) -> Result<(&str, &str), TopologyError> {
    endpoint
        .split_once('.')
        .filter(|(device, name)| !device.is_empty() && !name.is_empty())
        .ok_or_else(|| TopologyError::InvalidEndpoint {
            endpoint: endpoint.to_owned(),
        })
}

struct Edge {
    label: String,
    source_device: String,
    source_port: String,
    target_device: String,
    target_line: String,
    delay_ns: u64,
}

#[derive(Default)]
struct RouterState {
    /// Last level handed to the router per edge; `None` until first sampled.
    last: Vec<Option<bool>>,
    /// Delayed deliveries ordered by (due time, sequence).
    pending: BTreeMap<(u64, u64), (usize, bool)>,
    sequence: u64,
}

/// Deterministic zero-delay-by-default signal router.
pub struct SignalRouter {
    edges: Vec<Edge>,
    /// Connections by the device that drives them.
    sources: BTreeMap<String, Vec<usize>>,
    clock: Arc<dyn SimulatorClock>,
    state: Mutex<RouterState>,
    observer: Mutex<Option<SignalObserver>>,
}

impl SignalRouter {
    /// Validates a topology against live devices and builds a router.
    ///
    /// # Errors
    /// Returns an error for unknown devices, ports, or lines, multiple drivers,
    /// host-driven targets, or a connection cycle.
    pub fn new(
        topology: &Topology,
        lookup: &dyn Fn(&str) -> Option<Arc<dyn Device>>,
        clock: Arc<dyn SimulatorClock>,
    ) -> Result<Self, TopologyError> {
        let mut edges = Vec::with_capacity(topology.connections.len());
        let mut targets = BTreeSet::new();
        for connection in &topology.connections {
            let label = format!("{} -> {}", connection.from, connection.to);
            let (source_device, source_port) = split_endpoint(&connection.from)?;
            let (target_device, target_line) = split_endpoint(&connection.to)?;
            let source = lookup(source_device).ok_or_else(|| TopologyError::UnknownDevice {
                connection: label.clone(),
                device: source_device.to_owned(),
            })?;
            let has_signal = source
                .signal_outputs()
                .is_ok_and(|ports| ports.iter().any(|port| port.name == source_port));
            if !has_signal {
                return Err(TopologyError::UnknownSignal {
                    connection: label,
                    device: source_device.to_owned(),
                    signal: source_port.to_owned(),
                });
            }
            let target = lookup(target_device).ok_or_else(|| TopologyError::UnknownDevice {
                connection: label.clone(),
                device: target_device.to_owned(),
            })?;
            let drivable = target.gpio_lines().is_ok_and(|lines| {
                lines
                    .iter()
                    .any(|line| line.name == target_line && line.device_driven)
            });
            if !drivable {
                return Err(TopologyError::InvalidTarget {
                    connection: label,
                    device: target_device.to_owned(),
                    line: target_line.to_owned(),
                });
            }
            if !targets.insert(connection.to.clone()) {
                return Err(TopologyError::MultipleDrivers {
                    target: connection.to.clone(),
                });
            }
            edges.push(Edge {
                label,
                source_device: source_device.to_owned(),
                source_port: source_port.to_owned(),
                target_device: target_device.to_owned(),
                target_line: target_line.to_owned(),
                delay_ns: connection.delay_ns,
            });
        }
        reject_cycles(&edges)?;
        let mut sources = BTreeMap::<String, Vec<usize>>::new();
        for (index, edge) in edges.iter().enumerate() {
            sources
                .entry(edge.source_device.clone())
                .or_default()
                .push(index);
        }
        let last = vec![None; edges.len()];
        Ok(Self {
            edges,
            sources,
            clock,
            state: Mutex::new(RouterState {
                last,
                ..RouterState::default()
            }),
            observer: Mutex::new(None),
        })
    }

    /// Installs or removes the propagation observer.
    pub fn set_observer(&self, observer: Option<SignalObserver>) {
        *self
            .observer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = observer;
    }

    fn notify(&self, phase: SignalPhase, edge: &Edge, value: bool, time_ns: u64) {
        let observer = self
            .observer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(observer) = observer {
            observer(&SignalTransition {
                phase,
                source_device: edge.source_device.clone(),
                source_signal: edge.source_port.clone(),
                target_device: edge.target_device.clone(),
                target_line: edge.target_line.clone(),
                value,
                delay_ns: edge.delay_ns,
                time_ns,
            });
        }
    }

    /// Earliest pending delayed delivery, in virtual time.
    #[must_use]
    pub fn next_deadline_ns(&self) -> Option<u64> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pending
            .keys()
            .next()
            .map(|(due, _)| *due)
    }

    pub(crate) fn now_ns(&self) -> u64 {
        self.clock.now_ns()
    }

    /// Skips a pause: deliveries due before `to_ns` become due then and keep
    /// their order.
    pub(crate) fn skip_overdue(&self, to_ns: u64) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let later = state.pending.split_off(&(to_ns.saturating_add(1), 0));
        for delivery in std::mem::replace(&mut state.pending, later).into_values() {
            let sequence = state.sequence;
            state.sequence += 1;
            state.pending.insert((to_ns, sequence), delivery);
        }
    }

    /// Propagates every signal change until the system is stable.
    ///
    /// Due delayed deliveries are applied first, in due-time and then insertion
    /// order. Zero-delay changes drain through a FIFO queue; the loop is bounded
    /// by [`MAX_SETTLE_PASSES`].
    ///
    /// # Errors
    /// Returns an error when a device cannot be evaluated or driven, or when
    /// propagation does not stabilize within the pass limit.
    pub fn settle(&self, lookup: DeviceLookup<'_>) -> Result<(), DeviceError> {
        self.settle_at(lookup, self.clock.now_ns(), None).map(drop)
    }

    /// Like [`Self::settle`], at virtual time `now`. With `changed`, only these
    /// devices and those the propagation reaches are sampled. Returns the
    /// devices whose lines were driven.
    pub(crate) fn settle_at(
        &self,
        lookup: DeviceLookup<'_>,
        now: u64,
        changed: Option<&[&str]>,
    ) -> Result<BTreeSet<&str>, DeviceError> {
        let mut driven = BTreeSet::new();
        if self.edges.is_empty() {
            return Ok(driven);
        }
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut ready: VecDeque<(usize, bool)> = VecDeque::new();
        while let Some(entry) = state.pending.first_entry() {
            if entry.key().0 > now {
                break;
            }
            ready.push_back(entry.remove());
        }
        let all = || self.sources.keys().map(String::as_str).collect();
        let mut sampled: Vec<&str> = changed.map_or_else(all, <[_]>::to_vec);
        let mut passes = 0;
        loop {
            self.sample_sources(lookup, &mut state, now, &sampled, &mut ready)?;
            if ready.is_empty() {
                return Ok(driven);
            }
            passes += 1;
            if passes > MAX_SETTLE_PASSES {
                return Err(DeviceError::InvalidRequest(format!(
                    "signal propagation did not stabilize within {MAX_SETTLE_PASSES} passes"
                )));
            }
            let mut targets = BTreeSet::new();
            while let Some((index, value)) = ready.pop_front() {
                let edge = &self.edges[index];
                lookup(&edge.target_device)?.drive_gpio_line(&edge.target_line, value)?;
                self.notify(SignalPhase::Delivered, edge, value, now);
                targets.insert(edge.target_device.as_str());
            }
            if changed.is_some() {
                sampled = targets.iter().copied().collect();
            }
            driven.append(&mut targets);
        }
    }

    fn sample_sources(
        &self,
        lookup: DeviceLookup<'_>,
        state: &mut RouterState,
        now: u64,
        devices: &[&str],
        ready: &mut VecDeque<(usize, bool)>,
    ) -> Result<(), DeviceError> {
        let mut levels = Vec::new();
        for device_id in devices {
            let Some(edges) = self.sources.get(*device_id) else {
                continue;
            };
            let outputs = lookup(device_id)?.signal_outputs()?;
            for &index in edges {
                let port = &self.edges[index].source_port;
                if let Some(level) = outputs.iter().find(|level| level.name == *port) {
                    levels.push((index, level.value));
                }
            }
        }
        // Declaration order of the connections.
        levels.sort_unstable();
        for (index, value) in levels {
            let edge = &self.edges[index];
            // A signal propagates only when its value actually changes.
            if state.last[index] == Some(value) {
                continue;
            }
            state.last[index] = Some(value);
            self.notify(SignalPhase::Emitted, edge, value, now);
            if edge.delay_ns == 0 {
                ready.push_back((index, value));
            } else {
                let sequence = state.sequence;
                state.sequence += 1;
                state.pending.insert(
                    (now.saturating_add(edge.delay_ns), sequence),
                    (index, value),
                );
            }
        }
        Ok(())
    }

    /// Connections in declaration order with their sampled level and any
    /// delayed deliveries still in flight.
    #[must_use]
    pub fn snapshot(&self) -> Vec<ConnectionSnapshot> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.edges
            .iter()
            .enumerate()
            .map(|(index, edge)| ConnectionSnapshot {
                source_device: edge.source_device.clone(),
                source_signal: edge.source_port.clone(),
                target_device: edge.target_device.clone(),
                target_line: edge.target_line.clone(),
                delay_ns: edge.delay_ns,
                level: state.last[index],
                pending: state
                    .pending
                    .iter()
                    .filter(|(_, (edge_index, _))| *edge_index == index)
                    .map(|((due_ns, _), (_, value))| PendingDelivery {
                        due_ns: *due_ns,
                        value: *value,
                    })
                    .collect(),
            })
            .collect()
    }

    /// Human-readable connection list for diagnostics.
    #[must_use]
    pub fn connections(&self) -> Vec<String> {
        self.edges.iter().map(|edge| edge.label.clone()).collect()
    }
}

fn reject_cycles(edges: &[Edge]) -> Result<(), TopologyError> {
    let mut graph: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for edge in edges {
        graph
            .entry(edge.source_device.as_str())
            .or_default()
            .push(edge.target_device.as_str());
    }
    // 0 = unvisited, 1 = on stack, 2 = done
    let mut mark: HashMap<&str, u8> = HashMap::new();
    for &start in graph.keys() {
        let mut stack = vec![(start, 0_usize)];
        while let Some(&(node, next)) = stack.last() {
            if next == 0 {
                match mark.get(node) {
                    Some(1) => {
                        return Err(TopologyError::Cycle {
                            device: node.to_owned(),
                        });
                    }
                    Some(_) => {
                        stack.pop();
                        continue;
                    }
                    None => {
                        mark.insert(node, 1);
                    }
                }
            }
            let children = graph.get(node).map_or(&[][..], Vec::as_slice);
            if let Some(&child) = children.get(next) {
                if let Some(top) = stack.last_mut() {
                    top.1 += 1;
                }
                if mark.get(child) == Some(&1) {
                    return Err(TopologyError::Cycle {
                        device: child.to_owned(),
                    });
                }
                if !mark.contains_key(child) {
                    stack.push((child, 0));
                }
            } else {
                mark.insert(node, 2);
                stack.pop();
            }
        }
    }
    Ok(())
}
