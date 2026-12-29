//! HTTP requests through the system `curl`.

use std::{
    io::Write as _,
    process::{Command, Output, Stdio},
};

/// Authorization to present with a request.
pub enum Credential<'a> {
    Basic(&'a str, &'a str),
    Bearer(&'a str),
}

impl Credential<'_> {
    /// The credential as a curl config line.
    pub fn config(&self) -> Result<String, String> {
        let (option, value) = match self {
            Self::Basic(user, token) => ("user", format!("{user}:{token}")),
            Self::Bearer(token) => ("header", format!("Authorization: Bearer {token}")),
        };
        if value.chars().any(char::is_control) {
            return Err("the registry credential contains control characters".to_owned());
        }
        let value = value.replace('\\', "\\\\").replace('"', "\\\"");
        Ok(format!("{option} = \"{value}\"\n"))
    }
}

/// Runs curl. A credential is passed as a config on stdin, because other local
/// users can read process arguments.
fn run_curl(command: &mut Command, credential: Option<&Credential>) -> Result<Output, String> {
    let failed = |err: std::io::Error| format!("failed to invoke curl: {err}");
    let config = credential.map(Credential::config).transpose()?;
    if config.is_some() {
        command.args(["--config", "-"]);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    if let (Some(mut stdin), Some(config)) = (child.stdin.take(), config) {
        stdin.write_all(config.as_bytes()).map_err(failed)?;
    }
    child.wait_with_output().map_err(failed)
}

/// Final HTTP status and body of a request.
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Response {
    /// A short excerpt of the body for error messages.
    pub fn excerpt(&self) -> String {
        let text = String::from_utf8_lossy(&self.body);
        let excerpt = text.trim().chars().take(200).collect::<String>();
        format!("HTTP {} {excerpt}", self.status)
    }
}

/// Performs one request and reports the final HTTP status.
///
/// # Errors
/// Returns an error if curl cannot run or gets no HTTP response.
pub fn request(
    command: &mut Command,
    url: &str,
    credential: Option<&Credential>,
) -> Result<Response, String> {
    command.args(["--write-out", "\n%{http_code}"]).arg(url);
    let output = run_curl(command, credential)?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let mut body = output.stdout;
    let split = body.iter().rposition(|byte| *byte == b'\n').unwrap_or(0);
    let status = std::str::from_utf8(&body[split..])
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .ok_or_else(|| "curl did not report an HTTP status".to_owned())?;
    body.truncate(split);
    Ok(Response { status, body })
}
