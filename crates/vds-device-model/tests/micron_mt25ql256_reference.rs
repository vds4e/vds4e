use std::{sync::Arc, time::Duration};

use vds_core::{clock::ManualClock, device::Device};
use vds_device_model::{DeviceModel, GenericSpiDevice};

const MODEL: &str =
    include_str!("../../../device-models/examples/micron-mt25ql256aba8esf-0sit/model/device.yaml");
const MICRON_FLOW: &str = include_str!(
    "../../../device-models/examples/micron-mt25ql256aba8esf-0sit/flows/behavior.yaml"
);

fn wait(device: &GenericSpiDevice, clock: &ManualClock, microseconds: u64) {
    clock.advance(Duration::from_micros(microseconds)).unwrap();
    device.run_due_events().unwrap();
}

fn program(device: &GenericSpiDevice, clock: &ManualClock, address: u8, data: &[u8]) {
    device.transfer(&[0x06]).unwrap();
    let request = [&[0x12, 0x00, 0x10, 0x00, address], data].concat();
    device.transfer(&request).unwrap();
    wait(device, clock, 120);
}

fn read(device: &GenericSpiDevice, address: u8) -> Vec<u8> {
    let request = [0x13, 0x00, 0x10, 0x00, address, 0x00, 0x00];
    device.transfer(&request).unwrap().response
}

#[test]
fn the_flash_resets_programs_erases_and_reads_like_the_datasheet() {
    let clock = Arc::new(ManualClock::default());
    let mut model = DeviceModel::from_yaml(MODEL).unwrap();
    model.apply_behavior_flow(MICRON_FLOW, ".").unwrap();
    let device = model.into_spi_device_with_clock(clock.clone()).unwrap();
    wait(&device, &clock, 1);
    device.transfer(&[0x66]).unwrap();
    device.transfer(&[0x99]).unwrap();
    wait(&device, &clock, 1);
    // Applications clock out one dummy byte to read the status.
    assert_eq!(device.transfer(&[0x05, 0x00]).unwrap().response, [0x00]);

    // Programming only clears bits; an erase sets them.
    program(&device, &clock, 0x10, &[0x0F, 0xA5]);
    program(&device, &clock, 0x10, &[0xF1]);
    assert_eq!(read(&device, 0x10), [0x01, 0xA5]);
    device.transfer(&[0x06]).unwrap();
    device.transfer(&[0x21, 0x00, 0x10, 0x00, 0x00]).unwrap();
    wait(&device, &clock, 50_000);
    assert_eq!(read(&device, 0x10), [0xFF, 0xFF]);

    device.transfer(&[0x06]).unwrap();
    let error = device
        .transfer(&[0x12, 0x00, 0x10, 0x00, 0xFF, 0xAA, 0x55])
        .unwrap_err();
    assert!(error.to_string().contains("page boundary"));
}
