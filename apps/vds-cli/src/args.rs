//! Command-line definition.

use std::path::PathBuf;

use clap::{Args, CommandFactory as _, Parser, Subcommand, builder::NonEmptyStringValueParser};
use vds_core::device_package::DeviceBusKind;

use crate::{adapter, doctor, mcp, oci::OciReference, spi};

/// Develop and test embedded Linux applications against virtual devices.
#[derive(Debug, Parser)]
#[command(
    name = "vds-cli",
    version,
    args_override_self = true,
    max_term_width = 100,
    after_help = "Examples:\n  vds-cli doctor\n  vds-cli device-package validate ./my-sensor\n  vds-cli adapter list\n\nRun 'vds-cli <COMMAND> --help' for command-specific usage."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Diagnose host kernel modules, adapters, and configuration
    Doctor(doctor::Arguments),
    /// Send a single SPI transaction over the Unix data-plane socket
    SpiTransfer(spi::Arguments),
    /// Run declarative test scenarios headlessly
    Scenario {
        #[command(subcommand)]
        command: Option<ScenarioCommand>,
    },
    /// Create, validate, pack, unpack, and publish device packages
    #[command(visible_alias = "package")]
    DevicePackage {
        #[command(subcommand)]
        command: Option<DevicePackageCommand>,
    },
    /// Import hardware descriptions into draft device packages
    Import {
        #[command(subcommand)]
        command: Option<ImportCommand>,
    },
    /// Manage the host adapters of a running server
    Adapter(adapter::Arguments),
    /// Run a Model Context Protocol (MCP) stdio server for AI agents
    Mcp(mcp::Arguments),
}

#[derive(Debug, Subcommand)]
pub enum ScenarioCommand {
    /// Run one scenario against the configured device packages
    Run(ScenarioRunArguments),
}

#[derive(Debug, Args)]
pub struct ScenarioRunArguments {
    /// Scenario YAML file
    pub scenario: PathBuf,
    /// Server configuration [default: config/vds-server.yaml, then /etc/vds4e/vds-server.yaml]
    #[arg(long, value_name = "PATH")]
    pub config: Option<PathBuf>,
    /// Write the scenario result as JSON to PATH
    #[arg(long, value_name = "PATH")]
    pub json_output: Option<PathBuf>,
    #[arg(help = "Write a JUnit XML report to PATH", long, value_name = "PATH")]
    pub junit_output: Option<PathBuf>,
    #[arg(help = "Run identifier recorded in the JUnit report", long, value_name = "ID", default_value = "cli", allow_hyphen_values = true, value_parser = free_text)]
    pub run_id: String,
    #[arg(help = "Scenario revision recorded in the JUnit report", long, value_name = "N", default_value_t = 1, value_parser = clap::value_parser!(u64).range(1..))]
    pub revision: u64,
}

#[derive(Debug, Subcommand)]
pub enum DevicePackageCommand {
    /// Check a package and the runtime model it declares
    Validate {
        /// Package directory
        path: PathBuf,
        /// Print the result as JSON
        #[arg(long)]
        json: bool,
    },
    /// Create a package directory with a starter model
    New(NewArguments),
    /// Pack a package directory into a reproducible .tar.gz archive
    Pack {
        /// Package directory
        path: PathBuf,
        /// Archive file or directory [default: ID-VERSION.tar.gz]
        #[arg(long, value_name = "ARCHIVE.tar.gz")]
        output: Option<PathBuf>,
    },
    /// Unpack and verify a package archive
    Unpack {
        /// Package archive
        archive: PathBuf,
        /// Directory to extract into
        #[arg(long, value_name = "DIR")]
        output: PathBuf,
    },
    /// Publish a package to an OCI registry
    Push {
        /// Package directory or archive
        path: PathBuf,
        /// OCI reference, for example ghcr.io/org/repo:tag
        #[arg(long, value_name = "REPO:TAG", value_parser = OciReference::parse)]
        target: OciReference,
        #[command(flatten)]
        token: Token,
    },
    /// Download a package from an OCI registry
    Pull {
        /// OCI reference, for example ghcr.io/org/repo:tag
        #[arg(value_name = "REPO:TAG", value_parser = OciReference::parse)]
        target: OciReference,
        /// Directory to create; it must be absent or empty
        #[arg(long, value_name = "DIR")]
        output: PathBuf,
        #[command(flatten)]
        token: Token,
    },
    /// Download a package and register it in a server configuration
    Install {
        /// OCI reference, for example ghcr.io/org/repo:tag
        #[arg(value_name = "REPO:TAG", value_parser = OciReference::parse)]
        target: OciReference,
        /// Directory to create [default: device-models/REPO]
        #[arg(long, visible_alias = "output-dir", value_name = "DIR")]
        output: Option<PathBuf>,
        /// Server configuration to update [default: config/vds-server.yaml]
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
        #[command(flatten)]
        token: Token,
    },
    /// Remove a package from the device store
    #[command(visible_alias = "remove")]
    Uninstall {
        /// Package ID
        id: String,
    },
    /// List the packages an owner has published on ghcr.io
    List {
        /// GitHub user or organization
        #[arg(default_value = "vds4e")]
        owner: String,
        /// Print the result as JSON
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        token: Token,
    },
}

