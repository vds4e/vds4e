//! Warnings of `import svd` in the built binary.

use std::{fs, process::Command};

use serde_json::Value;

const SVD: &str = r"<device><name>DEMO</name><peripherals>
  <peripheral><name>SENSOR</name><baseAddress>0</baseAddress><registers>
    <register><name>CTRL</name><addressOffset>0</addressOffset><size>16</size><fields>
      <field><name>LIMIT</name><bitRange>[11:4]</bitRange></field>
      <field><name>WIDE</name><bitRange>[16:12]</bitRange></field>
    </fields></register>
  </registers></peripheral>
  <peripheral><name>EMPTY</name><baseAddress>0</baseAddress></peripheral>
</peripherals></device>";

#[test]
fn bit_fields_outside_their_register_are_reported() {
    let directory = std::env::temp_dir().join(format!("vds4e-svd-warnings-{}", std::process::id()));
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    let source = directory.join("demo.svd");
    fs::write(&source, SVD).unwrap();

    for json in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vds-cli"));
        command.args(["import", "svd"]).arg(&source);
        command
            .arg("--output")
            .arg(directory.join(format!("json-{json}")));
        if json {
            command.arg("--json");
        }
        let output = command.output().unwrap();
        let errors = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success(), "{errors}");
        let warnings = errors
            .lines()
            .filter_map(|line| line.strip_prefix("warning: "))
            .collect::<Vec<_>>();
        assert_eq!(warnings.len(), 1, "{errors}");
        assert!(warnings[0].contains("SENSOR.CTRL.WIDE"), "{errors}");
        if json {
            let document: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(document["warnings"], serde_json::json!(warnings));
            assert_eq!(document["skipped"].as_array().unwrap().len(), 1);
        }
        let model =
            fs::read_to_string(directory.join(format!("json-{json}/sensor/model/device.yaml")))
                .unwrap();
        assert!(
            model.contains("LIMIT[3:0]") && model.contains("LIMIT[7:4]"),
            "{model}"
        );
        assert!(!model.contains("WIDE"), "{model}");
    }
    fs::remove_dir_all(directory).unwrap();
}
