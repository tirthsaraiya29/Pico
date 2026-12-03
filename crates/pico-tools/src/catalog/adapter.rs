//! Execution engine & platform adapter for OS catalog tools.
//! Passes parameters via environment variables on Windows (zero PowerShell syntax interpolation),
//! validates dynamic `/proc`/`/sys` paths strictly on Linux, rejects cross-OS mismatch cleanly,
//! enforces PathSandbox on path parameters, and caps output sizes cleanly.

use crate::catalog::types::{LatencyClass, TargetOs, ToolMetadata};
#[cfg(target_os = "linux")]
use crate::process_output::read_bounded;
use crate::process_output::{wait_with_bounded_output, CapturedOutput};
use pico_core::error::{PicoError, Result};
use pico_security::PathSandbox;
use std::time::Duration;

const MAX_OUTPUT_BYTES: usize = 512 * 1024;

pub async fn execute_tool_adapter(
    meta: &ToolMetadata,
    arguments: serde_json::Value,
    sandbox: Option<&PathSandbox>,
) -> Result<serde_json::Value> {
    // 1. Validate required parameters
    if let Some(req_array) = meta
        .parameters_schema
        .get("required")
        .and_then(|r| r.as_array())
    {
        for req in req_array {
            if let Some(key) = req.as_str() {
                if !arguments.is_object() || arguments.get(key).is_none() {
                    return Err(PicoError::ToolExecution {
                        tool: meta.canonical_id.clone(),
                        message: format!("Missing required parameter '{}'", key),
                    });
                }
            }
        }
    }

    // 2. Enforce PathSandbox validation on all path parameters and sanitize non-path strings
    let default_root = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let default_sandbox = PathSandbox::new(vec![default_root], vec![]);
    let effective_sandbox = sandbox.unwrap_or(&default_sandbox);

    let mut validated_arguments = arguments.clone();
    if let Some(obj) = validated_arguments.as_object_mut() {
        for (k, v) in obj.iter_mut() {
            let k_lower = k.to_ascii_lowercase();
            let is_path_param = k_lower.contains("path")
                || k_lower.contains("file")
                || k_lower.contains("dir")
                || k_lower == "source"
                || k_lower == "destination"
                || k_lower == "target";

            if is_path_param {
                if let Some(s) = v.as_str() {
                    let safe_path = effective_sandbox.validate_path(s).map_err(|e| {
                        PicoError::Security(format!(
                            "Sandbox violation in parameter '{}' for tool {}: {}",
                            k, meta.canonical_id, e
                        ))
                    })?;
                    *v = serde_json::Value::String(safe_path.to_string_lossy().to_string());
                }
            } else if let Some(s) = v.as_str() {
                if !pico_security::InputSanitizer::is_safe_shell_arg(s) {
                    return Err(PicoError::Security(format!(
                        "Prohibited shell metacharacters detected in argument '{}': {}",
                        k, s
                    )));
                }
            }
        }
    }

    let timeout = match meta.latency_class {
        // Subprocess launch (e.g. cold PowerShell CLR startup on Windows CI) needs headroom beyond raw 2s.
        LatencyClass::SubMillisecond => Duration::from_millis(10000),
        LatencyClass::FastSync => Duration::from_millis(15000),
        LatencyClass::AsyncLongRunning => Duration::from_millis(30000),
    };

    let current_os = std::env::consts::OS;

    match meta.target_os {
        TargetOs::Windows => {
            #[cfg(target_os = "windows")]
            {
                execute_windows_command(meta, &validated_arguments, timeout).await
            }
            #[cfg(not(target_os = "windows"))]
            {
                Err(PicoError::Platform(format!(
                    "Tool '{}' is a Windows-specific tool and cannot run on {}",
                    meta.canonical_id, current_os
                )))
            }
        }
        TargetOs::Linux => {
            #[cfg(target_os = "linux")]
            {
                execute_linux_command(meta, &validated_arguments, timeout).await
            }
            #[cfg(not(target_os = "linux"))]
            {
                Err(PicoError::Platform(format!(
                    "Tool '{}' is a Linux-specific tool and cannot run on {}",
                    meta.canonical_id, current_os
                )))
            }
        }
        TargetOs::Universal => Err(PicoError::Platform(format!(
            "Tool '{}' declares a universal adapter, but no universal executor is implemented",
            meta.canonical_id
        ))),
    }
}

fn render_bounded_output(output: &CapturedOutput) -> String {
    let mut text = String::from_utf8_lossy(&output.bytes).trim().to_string();
    if output.truncated {
        text.push_str("\n...[output truncated]");
    }
    text
}

