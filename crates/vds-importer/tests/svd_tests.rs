use vds_device_model::DeviceModel;
use vds_importer::{import_svd, svd::SvdPeripheral};
use vds_registers::AccessType;

const STM32_SVD: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<device schemaVersion="1.3" xmlns:xs="http://www.w3.org/2001/XMLSchema-instance">
  <name>STM32F429</name>
  <size>32</size>
  <resetValue>0x00000000</resetValue>
  <peripherals>
    <peripheral>
      <name>SPI1</name>
      <baseAddress>0x40013000</baseAddress>
      <registers>
        <register>
          <name>CR1</name>
          <addressOffset>0x00</addressOffset>
          <size>16</size>
          <access>read-write</access>
          <resetValue>0x0000</resetValue>
          <fields>
            <field>
              <name>CPHA</name>
              <bitOffset>0</bitOffset>
              <bitWidth>1</bitWidth>
              <access>read-write</access>
            </field>
            <field>
              <name>BR</name>
              <bitRange>[5:3]</bitRange>
              <access>read-write</access>
            </field>
            <field>
              <name>SPE</name>
              <lsb>6</lsb>
              <msb>6</msb>
              <access>read-write</access>
            </field>
          </fields>
        </register>
        <register>
          <name>DATA_%s</name>
          <addressOffset>0x10</addressOffset>
          <size>8</size>
          <access>read-write</access>
          <resetValue>0x00</resetValue>
          <dim>4</dim>
          <dimIncrement>1</dimIncrement>
          <dimIndex>0-3</dimIndex>
        </register>
      </registers>
    </peripheral>
    <peripheral derivedFrom="SPI1">
      <name>SPI2</name>
      <baseAddress>0x40003800</baseAddress>
    </peripheral>
  </peripherals>
</device>
"#;

#[test]
fn reads_field_notations_register_arrays_and_derived_peripherals() {
    let device = import_svd(STM32_SVD).expect("parsing realistic SVD");
    let spi1 = device.peripheral("SPI1").expect("SPI1 exists");
    assert_eq!(spi1.base_address, 0x4001_3000);
    let registers = spi1
        .registers
        .iter()
        .map(|register| {
            (
                register.name.as_str(),
                register.address_offset,
                register.size,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        registers,
        [
            ("CR1", 0x00, 16),
            ("DATA_0", 0x10, 8),
            ("DATA_1", 0x11, 8),
            ("DATA_2", 0x12, 8),
            ("DATA_3", 0x13, 8),
        ]
    );
    // bitOffset with bitWidth, bitRange, and lsb with msb.
    let fields = spi1.registers[0]
        .fields
        .iter()
        .map(|field| (field.name.as_str(), field.lsb, field.width))
        .collect::<Vec<_>>();
    assert_eq!(fields, [("CPHA", 0, 1), ("BR", 3, 3), ("SPE", 6, 1)]);

    let spi2 = device.peripheral("SPI2").expect("SPI2 exists");
    assert_eq!(spi2.base_address, 0x4000_3800);
    assert_eq!(spi2.registers.len(), 5);
}

fn peripheral(registers: &str) -> SvdPeripheral {
    SvdPeripheral::from_xml(&format!(
        "<peripheral><name>DEMO</name><baseAddress>0</baseAddress><registers>{registers}</registers></peripheral>"
    ))
    .expect("SVD snippet")
}

#[test]
fn i2c_register_address_covers_the_last_byte() {
    let address_bytes = |offset: &str, size: u8| {
        peripheral(&format!(
            "<register><name>R</name><addressOffset>{offset}</addressOffset><size>{size}</size></register>"
        ))
        .to_device_model("i2c")
        .map(|model| model.device.i2c.unwrap().register_address_bytes)
    };
    assert_eq!(address_bytes("0xFF", 8).unwrap(), 1);
    assert_eq!(address_bytes("0xFF", 16).unwrap(), 2);
    assert_eq!(address_bytes("0x10000", 8).unwrap(), 3);
    assert_eq!(address_bytes("0xFFFFFFFC", 32).unwrap(), 4);
    assert!(address_bytes("0xFFFFFFFD", 32).is_err());
    assert!(peripheral("").to_device_model("i2c").is_err());
}

#[test]
fn i2c_draft_keeps_every_bit_of_odd_sized_registers() {
    let model = peripheral(
        "<register><name>FLAGS</name><addressOffset>0</addressOffset><size>4</size><resetValue>0x5</resetValue></register>
         <register><name>LEVEL</name><addressOffset>2</addressOffset><size>12</size><resetValue>0xABC</resetValue></register>",
    )
    .to_device_model("i2c")
    .expect("generates model");
    let registers = model
        .device
        .registers
        .iter()
        .map(|register| {
            (
                register.name.as_str(),
                register.address,
                register.reset_value,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        registers,
        [("FLAGS", 0, 0x5), ("LEVEL_0", 2, 0xBC), ("LEVEL_1", 3, 0xA)]
    );
}

#[test]
fn i2c_draft_splits_bit_fields_that_cross_a_byte() {
    let model = peripheral(
        "<register><name>CTRL</name><addressOffset>0</addressOffset><size>32</size><fields>
           <field><name>EN</name><bitOffset>0</bitOffset><bitWidth>1</bitWidth></field>
           <field><name>LIMIT</name><description>Alarm limit</description><bitRange>[20:6]</bitRange><access>read-only</access></field>
         </fields></register>",
    )
    .to_device_model("i2c")
    .expect("generates model");
    let fields = model
        .device
        .registers
        .iter()
        .flat_map(|register| {
            register.bitfields.iter().map(|field| {
                (
                    register.name.as_str(),
                    field.name.as_str(),
                    field.lsb,
                    field.width,
                )
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(
        fields,
        [
            ("CTRL_0", "EN", 0, 1),
            ("CTRL_0", "LIMIT[1:0]", 6, 2),
            ("CTRL_1", "LIMIT[9:2]", 0, 8),
            ("CTRL_2", "LIMIT[14:10]", 0, 5),
        ]
    );
    let part = &model.device.registers[1].bitfields[0];
    assert_eq!(part.access, AccessType::Ro);
    assert_eq!(part.description, "Alarm limit");
    let yaml = vds_importer::export_model_yaml(&model).expect("serializes");
    DeviceModel::from_yaml(&yaml).expect("schema accepts the parts");
}

#[test]
fn merging_into_an_i2c_stub_gives_byte_registers() {
    let board = vds_importer::import_dts(
        r#"&i2c1 { chip@48 { compatible = "demo,chip"; reg = <0x48>; }; };"#,
    )
    .expect("DTS snippet");
    let svd = peripheral(
        "<register><name>LEVEL</name><addressOffset>0x100</addressOffset><size>16</size></register>",
    );
    let model = vds_importer::merge_stub_and_svd(&board.devices[0], &svd).expect("merges");
    assert_eq!(model.device.i2c.unwrap().register_address_bytes, 2);
    assert!(
        model
            .device
            .registers
            .iter()
            .all(|register| register.width_bits == 8)
    );
    assert_eq!(model.device.registers.len(), 2);
}
