//! # VDS4E Hardware Importer (`vds-importer`)
//!
//! Provides declarative peripheral and register map generation directly from:
//! 1. **CMSIS-SVD** (XML format detailing peripherals, registers, and bitfields).
//! 2. **Device Tree Source** (DTS / DTBO snippets detailing buses, addresses, and compatible strings).
//!
//! Outputs schema-valid VDS4E device models and virtual board drafts without
//! embedding any proprietary or target-specific emulation code in the host Linux ABI adapters.

pub mod dts;
pub mod error;
pub mod svd;
pub mod wiring;
pub mod xml;

use std::path::Path;

pub use dts::{BusType, DeviceStubDraft, DtsNode, DtsValue, VirtualBoardDraft, VirtualBusDraft};
pub use error::{ImporterError, Result};
pub use svd::{SvdDevice, SvdField, SvdPeripheral, SvdRegister};
pub use vds_device_model::DeviceModel;
pub use wiring::{
    DEFAULT_GPIO_LINES, GpioInterruptDraft, IRQ_REGISTER, IRQ_SIGNAL, add_interrupt_output,
    interrupt_topology_yaml,
};
pub use xml::XmlElement;

/// Parses a CMSIS-SVD document from an XML string.
///
/// # Errors
/// Returns [`ImporterError`] on syntax errors or invalid SVD structure.
pub fn import_svd(xml: &str) -> Result<SvdDevice> {
    SvdDevice::from_xml(xml)
}

/// Parses Device Tree source (DTS / DTBO) and produces a virtual board draft.
///
/// # Errors
/// Returns [`ImporterError`] on syntax or parsing errors.
pub fn import_dts(dts_source: &str) -> Result<VirtualBoardDraft> {
    VirtualBoardDraft::from_dts(dts_source)
}

/// Loads and parses Device Tree source from a file.
///
/// # Errors
/// Returns [`ImporterError`] on file I/O or parsing errors.
pub fn import_dts_file(path: impl AsRef<Path>) -> Result<VirtualBoardDraft> {
    VirtualBoardDraft::from_file(path)
}

/// Serializes a device model as package `model/device.yaml` content.
///
/// # Errors
/// Returns [`ImporterError`] on serialization failure.
pub fn export_model_yaml(model: &DeviceModel) -> Result<String> {
    serde_yaml::to_string(model).map_err(ImporterError::from)
}

/// Merges a Device Tree peripheral stub with register definitions from an SVD peripheral.
///
/// Connectivity (bus type, address) comes from the DTS stub, while register maps
/// and bitfields are imported from SVD. I2C devices get one register per byte,
/// as in [`SvdPeripheral::to_device_model`].
///
/// # Errors
/// Returns [`ImporterError`] if the resulting device model cannot be formed.
pub fn merge_stub_and_svd(
    stub: &DeviceStubDraft,
    peripheral: &SvdPeripheral,
) -> Result<DeviceModel> {
    let mut model = stub.to_device_model()?;
    if peripheral.registers.is_empty() {
        return Ok(model);
    }
    if let Some(i2c) = &mut model.device.i2c {
        i2c.register_address_bytes = peripheral.i2c_register_address_bytes()?;
        model.device.registers = peripheral.to_byte_registers();
    } else {
        model.device.registers = peripheral.to_vds_registers(false);
    }
    Ok(model)
}
