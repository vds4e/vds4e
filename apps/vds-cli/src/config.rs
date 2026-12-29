//! Default server configuration lookup.

use std::path::{Path, PathBuf};

pub const DEFAULT_CONFIG_PATH: &str = "config/vds-server.yaml";
pub const SYSTEM_CONFIG_PATH: &str = "/etc/vds4e/vds-server.yaml";

/// Selects the server configuration: an explicit path, the project's, or the
/// installed one.
///
/// # Errors
/// Returns an error when no path is given and neither default exists.
pub fn resolve_config_path(
    explicit: Option<&Path>,
    cwd: &Path,
    system_config: &Path,
) -> Result<PathBuf, String> {
    if let Some(path) = explicit {
        return Ok(path.to_path_buf());
    }
    let local = cwd.join(DEFAULT_CONFIG_PATH);
    if local.is_file() {
        return Ok(if cwd == Path::new(".") {
            PathBuf::from(DEFAULT_CONFIG_PATH)
        } else {
            local
        });
    }
    if system_config.is_file() {
        return Ok(system_config.to_path_buf());
    }
    Err(format!(
        "configuration file not found at '{DEFAULT_CONFIG_PATH}' or '{}'; pass --config PATH",
        system_config.display()
    ))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn resolves_default_config_with_system_fallback() {
        let root =
            std::env::temp_dir().join(format!("vds4e-cli-config-fallback-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cwd = root.join("workspace");
        let system = root.join("etc/vds4e/vds-server.yaml");
        fs::create_dir_all(&cwd).unwrap();

        // Neither exists -> clear error mentioning both paths.
        let err = resolve_config_path(None, &cwd, &system).unwrap_err();
        assert!(err.contains(DEFAULT_CONFIG_PATH));
        assert!(err.contains(&system.display().to_string()));

        // System config exists -> falls back to system config.
        fs::create_dir_all(system.parent().unwrap()).unwrap();
        fs::write(&system, "schema_version: 1\n").unwrap();
        assert_eq!(resolve_config_path(None, &cwd, &system).unwrap(), system);

        // Local config exists -> prefers local config over system config.
        let local = cwd.join(DEFAULT_CONFIG_PATH);
        fs::create_dir_all(local.parent().unwrap()).unwrap();
        fs::write(&local, "schema_version: 1\n").unwrap();
        assert_eq!(resolve_config_path(None, &cwd, &system).unwrap(), local);

        // Explicit --config always wins.
        let explicit = root.join("custom.yaml");
        assert_eq!(
            resolve_config_path(Some(&explicit), &cwd, &system).unwrap(),
            explicit
        );

        fs::remove_dir_all(root).unwrap();
    }
}
