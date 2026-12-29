use std::{env, path::PathBuf, process::ExitCode, time::Duration};

use tracing::{error, info};
use tracing_subscriber::EnvFilter;
use vds_core::config::ServerConfig;
use vds_server::ServerError;

/// `EX_TEMPFAIL`; the systemd unit does not restart after it.
const EXIT_ADDRESS_IN_USE: u8 = 75;

#[derive(Debug)]
struct Arguments {
    config: PathBuf,
    control_address: Option<String>,
    check_config: bool,
    allow_remote: bool,
}

impl Arguments {
    fn parse() -> Result<Self, String> {
        let mut config = PathBuf::from("config/vds-server.yaml");
        let mut control_address = None;
        let mut check_config = false;
        let mut allow_remote = false;
        let mut args = env::args().skip(1);

        while let Some(argument) = args.next() {
            match argument.as_str() {
                "--config" => {
                    config = args
                        .next()
                        .map(PathBuf::from)
                        .ok_or_else(|| "--config requires a path".to_owned())?;
                }
                "--control-address" => {
                    control_address = Some(args.next().ok_or_else(|| {
                        "--control-address requires an address, for example 127.0.0.1:8090"
                            .to_owned()
                    })?);
                }
                "--check-config" => check_config = true,
                "--allow-remote" => allow_remote = true,
                "--help" | "-h" => {
                    println!(
                        "vds-server\n\nUSAGE:\n    vds-server [--config PATH] [--control-address HOST:PORT] [--check-config] [--allow-remote]\n\nENVIRONMENT:\n    VDS4E_ALLOWED_ORIGINS    Names and origins the control API accepts besides localhost and IP\n                             addresses, for example vds.example.com or https://vds.example.com"
                    );
                    return Err(String::new());
                }
                unknown => return Err(format!("unknown argument: {unknown}")),
            }
        }

        Ok(Self {
            config,
            control_address,
            check_config,
            allow_remote,
        })
    }
}

/// Time that unfinished work gets after the server has stopped. An adapter load
/// that waits for an authorization prompt must not keep the process alive.
const RUNTIME_SHUTDOWN_LIMIT: Duration = Duration::from_secs(2);

fn main() -> ExitCode {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("error: failed to start the async runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    let exit_code = runtime.block_on(run());
    runtime.shutdown_timeout(RUNTIME_SHUTDOWN_LIMIT);
    exit_code
}

async fn run() -> ExitCode {
    let arguments = match Arguments::parse() {
        Ok(arguments) => arguments,
        Err(message) if message.is_empty() => return ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(2);
        }
    };

    let mut config = match ServerConfig::load(&arguments.config) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };

    if let Some(address) = arguments.control_address {
        config.server.control_address = address;
    }

    if let Err(error) = initialize_logging(&config.observability.log_level) {
        eprintln!("error: failed to initialize logging: {error}");
        return ExitCode::FAILURE;
    }

    info!(
        component = "vds-server",
        schema_version = config.schema_version,
        control_address = %config.server.control_address,
        unix_socket = %config.data_plane.unix_socket.display(),
        "configuration loaded"
    );

    if arguments.check_config {
        if let Err(error) = vds_server::check_config(&config) {
            error!(component = "vds-server", %error, "configuration check failed");
            return ExitCode::FAILURE;
        }
        info!(
            component = "vds-server",
            "configuration and device models are valid"
        );
        return ExitCode::SUCCESS;
    }

    if let Err(error) = vds_server::run_with_options(config, arguments.allow_remote).await {
        error!(component = "vds-server", %error, "server stopped with error");
        return match error {
            ServerError::ControlAddressInUse(_) => ExitCode::from(EXIT_ADDRESS_IN_USE),
            _ => ExitCode::FAILURE,
        };
    }

    ExitCode::SUCCESS
}

fn initialize_logging(level: &str) -> Result<(), tracing_subscriber::filter::ParseError> {
    let filter = EnvFilter::builder().parse(format!(
        "vds_server={level},vds_core={level},vds_device_model={level}"
    ))?;
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(filter)
        .with_current_span(true)
        .with_span_list(true)
        .init();
    Ok(())
}