#[cfg(target_os = "windows")]
async fn execute_windows_command(
    meta: &ToolMetadata,
    arguments: &serde_json::Value,
    timeout: Duration,
) -> Result<serde_json::Value> {
    let mut env_pairs: Vec<(String, String)> = Vec::new();
    let mut resolved_args = meta.adapter_args.clone();

    if let Some(obj) = arguments.as_object() {
        for (k, v) in obj {
            let val_str = match v {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Number(n) => n.to_string(),
                serde_json::Value::Bool(b) => b.to_string(),
                other => other.to_string(),
            };
            let env_key = format!("PICO_ARG_{}", k.to_ascii_uppercase());
            env_pairs.push((env_key.clone(), val_str));
            resolved_args = resolved_args
                .replace(&format!("${{{}}}", k), &format!("$env:{}", env_key))
                .replace(&format!("${}", k), &format!("$env:{}", env_key));
        }
    }

    let mut cmd = if meta.adapter_cmd.ends_with(".exe") && !resolved_args.contains("$env:") {
        let mut c = tokio::process::Command::new(&meta.adapter_cmd);
        c.args(resolved_args.split_whitespace());
        c
    } else {
        let script = if meta.adapter_cmd.ends_with(".exe") {
            let mut argv: Vec<String> =
                resolved_args.split_whitespace().map(String::from).collect();
            for part in &mut argv {
                if let Some(env_name) = part.strip_prefix("$env:") {
                    if let Some((_, val)) = env_pairs.iter().find(|(ek, _)| ek == env_name) {
                        *part = val.clone();
                    }
                }
            }
            let mut c = tokio::process::Command::new(&meta.adapter_cmd);
            c.args(&argv);
            c
        } else {
            let ps_script = format!(
                "& {{ {} {} }} | ConvertTo-Json -Compress -Depth 3",
                meta.adapter_cmd, resolved_args
            );
            let mut c = tokio::process::Command::new("powershell.exe");
            c.args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &ps_script,
            ]);
            c
        };
        script
    };

    cmd.kill_on_drop(true);
    for (ek, ev) in &env_pairs {
        cmd.env(ek, ev);
    }

    let mut child = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| PicoError::ToolExecution {
            tool: meta.canonical_id.clone(),
            message: format!("Failed to spawn process: {}", e),
        })?;

    let output = wait_with_bounded_output(&mut child, timeout, MAX_OUTPUT_BYTES)
        .await
        .map_err(|e| PicoError::ToolExecution {
            tool: meta.canonical_id.clone(),
            message: format!("Failed to collect process output: {}", e),
        })?
        .ok_or_else(|| PicoError::ToolExecution {
            tool: meta.canonical_id.clone(),
            message: format!("Execution timed out after {:?}", timeout),
        })?;

    let stdout = render_bounded_output(&output.stdout);
    let stderr = render_bounded_output(&output.stderr);

    let exit_code = output.status.code().unwrap_or(-1);
    if !output.status.success() {
        return Err(PicoError::ToolExecution {
            tool: meta.canonical_id.clone(),
            message: format!(
                "Command exited with non-zero exit code {}: {}",
                exit_code,
                if !stderr.is_empty() { &stderr } else { &stdout }
            ),
        });
    }

    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&stdout) {
        Ok(parsed)
    } else {
        Ok(serde_json::json!({
            "status": "success",
            "output": stdout,
            "stderr": stderr
        }))
    }
}

#[cfg(target_os = "linux")]
fn validate_proc_or_sys_token(key: &str, value: &str) -> Result<()> {
    if value.is_empty()
        || value == "."
        || value.contains('/')
        || value.contains('\\')
        || value.contains("..")
    {
        return Err(PicoError::Security(format!(
            "Unsafe path token '{}' in parameter '{}'",
            value, key
        )));
    }
    if key.to_ascii_lowercase().contains("pid") {
        if value.parse::<u32>().ok().filter(|pid| *pid > 0).is_none() {
            return Err(PicoError::Security(format!(
                "PID parameter '{}' must be a positive 32-bit process ID",
                key
            )));
        }
    } else if !value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err(PicoError::Security(format!(
            "Parameter '{}' contains prohibited sysfs/procfs characters",
            key
        )));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn proc_sys_argument_token(key: &str, value: &serde_json::Value) -> Result<String> {
    let token = match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(number) if number.as_u64().is_some() => number.to_string(),
        _ => {
            return Err(PicoError::Security(format!(
                "Parameter '{}' must be a string or a non-negative integer",
                key
            )));
        }
    };
    validate_proc_or_sys_token(key, &token)?;
    Ok(token)
}

