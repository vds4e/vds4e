use std::process::ExitCode;

use clap::Parser as _;

mod adapter;
mod args;
mod config;
mod doctor;
mod http;
mod import;
mod mcp;
mod oci;
mod package;
mod scaffold;
mod scenario;
mod sha256;
mod spi;
mod validate;

use args::{Cli, Command, DevicePackageCommand, ImportCommand, ScenarioCommand, print_group_help};
use vds_scenario::ResultStatus;

#[tokio::main]
async fn main() -> ExitCode {
    let Some(command) = Cli::parse().command else {
        print!("{}", <Cli as clap::CommandFactory>::command().render_help());
        return ExitCode::SUCCESS;
    };
    match run(command).await {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(command: Command) -> Result<ExitCode, String> {
    match command {
        Command::Doctor(arguments) => return Ok(doctor::run(&arguments)),
        Command::SpiTransfer(arguments) => {
            let rx = spi::transfer(arguments).await?;
            println!("RX: {}", spi::format_hex(&rx));
        }
        Command::Scenario { command: None } => print_group_help("scenario"),
        Command::Scenario {
            command: Some(ScenarioCommand::Run(arguments)),
        } => {
            if scenario::run(&arguments)? != ResultStatus::Passed {
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::DevicePackage { command: None } => print_group_help("device-package"),
        Command::DevicePackage {
            command: Some(command),
        } => device_package(command)?,
        Command::Import { command: None } => print_group_help("import"),
        Command::Import {
            command: Some(ImportCommand::Dts(arguments)),
        } => import::dts::run(&arguments)?,
        Command::Import {
            command: Some(ImportCommand::Svd(arguments)),
        } => import::svd::run(&arguments)?,
        Command::Adapter(arguments) => adapter::run(&arguments)?,
        Command::Mcp(arguments) => mcp::run(&arguments).await?,
    }
    Ok(ExitCode::SUCCESS)
}

fn device_package(command: DevicePackageCommand) -> Result<(), String> {
    match command {
        DevicePackageCommand::Validate { path, json } => validate::run(&path, json),
        DevicePackageCommand::New(arguments) => scaffold::run(&arguments),
        DevicePackageCommand::Pack { path, output } => {
            package::pack_device_package(&path, output.as_deref()).map(drop)
        }
        DevicePackageCommand::Unpack { archive, output } => {
            package::unpack_device_package(&archive, &output).map(drop)
        }
        DevicePackageCommand::Push {
            path,
            target,
            token,
        } => oci::push_device_package(&target, &path, token.token.as_deref()),
        DevicePackageCommand::Pull {
            target,
            output,
            token,
        } => oci::pull_device_package(&target, &output, token.token.as_deref()).map(drop),
        DevicePackageCommand::Install {
            target,
            output,
            config,
            token,
        } => oci::install_device_package(
            &target,
            output.as_deref(),
            config.as_deref(),
            token.token.as_deref(),
        )
        .map(drop),
        DevicePackageCommand::Uninstall { id } => {
            let path = vds_core::device_package::uninstall_device_package(&id)
                .map_err(|error| error.to_string())?;
            println!("uninstalled device package '{id}' from {}", path.display());
            Ok(())
        }
        DevicePackageCommand::List { owner, json, token } => {
            oci::print_packages(&owner, json, token.token.as_deref())
        }
    }
}

/// Prints a JSON document on one line, as `doctor --json` does.
fn print_json(document: &impl serde::Serialize) -> Result<(), String> {
    let json = serde_json::to_string(document).map_err(|error| error.to_string())?;
    println!("{json}");
    Ok(())
}
