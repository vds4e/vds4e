use vds_device_model::DeviceModel;
use vds_importer::{import_svd, svd::SvdPeripheral};
use vds_registers::AccessType;

const REALISTIC_STM32_SVD: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<device schemaVersion="1.3" xmlns:xs="http://www.w3.org/2001/XMLSchema-instance">
  <name>STM32F429</name>
  <version>1.0</version>
  <description>ARM 32-bit Cortex-M4 MCU</description>
  <addressUnitBits>8</addressUnitBits>
  <width>32</width>
  <size>32</size>
  <resetValue>0x00000000</resetValue>
  <resetMask>0xFFFFFFFF</resetMask>
  <peripherals>
    <peripheral>
      <name>SPI1</name>
      <description>Serial peripheral interface</description>
      <groupName>SPI</groupName>
      <baseAddress>0x40013000</baseAddress>
      <registers>
        <register>
          <name>CR1</name>
          <description>control register 1</description>
          <addressOffset>0x00</addressOffset>
          <size>16</size>
          <access>read-write</access>
          <resetValue>0x0000</resetValue>
          <fields>
            <field>
              <name>CPHA</name>
              <description>Clock phase</description>
              <bitOffset>0</bitOffset>
              <bitWidth>1</bitWidth>
              <access>read-write</access>
            </field>
            <field>
              <name>CPOL</name>
              <description>Clock polarity</description>
              <bitOffset>1</bitOffset>
              <bitWidth>1</bitWidth>
              <access>read-write</access>
            </field>
            <field>
              <name>MSTR</name>
              <description>Master selection</description>
              <bitOffset>2</bitOffset>
              <bitWidth>1</bitWidth>
              <access>read-write</access>
            </field>
            <field>
              <name>BR</name>
              <description>Baud rate control</description>
              <bitRange>[5:3]</bitRange>
              <access>read-write</access>
            </field>
            <field>
              <name>SPE</name>
              <description>SPI enable</description>
              <lsb>6</lsb>
              <msb>6</msb>
              <access>read-write</access>
            </field>
          </fields>
        </register>
        <register>
          <name>SR</name>
          <description>status register</description>
          <addressOffset>0x08</addressOffset>
          <size>16</size>
          <access>read-only</access>
          <resetValue>0x0002</resetValue>
          <fields>
            <field>
              <name>RXNE</name>
              <description>Receive buffer not empty</description>
              <bitOffset>0</bitOffset>
              <bitWidth>1</bitWidth>
              <access>read-only</access>
            </field>
            <field>
              <name>TXE</name>
              <description>Transmit buffer empty</description>
              <bitOffset>1</bitOffset>
              <bitWidth>1</bitWidth>
              <access>read-only</access>
            </field>
            <field>
              <name>BSY</name>
              <description>Busy flag</description>
              <bitOffset>7</bitOffset>
              <bitWidth>1</bitWidth>
              <access>read-only</access>
            </field>
          </fields>
        </register>
        <register>
          <name>DATA_%s</name>
          <description>Array of 4 buffer registers</description>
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
      <description>SPI2 inheriting from SPI1</description>
      <baseAddress>0x40003800</baseAddress>
    </peripheral>
  </peripherals>
</device>
"#;

#[test]
fn parses_comprehensive_svd_with_arrays_and_bitfield_formats() {
    let device = import_svd(REALISTIC_STM32_SVD).expect("parsing realistic SVD");
    assert_eq!(device.name, "STM32F429");
    assert_eq!(device.default_size, 32);

    let spi1 = device.peripheral("SPI1").expect("SPI1 exists");
    assert_eq!(spi1.base_address, 0x4001_3000);

    // CR1, SR, and DATA_0, DATA_1, DATA_2, DATA_3 = 6 registers total
    assert_eq!(spi1.registers.len(), 6);

    let cr1 = &spi1.registers[0];
    assert_eq!(cr1.name, "CR1");
    assert_eq!(cr1.size, 16);
    assert_eq!(cr1.access, AccessType::Rw);
    assert_eq!(cr1.fields.len(), 5);

    // Check Format 1: bitOffset + bitWidth
    assert_eq!(cr1.fields[0].name, "CPHA");
    assert_eq!(cr1.fields[0].lsb, 0);
    assert_eq!(cr1.fields[0].width, 1);

    // Check Format 2: bitRange [5:3]
    assert_eq!(cr1.fields[3].name, "BR");
    assert_eq!(cr1.fields[3].lsb, 3);
    assert_eq!(cr1.fields[3].width, 3);

    // Check Format 3: <lsb>6</lsb><msb>6</msb>
    assert_eq!(cr1.fields[4].name, "SPE");
    assert_eq!(cr1.fields[4].lsb, 6);
    assert_eq!(cr1.fields[4].width, 1);

    // Check Register Array expansion (dim)
    assert_eq!(spi1.registers[2].name, "DATA_0");
    assert_eq!(spi1.registers[2].address_offset, 0x10);
    assert_eq!(spi1.registers[3].name, "DATA_1");
    assert_eq!(spi1.registers[3].address_offset, 0x11);
    assert_eq!(spi1.registers[4].name, "DATA_2");
    assert_eq!(spi1.registers[4].address_offset, 0x12);
    assert_eq!(spi1.registers[5].name, "DATA_3");
    assert_eq!(spi1.registers[5].address_offset, 0x13);

    // Check derivedFrom inheritance
    let spi2 = device.peripheral("SPI2").expect("SPI2 exists");
    assert_eq!(spi2.base_address, 0x4000_3800);
    assert_eq!(spi2.registers.len(), 6);
    assert_eq!(spi2.registers[0].name, "CR1");
}

#[test]
fn converts_svd_to_schema_valid_device_model() {
    let raw_periph = r"
      <peripheral>
        <name>AD7991</name>
        <description>Analog Devices 4-channel 12-bit ADC</description>
        <baseAddress>0x28</baseAddress>
        <registers>
          <register>
            <name>RESULT</name>
            <description>Conversion result register</description>
            <addressOffset>0x00</addressOffset>
            <size>8</size>
            <access>read-only</access>
            <resetValue>0x00</resetValue>
          </register>
          <register>
            <name>CONFIG</name>
            <description>Configuration register</description>
            <addressOffset>0x02</addressOffset>
            <size>8</size>
            <access>read-write</access>
            <resetValue>0x00</resetValue>
          </register>
        </registers>
      </peripheral>
    ";

    let periph = SvdPeripheral::from_xml(raw_periph).expect("SVD snippet");
    let model = periph.to_device_model("i2c").expect("generates model");

    let yaml = serde_yaml::to_string(&model).expect("serializes to YAML");
    let parsed_model =
        DeviceModel::from_yaml(&yaml).expect("validates against DEVICE_MODEL_SCHEMA");
    assert_eq!(parsed_model.device.id, "ad7991");
    assert_eq!(parsed_model.device.bus, "i2c");
    assert_eq!(parsed_model.device.registers.len(), 2);
}

fn peripheral(registers: &str) -> SvdPeripheral {
    SvdPeripheral::from_xml(&format!(
        "<peripheral><name>DEMO</name><baseAddress>0</baseAddress><registers>{registers}</registers></peripheral>"
    ))
    .expect("SVD snippet")
}

#[test]
fn refuses_to_invent_spi_commands() {
    let error = peripheral(
        "<register><name>ID</name><addressOffset>0</addressOffset><size>8</size></register>",
    )
    .to_device_model("spi")
    .expect_err("SVD holds no SPI commands");
    assert!(error.to_string().contains("SPI commands"), "{error}");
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
