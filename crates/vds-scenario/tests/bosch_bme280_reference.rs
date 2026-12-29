//! Runs every scenario shipped with the Bosch BME280 reference package.

use std::{collections::BTreeSet, fs, path::Path, sync::Arc};

use vds_core::{clock::ManualClock, registry::DeviceRegistry};
use vds_device_model::DeviceModel;
use vds_scenario::{
    CoverageTargets, RegistryRuntime, ResultStatus, ScenarioDocument, ScenarioExecutor,
};

const MODEL: &str = include_str!("../../../device-models/examples/bosch-bme280/model/device.yaml");
const FLOW: &str = include_str!("../../../device-models/examples/bosch-bme280/flows/behavior.yaml");

#[test]
fn bme280_model_runs_every_package_scenario_and_covers_every_fault() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../device-models/examples/bosch-bme280/scenarios");
    let mut paths = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    paths.sort();
    assert_eq!(paths.len(), 8);

    let mut model = DeviceModel::from_yaml(MODEL).unwrap();
    model.apply_behavior_flow(FLOW, ".").unwrap();
    let mut uncovered = model
        .device
        .faults
        .iter()
        .map(|fault| fault.id.clone())
        .collect::<BTreeSet<_>>();
    let targets = Arc::new(CoverageTargets::from_models([&model]));
    for path in paths {
        let clock = Arc::new(ManualClock::default());
        let registry = DeviceRegistry::new();
        registry
            .register(Arc::new(
                model
                    .clone()
                    .into_i2c_device_with_clock(clock.clone())
                    .unwrap(),
            ))
            .unwrap();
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
    assert!(uncovered.is_empty(), "uncovered faults: {uncovered:?}");
}