#[derive(Debug, Args)]
pub struct Token {
    #[arg(help = "Registry token; prefer VDS_REGISTRY_TOKEN, because arguments are visible to other users", long, allow_hyphen_values = true, value_parser = free_text)]
    pub token: Option<String>,
}

#[derive(Debug, Args)]
pub struct NewArguments {
    /// Directory to create
    pub path: PathBuf,
    /// Package ID: lower-case letters, digits and '-'
    #[arg(long)]
    pub id: String,
    /// Display name
    #[arg(long, allow_hyphen_values = true, value_parser = free_text)]
    pub name: String,
    /// Device bus: spi, i2c, gpio, ethernet, uart, can, usb or custom
    #[arg(long, value_parser = parse_bus)]
    pub bus: DeviceBusKind,
}

#[derive(Debug, Subcommand)]
pub enum ImportCommand {
    /// Draft packages, GPIO banks and interrupt wiring from a Device Tree source
    Dts(ImportDtsArguments),
    /// Draft I2C register packages from the peripherals of a CMSIS-SVD file
    Svd(ImportSvdArguments),
}

#[derive(Debug, Args)]
pub struct ImportDtsArguments {
    /// Device Tree source file
    #[arg(value_name = "SOURCE.dts")]
    pub source: PathBuf,
    /// Directory for the generated packages; it must be absent or empty
    #[arg(long, value_name = "DIR")]
    pub output: PathBuf,
    /// Include nodes whose status is not "okay"
    #[arg(long)]
    pub include_disabled: bool,
    /// Print the result as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ImportSvdArguments {
    /// CMSIS-SVD file
    #[arg(value_name = "SOURCE.svd")]
    pub source: PathBuf,
    /// Directory for the generated packages; it must be absent or empty
    #[arg(long, value_name = "DIR")]
    pub output: PathBuf,
    /// Peripheral to import; repeat for more [default: all that can be drafted]
    #[arg(long = "peripheral", value_name = "NAME", value_parser = NonEmptyStringValueParser::new())]
    pub peripherals: Vec<String>,
    /// Print the result as JSON
    #[arg(long)]
    pub json: bool,
}

/// Prints the help of a command group to standard output.
pub fn print_group_help(group: &str) {
    let mut root = Cli::command();
    root.build();
    let command = root.find_subcommand_mut(group).expect("known command");
    print!("{}", command.render_help());
}

/// Text that may start with one hyphen. Two mean that the value was left out.
fn free_text(value: &str) -> Result<String, String> {
    if value.starts_with("--") {
        Err("a value is required before the next option".to_owned())
    } else {
        Ok(value.to_owned())
    }
}

fn parse_bus(value: &str) -> Result<DeviceBusKind, String> {
    match value.to_ascii_lowercase().as_str() {
        "spi" => Ok(DeviceBusKind::Spi),
        "i2c" => Ok(DeviceBusKind::I2c),
        "gpio" => Ok(DeviceBusKind::Gpio),
        "ethernet" | "eth" => Ok(DeviceBusKind::Ethernet),
        "uart" => Ok(DeviceBusKind::Uart),
        "can" => Ok(DeviceBusKind::Can),
        "usb" => Ok(DeviceBusKind::Usb),
        "custom" => Ok(DeviceBusKind::Custom),
        _ => Err("expected spi, i2c, gpio, ethernet, uart, can, usb, or custom".to_owned()),
    }
}
