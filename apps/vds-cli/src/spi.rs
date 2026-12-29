//! One SPI transaction over the data-plane socket.

use std::path::PathBuf;

use tokio::net::UnixStream;
use vds_protocol::{
    framing::{read_message, write_message},
    v1::{
        ClientRequest, ErrorCode, ServerResponse, SpiLaneWidth, SpiTransferRate,
        SpiTransferRequest, SpiWireConfig, client_request, server_response,
    },
};

/// Transmit bytes; a type of its own because clap reads `Vec` as "repeatable".
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Bytes(Vec<u8>);

#[derive(Debug, clap::Args)]
pub struct Arguments {
    /// Data-plane socket of the server
    #[arg(long, value_name = "PATH")]
    socket: PathBuf,
    /// Device ID
    #[arg(long, value_name = "ID")]
    device: String,
    /// Bytes to send, for example 9F, "EF 40 18" or 0xEF,0x40,0x18
    #[arg(long, value_name = "HEX", value_parser = parse_hex)]
    tx: Bytes,
    /// Number of bytes to receive after the transmit bytes
    #[arg(long, value_name = "N", default_value_t = 0)]
    rx_length: u32,
    /// SPI mode, 0 to 3
    #[arg(long, value_name = "MODE", default_value_t = 0)]
    mode: u32,
    /// Bits per word
    #[arg(long, value_name = "N", default_value_t = 8)]
    bits: u32,
    /// Clock frequency; 0 leaves it unspecified
    #[arg(long, value_name = "HZ", default_value_t = 0)]
    speed_hz: u64,
    /// Lanes of the command phase: 1, 2 or 4
    #[arg(long, value_name = "LANES", default_value = "1", value_parser = parse_lane)]
    command_width: SpiLaneWidth,
    /// Lanes of the address phase: 1, 2 or 4
    #[arg(long, value_name = "LANES", default_value = "1", value_parser = parse_lane)]
    address_width: SpiLaneWidth,
    /// Lanes of the data phase: 1, 2 or 4
    #[arg(long, value_name = "LANES", default_value = "1", value_parser = parse_lane)]
    data_width: SpiLaneWidth,
    /// Transfer rate: str or dtr
    #[arg(long, value_name = "RATE", default_value = "str", value_parser = parse_rate)]
    rate: SpiTransferRate,
    /// Dummy cycles between address and data
    #[arg(long, value_name = "N", default_value_t = 0)]
    dummy_cycles: u32,
    /// Send the least significant bit first
    #[arg(long)]
    lsb_first: bool,
}

/// Sends one transaction and returns the received bytes.
///
/// # Errors
/// Returns an error if the socket fails or the server rejects the transfer.
pub async fn transfer(arguments: Arguments) -> Result<Vec<u8>, String> {
    let wire = SpiWireConfig {
        mode: arguments.mode,
        bits_per_word: arguments.bits,
        max_speed_hz: arguments.speed_hz,
        command_width: arguments.command_width.into(),
        address_width: arguments.address_width.into(),
        data_width: arguments.data_width.into(),
        rate: arguments.rate.into(),
        dummy_cycles: arguments.dummy_cycles,
        lsb_first: arguments.lsb_first,
    };
    let mut stream = UnixStream::connect(&arguments.socket)
        .await
        .map_err(|error| {
            format!(
                "failed to connect to {}: {error}",
                arguments.socket.display()
            )
        })?;
    let request = ClientRequest {
        request_id: 1,
        payload: Some(client_request::Payload::SpiTransfer(SpiTransferRequest {
            device_id: arguments.device,
            tx: arguments.tx.0,
            wire: Some(wire),
            rx_length: arguments.rx_length,
        })),
    };
    write_message(&mut stream, &request)
        .await
        .map_err(|error| format!("failed to send request: {error}"))?;
    let response: ServerResponse = read_message(&mut stream)
        .await
        .map_err(|error| format!("failed to read response: {error}"))?;
    if response.request_id != request.request_id {
        return Err(format!(
            "response request id {} does not match {}",
            response.request_id, request.request_id
        ));
    }

    match response.result {
        Some(server_response::Result::SpiTransfer(response)) => Ok(response.rx),
        Some(server_response::Result::Error(error)) => {
            let code = ErrorCode::try_from(error.code).unwrap_or(ErrorCode::Unspecified);
            Err(format!("server returned {code:?}: {}", error.message))
        }
        Some(
            server_response::Result::GpioExchange(_)
            | server_response::Result::I2cTransfer(_)
            | server_response::Result::UartTransfer(_)
            | server_response::Result::EthernetFrame(_),
        ) => Err("server returned a response for a different bus".to_owned()),
        None => Err("server response has no result".to_owned()),
    }
}

fn parse_hex(value: &str) -> Result<Bytes, String> {
    let normalized = value
        .replace("0x", "")
        .replace("0X", "")
        .replace([',', ':', '-'], " ");
    let tokens = normalized.split_whitespace().collect::<Vec<_>>();
    if tokens.is_empty() {
        return Err("must contain at least one byte".to_owned());
    }

    if tokens.len() == 1 && tokens[0].len() > 2 {
        let token = tokens[0];
        if token.len() % 2 != 0 {
            return Err(format!("hex value '{token}' has an odd number of digits"));
        }
        return (0..token.len())
            .step_by(2)
            .map(|index| parse_byte(token.get(index..index + 2).unwrap_or(token)))
            .collect::<Result<_, _>>()
            .map(Bytes);
    }

    tokens
        .into_iter()
        .map(parse_byte)
        .collect::<Result<_, _>>()
        .map(Bytes)
}

fn parse_byte(value: &str) -> Result<u8, String> {
    u8::from_str_radix(value, 16).map_err(|_| format!("invalid hex byte '{value}'"))
}

/// Formats bytes as `EF 40 18`.
pub fn format_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_lane(value: &str) -> Result<SpiLaneWidth, String> {
    match value {
        "1" | "single" => Ok(SpiLaneWidth::Single),
        "2" | "dual" => Ok(SpiLaneWidth::Dual),
        "4" | "quad" => Ok(SpiLaneWidth::Quad),
        _ => Err("expected 1/single, 2/dual, or 4/quad".to_owned()),
    }
}

fn parse_rate(value: &str) -> Result<SpiTransferRate, String> {
    match value {
        "str" => Ok(SpiTransferRate::Str),
        "dtr" => Ok(SpiTransferRate::Dtr),
        _ => Err("expected str or dtr".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_compact_and_separated_hex() {
        for (text, bytes) in [
            ("9F", vec![0x9f]),
            ("EF4018", vec![0xef, 0x40, 0x18]),
            ("EF 40 18", vec![0xef, 0x40, 0x18]),
            ("0xEF,0x40,0x18", vec![0xef, 0x40, 0x18]),
        ] {
            assert_eq!(parse_hex(text), Ok(Bytes(bytes)), "{text}");
        }
        for text in ["", "ABC", "XY", "a\u{e9}b"] {
            assert!(parse_hex(text).is_err(), "{text}");
        }
    }
}
