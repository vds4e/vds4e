//! What the live event pump publishes, and in which order.

use std::{sync::Arc, time::Duration};

use vds_core::{
    clock::{RealTimeClock, SimulatorClock},
    registry::DeviceRegistry,
    topology::Topology,
};
use vds_device_model::DeviceModel;
use vds_events::EventBus;

/// A device that goes from `cold` to `warm` after 20 ms and, with `fails`, then
/// gets an event that no transition accepts.
fn sensor(id: &str, fails: bool) -> String {
    let delayed = if fails {
        "delayed_events: [{ event: unknown, delay_us: 1 }]"
    } else {
        "delayed_events: []"
    };
    format!(
        r"
schema_version: 1
device:
  id: {id}
  name: Sensor
  bus: i2c
  model: generic-i2c-register
  i2c: {{ register_address_bytes: 1, auto_increment: true }}
  signals: {{ outputs: [{{ name: warm, type: bool }}] }}
  signal_bindings: [{{ signal: warm, source: {{ state: {{ equals: warm }} }} }}]
  commands: []
  registers: []
  state_machine:
    initial_state: cold
    states:
      cold:
        transitions: [{{ event: heat, target: warm }}]
        delayed_events: [{{ event: heat, delay_us: 20000 }}]
      warm: {{ {delayed} }}
"
    )
}

#[tokio::test]
async fn the_pump_publishes_causes_first_and_despite_a_failing_device() {
    let clock: Arc<dyn SimulatorClock> = Arc::new(RealTimeClock::new());
    let registry = Arc::new(DeviceRegistry::new());
    for (id, fails) in [("a", false), ("bad", true), ("z", false)] {
        let device = DeviceModel::from_yaml(&sensor(id, fails))
            .unwrap()
            .into_i2c_device_with_clock(Arc::clone(&clock))
            .unwrap();
        registry.register(Arc::new(device)).unwrap();
    }
    let bank = "schema_version: 1\ndevice: { id: bank, name: B, bus: gpio, model: generic-gpio-bank, commands: [], gpio: { lines: [{ offset: 0, name: A, direction: output }] } }";
    let bank = DeviceModel::from_yaml(bank)
        .unwrap()
        .into_gpio_device()
        .unwrap();
    registry.register(Arc::new(bank)).unwrap();
    let topology =
        Topology::from_yaml("schema_version: 1\nconnections:\n  - { from: a.warm, to: bank.A }\n")
            .unwrap();
    registry
        .attach_topology(&topology, Arc::clone(&clock))
        .unwrap();
    let bus = Arc::new(EventBus::default());
    vds_server::publish_signal_events(&registry, Arc::clone(&bus), None);
    // All three are overdue when the pump starts, so one run handles them.
    std::thread::sleep(Duration::from_millis(40));
    let pump = vds_server::spawn_event_pump(registry, clock, Arc::clone(&bus));
    tokio::time::sleep(Duration::from_millis(200)).await;
    pump.abort();

    let published = bus
        .events_after(0)
        .into_iter()
        .map(|event| {
            (
                event.event_type.as_str().to_owned(),
                event.device_id.clone().unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>();
    let expected = [
        ("state_transition", "a"),
        ("signal_changed", "a"),
        ("signal_changed", "bank"),
        ("state_transition", "bad"),
        ("state_transition", "z"),
    ];
    let mut sorted = published.clone();
    sorted.sort();
    let mut all = expected.map(|(kind, id)| (kind.to_owned(), id.to_owned()));
    all.sort();
    assert_eq!(sorted, all);
    let position = |kind: &str, id: &str| {
        published
            .iter()
            .position(|(event, device)| event == kind && device == id)
    };
    assert!(position("state_transition", "a") < position("signal_changed", "a"));
}
