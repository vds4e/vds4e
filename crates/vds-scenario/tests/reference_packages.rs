//! Runs every scenario shipped with the reference device packages.

use std::{collections::BTreeSet, fs, path::Path, sync::Arc};

use vds_core::{clock::ManualClock, device::Device, registry::DeviceRegistry};
use vds_device_model::DeviceModel;
use vds_scenario::{
    CoverageTargets, RegistryRuntime, ResultStatus, ScenarioDocument, ScenarioExecutor,
};

/// Runs the scenarios of `package` and returns the faults that none covered.
fn run_scenarios(package: &str, count: usize) -> BTreeSet<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../device-models/examples")
        .join(package);
    let mut model = DeviceModel::load(root.join("model/device.yaml")).unwrap();
    let flow = fs::read_to_string(root.join("flows/behavior.yaml")).unwrap();
    model.apply_behavior_flow(&flow, ".").unwrap();
    let targets = Arc::new(CoverageTargets::from_models([&model]));
    let faults = model.device.faults.iter().map(|fault| fault.id.clone());
    let mut uncovered = faults.collect::<BTreeSet<_>>();

    let scenarios = fs::read_dir(root.join("scenarios")).unwrap();
    let paths = scenarios.map(|entry| entry.unwrap().path());
    let paths = paths.collect::<Vec<_>>();
    assert_eq!(paths.len(), count);
    for path in paths {
        let clock = Arc::new(ManualClock::default());
        let model = model.clone();
        let device: Arc<dyn Device> = if model.device.bus == "i2c" {
            Arc::new(model.into_i2c_device_with_clock(clock.clone()).unwrap())
        } else {
            Arc::new(model.into_spi_device_with_clock(clock.clone()).unwrap())
        };
        let registry = DeviceRegistry::new();
        registry.register(device).unwrap();
        let document = ScenarioDocument::from_yaml(&fs::read_to_string(&path).unwrap())
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let result = ScenarioExecutor::new(RegistryRuntime::new(Arc::new(registry), clock))
            .with_coverage(Arc::clone(&targets))
            .run(&document);
        assert_eq!(
            result.status,
            ResultStatus::Passed,
            "{} failed:\n{result:#?}",
            path.display()
        );
        let faults = &result.coverage.unwrap().devices[0].faults;
        uncovered.retain(|fault| faults.missed.contains(fault));
    }
    uncovered
}

#[test]
fn every_scenario_of_the_reference_packages_passes() {
    let uncovered = run_scenarios("bosch-bme280", 8);
    assert!(uncovered.is_empty(), "uncovered faults: {uncovered:?}");
    run_scenarios("micron-mt25ql256aba8esf-0sit", 4);
}
