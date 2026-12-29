//! Headless scenario runs.

use std::{fs, path::Path, sync::Arc};

use vds_core::{clock::ManualClock, config::ServerConfig};
use vds_scenario::{
    JUnitReportMetadata, RegistryRuntime, ResultStatus, ScenarioDocument, ScenarioExecutor,
    ScenarioResult, to_junit_xml,
};

use crate::{
    args::ScenarioRunArguments,
    config::{SYSTEM_CONFIG_PATH, resolve_config_path},
};

/// Runs a scenario and writes the requested reports.
///
/// # Errors
/// Returns an error if an input cannot be loaded or a report cannot be written.
pub fn run(arguments: &ScenarioRunArguments) -> Result<ResultStatus, String> {
    let yaml = fs::read_to_string(&arguments.scenario).map_err(|error| {
        format!(
            "failed to read scenario '{}': {error}",
            arguments.scenario.display()
        )
    })?;
    let document = ScenarioDocument::from_yaml(&yaml).map_err(|error| error.to_string())?;
    let config_path = resolve_config_path(
        arguments.config.as_deref(),
        Path::new("."),
        Path::new(SYSTEM_CONFIG_PATH),
    )?;
    let config = ServerConfig::load(&config_path).map_err(|error| error.to_string())?;
    let clock = Arc::new(ManualClock::default());
    let registry = vds_server::load_registry_with_clock(&config, clock.clone())
        .map_err(|error| error.to_string())?;
    let coverage = vds_server::load_coverage_targets(&config).map_err(|error| error.to_string())?;
    let runtime = RegistryRuntime::new(Arc::new(registry), clock);
    let result = ScenarioExecutor::new(runtime)
        .with_coverage(Arc::new(coverage))
        .run(&document);
    let json = format!(
        "{}\n",
        result.to_json_pretty().map_err(|error| error.to_string())?
    );
    if let Some(path) = &arguments.json_output {
        fs::write(path, &json)
            .map_err(|error| format!("failed to write JSON '{}': {error}", path.display()))?;
    }
    let junit = to_junit_xml(
        &result,
        JUnitReportMetadata {
            run_id: &arguments.run_id,
            scenario_revision: arguments.revision,
        },
    );
    if let Some(path) = &arguments.junit_output {
        fs::write(path, junit)
            .map_err(|error| format!("failed to write JUnit XML '{}': {error}", path.display()))?;
    }
    if arguments.json_output.is_none() && arguments.junit_output.is_none() {
        print!("{json}");
    }
    for line in coverage_summary(&result) {
        eprintln!("{line}");
    }
    Ok(result.status)
}

/// One `coverage <device>: commands 3/21, registers 1/9, …` line per device.
fn coverage_summary(result: &ScenarioResult) -> Vec<String> {
    result
        .coverage
        .iter()
        .flat_map(|coverage| coverage.devices.iter())
        .map(|device| {
            let metrics = device
                .metrics()
                .iter()
                .map(|(name, metric)| format!("{name} {}/{}", metric.covered, metric.total))
                .collect::<Vec<_>>()
                .join(", ");
            format!("coverage {}: {metrics}", device.device_id)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn scenario_command_writes_json_and_junit_files() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let directory =
            std::env::temp_dir().join(format!("vds4e-cli-junit-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let json = directory.join("result.json");
        let junit = directory.join("result.xml");
        let config = directory.join("vds-server.yaml");
        fs::write(
            &config,
            format!(
                "schema_version: 1\nserver: {{ control_address: '127.0.0.1:0' }}\ndata_plane: {{ unix_socket: /tmp/vds4e-cli-test.sock }}\nobservability: {{ log_level: info }}\ndevice_packages: ['{}']\n",
                root.join("device-models/examples/micron-mt25ql256aba8esf-0sit").display()
            ),
        )
        .unwrap();
        let status = run(&ScenarioRunArguments {
            scenario: root
                .join("device-models/examples/micron-mt25ql256aba8esf-0sit/scenarios/01-read-jedec-id.yaml"),
            config: Some(config),
            json_output: Some(json.clone()),
            junit_output: Some(junit.clone()),
            run_id: "cli-test".to_owned(),
            revision: 3,
        })
        .unwrap();
        assert_eq!(status, ResultStatus::Passed);
        assert!(
            fs::read_to_string(json)
                .unwrap()
                .contains("\"status\": \"passed\"")
        );
        let xml = fs::read_to_string(junit).unwrap();
        assert!(xml.contains("name=\"vds4e.run_id\" value=\"cli-test\""));
        assert!(xml.contains("name=\"vds4e.scenario_revision\" value=\"3\""));
        assert!(xml.contains(
            "name=\"vds4e.coverage.micron-mt25ql256aba8esf-0sit.commands\" value=\"1/21\""
        ));
        fs::remove_dir_all(directory).unwrap();
    }
}
