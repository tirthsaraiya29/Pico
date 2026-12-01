//! Network diagnostics and connectivity tools.
use async_trait::async_trait;
use pico_core::error::{PicoError, Result};
use pico_core::traits::{PermissionTier, Tool};
use serde_json::{json, Value};
use std::net::IpAddr;
use std::str::FromStr;
use std::time::Duration;

const MAX_PING_OUTPUT_BYTES: usize = 64 * 1024;

fn valid_ping_host(host: &str) -> bool {
    if host.is_empty()
        || host.len() > 253
        || host.starts_with('-')
        || host.chars().any(char::is_control)
    {
        return false;
    }
    if IpAddr::from_str(host).is_ok() {
        return true;
    }
    let hostname = host.strip_suffix('.').unwrap_or(host);
    !hostname.is_empty()
        && hostname.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.as_bytes()[0].is_ascii_alphanumeric()
                && label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// Tool to test network latency via a bounded ping subprocess.
pub struct PingHostTool;

#[async_trait]
impl Tool for PingHostTool {
    fn name(&self) -> &str {
        "network.ping"
    }

    fn description(&self) -> &str {
        "Tests network latency and round-trip time to a specified host or IP address."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "host": { "type": "string", "description": "Host name or IP address (e.g. 1.1.1.1, google.com)" }
            },
            "required": ["host"],
            "additionalProperties": false
        })
    }

    fn permission_tier(&self) -> PermissionTier {
        PermissionTier::ReadOnly
    }

    async fn execute(&self, arguments: Value) -> Result<Value> {
        let host = arguments
            .get("host")
            .and_then(Value::as_str)
            .unwrap_or("1.1.1.1");
        if !valid_ping_host(host) {
            return Err(PicoError::Security(
                "Invalid host name or IP address".into(),
            ));
        }

        let mut command = tokio::process::Command::new("ping");
        command.kill_on_drop(true);
        #[cfg(target_os = "windows")]
        command.args(["-n", "2", "-w", "2000", host]);
        #[cfg(target_os = "linux")]
        command.args(["-c", "2", "-W", "2", host]);
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        return Err(PicoError::Platform(
            "Ping is supported on Windows and Linux only".into(),
        ));

        let output = tokio::time::timeout(Duration::from_secs(7), command.output())
            .await
            .map_err(|_| PicoError::Timeout(7000))?
            .map_err(|e| PicoError::Platform(format!("Failed to execute ping: {}", e)))?;

        let mut stdout = output.stdout;
        stdout.truncate(MAX_PING_OUTPUT_BYTES);
        let text = String::from_utf8_lossy(&stdout).trim().to_string();
        Ok(json!({
            "host": host,
            "success": output.status.success(),
            "exit_code": output.status.code(),
            "output": text
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ping_host_validation_rejects_option_and_injection_payloads() {
        for host in ["-n", "host;whoami", "x$(id)", "bad host", "a|b", "x\ny"] {
            assert!(!valid_ping_host(host), "accepted unsafe host {host:?}");
        }
        for host in [
            "127.0.0.1",
            "2001:4860:4860::8888",
            "example.com",
            "sub-domain.example.org",
        ] {
            assert!(valid_ping_host(host), "rejected valid host {host:?}");
        }
    }
}