#[cfg(target_os = "linux")]
async fn execute_linux_command(
    meta: &ToolMetadata,
    arguments: &serde_json::Value,
    timeout: Duration,
) -> Result<serde_json::Value> {
    if meta.adapter_cmd.starts_with("/proc") || meta.adapter_cmd.starts_with("/sys") {
        let mut path = meta.adapter_cmd.clone();
        if let Some(obj) = arguments.as_object() {
            for (k, v) in obj {
                let val_str = proc_sys_argument_token(k, v)?;
                path = path
                    .replace(&format!("${{{}}}", k), &val_str)
                    .replace(&format!("${}", k), &val_str);
            }
        }
        let canonical =
            tokio::fs::canonicalize(&path)
                .await
                .map_err(|e| PicoError::ToolExecution {
                    tool: meta.canonical_id.clone(),
                    message: format!("Cannot resolve {}: {}", path, e),
                })?;
        let canonical_str = canonical.to_string_lossy();
        if !canonical_str.starts_with("/proc/") && !canonical_str.starts_with("/sys/") {
            return Err(PicoError::Security(format!(
                "Canonical path '{}' escaped /proc or /sys containment",
                canonical_str
            )));
        }
        let file =
            tokio::fs::File::open(&canonical)
                .await
                .map_err(|e| PicoError::ToolExecution {
                    tool: meta.canonical_id.clone(),
                    message: format!("Failed to open {}: {}", canonical.display(), e),
                })?;
        let content =
            read_bounded(file, MAX_OUTPUT_BYTES)
                .await
                .map_err(|e| PicoError::ToolExecution {
                    tool: meta.canonical_id.clone(),
                    message: format!("Failed to read {}: {}", canonical.display(), e),
                })?;
        return Ok(serde_json::json!({
            "status": "success",
            "path": canonical.display().to_string(),
            "content": render_bounded_output(&content)
        }));
    }

    let (binary, extra_cmd_args) = if let Some((cmd, rest)) = meta.adapter_cmd.split_once(' ') {
        (
            cmd,
            rest.split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>(),
        )
    } else {
        (meta.adapter_cmd.as_str(), Vec::new())
    };

    let mut cmd = tokio::process::Command::new(binary);
    cmd.kill_on_drop(true);
    let mut args: Vec<String> = extra_cmd_args;
    args.extend(meta.adapter_args.split_whitespace().map(|s| s.to_string()));

    if let Some(obj) = arguments.as_object() {
        for arg in &mut args {
            for (k, v) in obj {
                let val_str = match v {
                    serde_json::Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                *arg = arg
                    .replace(&format!("${{{}}}", k), &val_str)
                    .replace(&format!("${}", k), &val_str);
            }
        }
    }

    args.retain(|arg| !arg.contains('$'));
    cmd.args(&args);

    let mut child = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                PicoError::ToolExecution {
                    tool: meta.canonical_id.clone(),
                    message: format!(
                        "Tool dependency '{}' is not installed or not in PATH on this system",
                        binary
                    ),
                }
            } else {
                PicoError::ToolExecution {
                    tool: meta.canonical_id.clone(),
                    message: format!("Failed to spawn process '{}': {}", binary, e),
                }
            }
        })?;

    let output = wait_with_bounded_output(&mut child, timeout, MAX_OUTPUT_BYTES)
        .await
        .map_err(|e| PicoError::ToolExecution {
            tool: meta.canonical_id.clone(),
            message: format!("Failed to collect process output '{}': {}", binary, e),
        })?
        .ok_or_else(|| PicoError::ToolExecution {
            tool: meta.canonical_id.clone(),
            message: format!("Execution timed out after {:?}", timeout),
        })?;

    let stdout = render_bounded_output(&output.stdout);
    let stderr = render_bounded_output(&output.stderr);

    let exit_code = output.status.code().unwrap_or(-1);
    if !output.status.success() {
        return Err(PicoError::ToolExecution {
            tool: meta.canonical_id.clone(),
            message: format!(
                "Command '{}' exited with non-zero exit code {}: {}",
                binary,
                exit_code,
                if !stderr.is_empty() { &stderr } else { &stdout }
            ),
        });
    }

    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&stdout) {
        Ok(parsed)
    } else {
        Ok(serde_json::json!({
            "status": "success",
            "output": stdout,
            "stderr": stderr
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::types::{LatencyClass, Reversibility, TargetOs, ToolMetadata};
    use pico_core::traits::PermissionTier;
    #[cfg(target_os = "linux")]
    #[test]
    fn proc_sys_pid_tokens_accept_integer_schema_values_and_reject_invalid_values() {
        assert_eq!(
            proc_sys_argument_token("pid", &serde_json::json!(1234)).unwrap(),
            "1234"
        );
        assert!(proc_sys_argument_token("pid", &serde_json::json!(0)).is_err());
        assert!(proc_sys_argument_token("pid", &serde_json::json!(-1)).is_err());
        assert!(proc_sys_argument_token("pid", &serde_json::json!(1.5)).is_err());
        assert!(proc_sys_argument_token("pid", &serde_json::json!("12/../../etc")).is_err());
    }


    #[tokio::test]
    async fn universal_adapter_never_reports_fake_success() {
        let metadata = ToolMetadata {
            canonical_id: "test.universal".into(),
            domain_category: "test".into(),
            target_os: TargetOs::Universal,
            description: "test universal tool".into(),
            parameters_schema: serde_json::json!({
                "type": "object",
                "properties": {},
                "required": []
            }),
            permission_tier: PermissionTier::ReadOnly,
            latency_class: LatencyClass::FastSync,
            reversibility: Reversibility::Idempotent,
            adapter_cmd: "not-executed".into(),
            adapter_args: String::new(),
        };

        let result = execute_tool_adapter(&metadata, serde_json::json!({}), None).await;
        assert!(matches!(result, Err(PicoError::Platform(_))));
    }
}
