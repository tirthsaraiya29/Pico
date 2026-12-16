use crate::error::{PicoError, Result};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

/// Current wire protocol version for Pico local IPC daemon communications.
pub const IPC_PROTOCOL_VERSION: u32 = 2;

/// Maximum bounded JSON line size accepted over local IPC (64 KB).
pub const MAX_IPC_FRAME_BYTES: usize = 65_536;

/// Live assistant status snapshot exposed to desktop companions & CLI clients.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DaemonSnapshot {
    pub protocol: u32,
    pub pid: u32,
    pub status: String,
    pub voice_paused: bool,
    pub is_playing_speech: bool,
    pub stt_engine: String,
    pub tts_engine: String,
    pub registered_tools: usize,
    pub active_session_id: String,
    pub pending_confirmation: Option<PendingConfirmationView>,
    pub pending_clarification: Option<ClarificationView>,
    pub last_reply: Option<String>,
    #[serde(default)]
    pub wake_word_enabled: bool,
    #[serde(default)]
    pub wake_word_ready: bool,
    #[serde(default)]
    pub wake_word_phrase: String,
    #[serde(default)]
    pub wake_word_event_sequence: u64,
    #[serde(default)]
    pub wake_word_active_until_ms: u64,
    #[serde(default)]
    pub wake_word_last_score: f32,
    #[serde(default)]
    pub wake_word_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingConfirmationView {
    pub request_id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    pub tool_name: String,
    pub arguments_preview: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClarificationView {
    pub question: String,
    pub candidates: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "payload")]
pub enum IpcRequest {
    Ping,
    GetSnapshot,
    SubmitPrompt {
        session_id: Option<String>,
        text: String,
        speak_response: bool,
    },
    RespondConfirmation {
        request_id: String,
        session_id: String,
        approved: bool,
    },
    SetVoicePaused {
        paused: bool,
    },
    InterruptSpeech {
        session_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IpcEnvelope {
    pub protocol: u32,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nonce: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp_ms: Option<i64>,
    pub request: IpcRequest,
}

impl IpcEnvelope {
    /// Creates a versioned IPC envelope with a fresh cryptographic-grade UUIDv4 nonce and timestamp.
    pub fn new_authenticated(token: Option<String>, request: IpcRequest) -> Self {
        Self {
            protocol: IPC_PROTOCOL_VERSION,
            token,
            nonce: Some(uuid::Uuid::new_v4().to_string()),
            timestamp_ms: Some(chrono::Utc::now().timestamp_millis()),
            request,
        }
    }
}

/// Bounded replay-protection and authentication verifier for local IPC envelopes.
#[derive(Debug)]
pub struct IpcReplayGuard {
    max_skew_ms: i64,
    max_nonces: usize,
    seen: std::sync::Mutex<(
        std::collections::VecDeque<String>,
        std::collections::HashSet<String>,
    )>,
}

impl Default for IpcReplayGuard {
    fn default() -> Self {
        Self::new(30_000, 4096)
    }
}

impl IpcReplayGuard {
    pub fn new(max_skew_ms: i64, max_nonces: usize) -> Self {
        Self {
            max_skew_ms: max_skew_ms.max(1000),
            max_nonces: max_nonces.max(16),
            seen: std::sync::Mutex::new((
                std::collections::VecDeque::new(),
                std::collections::HashSet::new(),
            )),
        }
    }

    /// Verifies protocol version, constant-time bearer token, timestamp freshness, and nonce uniqueness.
    pub fn verify(&self, env: &IpcEnvelope, expected_token: &str) -> Result<()> {
        if env.protocol != IPC_PROTOCOL_VERSION {
            return Err(PicoError::Serialization(format!(
                "Unsupported IPC protocol version {} (expected {})",
                env.protocol, IPC_PROTOCOL_VERSION
            )));
        }

        let supplied = env.token.as_deref().unwrap_or("");
        if !constant_time_eq(supplied.as_bytes(), expected_token.as_bytes()) {
            return Err(PicoError::Security(
                "Invalid IPC authentication token".into(),
            ));
        }

        let nonce = env
            .nonce
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| PicoError::Security("Missing IPC replay-protection nonce".into()))?;

        let ts = env
            .timestamp_ms
            .ok_or_else(|| PicoError::Security("Missing IPC timestamp_ms".into()))?;
        let now = chrono::Utc::now().timestamp_millis();
        if (now - ts).abs() > self.max_skew_ms {
            return Err(PicoError::Security(format!(
                "IPC request timestamp outside allowed {}ms skew window",
                self.max_skew_ms
            )));
        }

        let mut guard = self.seen.lock().expect("ipc replay guard mutex poisoned");
        if guard.1.contains(nonce) {
            return Err(PicoError::Security(format!(
                "IPC replay detected for nonce '{}'",
                nonce
            )));
        }
        if guard.0.len() >= self.max_nonces {
            if let Some(evicted) = guard.0.pop_front() {
                guard.1.remove(&evicted);
            }
        }
        guard.0.push_back(nonce.to_string());
        guard.1.insert(nonce.to_string());
        Ok(())
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "payload")]
pub enum IpcResponse {
    Pong { protocol: u32, pid: u32 },
    Snapshot(Box<DaemonSnapshot>),
    TurnResult { session_id: String, reply: String },
    Ack { ok: bool },
    Error { code: String, message: String },
}

/// Computes the deterministic per-user OS local IPC endpoint path/name.
pub fn default_ipc_endpoint() -> String {
    #[cfg(target_os = "windows")]
    {
        let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
        let clean: String = user
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        format!(r"\\.\pipe\pico-assistant-v2-{}", clean)
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR") {
            let trimmed = xdg.trim();
            if !trimmed.is_empty() {
                return format!("{}/pico-assistant-v2.sock", trimmed.trim_end_matches('/'));
            }
        }
        let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
        let clean: String = user
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        format!("/tmp/pico-assistant-v2-{}.sock", clean)
    }
}

/// Returns the user-private path for the ephemeral per-daemon IPC shared secret token.
pub fn default_ipc_token_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local_app_data)
                .join("Pico")
                .join("pico-assistant-v2.token");
        }
        PathBuf::from("data/pico-assistant-v2.token")
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR") {
            let trimmed = xdg.trim();
            if !trimmed.is_empty() {
                return Path::new(trimmed).join("pico-assistant-v2.token");
            }
        }
        PathBuf::from("data/pico-assistant-v2.token")
    }
}

/// Reads the IPC secret token from disk if present.
pub fn read_ipc_token(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Serializes any IPC frame as newline-delimited JSON and enforces the 64 KB frame cap.
pub fn encode_ipc_line<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec(value)
        .map_err(|e| PicoError::Serialization(format!("IPC serialize failed: {}", e)))?;
    bytes.push(b'\n');
    if bytes.len() > MAX_IPC_FRAME_BYTES {
        return Err(PicoError::Security(format!(
            "IPC frame exceeds max size ({} > {} bytes)",
            bytes.len(),
            MAX_IPC_FRAME_BYTES
        )));
    }
    Ok(bytes)
}

/// Parses and validates an incoming IPC request line (protocol version & frame limit).
pub fn decode_ipc_envelope(line: &str) -> Result<IpcEnvelope> {
    if line.len() > MAX_IPC_FRAME_BYTES {
        return Err(PicoError::Security(format!(
            "Incoming IPC frame exceeded max size ({} bytes)",
            line.len()
        )));
    }
    let env: IpcEnvelope = serde_json::from_str(line.trim())
        .map_err(|e| PicoError::Serialization(format!("Malformed IPC envelope: {}", e)))?;
    if env.protocol != IPC_PROTOCOL_VERSION {
        return Err(PicoError::Serialization(format!(
            "Unsupported IPC protocol version {} (expected {})",
            env.protocol, IPC_PROTOCOL_VERSION
        )));
    }
    Ok(env)
}

fn read_bounded_ipc_line<R: BufRead>(reader: &mut R) -> Result<String> {
    let mut bytes = Vec::with_capacity(1024);
    loop {
        let available = reader
            .fill_buf()
            .map_err(|error| PicoError::Platform(format!("IPC response read failed: {}", error)))?;
        if available.is_empty() {
            return Err(PicoError::Serialization(
                "Truncated IPC response: newline terminator is missing".into(),
            ));
        }

        let count = available
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(available.len(), |position| position + 1);
        if bytes.len().saturating_add(count) > MAX_IPC_FRAME_BYTES {
            return Err(PicoError::Security(format!(
                "IPC response exceeds the {} byte frame limit",
                MAX_IPC_FRAME_BYTES
            )));
        }
        let complete = available[count - 1] == b'\n';
        bytes.extend_from_slice(&available[..count]);
        reader.consume(count);
        if complete {
            break;
        }
    }

    String::from_utf8(bytes)
        .map_err(|error| PicoError::Serialization(format!("IPC response is not UTF-8: {}", error)))
}

/// Lightweight blocking client helper for thin desktop UI processes without a heavy async runtime.
pub fn send_ipc_request_sync(
    endpoint: &str,
    token: Option<&str>,
    request: IpcRequest,
) -> Result<IpcResponse> {
    let env = IpcEnvelope::new_authenticated(token.map(|t| t.to_string()), request);
    let payload = encode_ipc_line(&env)?;

    #[cfg(target_os = "windows")]
    {
        use std::fs::OpenOptions;
        let mut last_err = None;
        for _ in 0..4 {
            match OpenOptions::new().read(true).write(true).open(endpoint) {
                Ok(mut pipe) => {
                    pipe.write_all(&payload).map_err(|e| {
                        PicoError::Platform(format!("Named pipe write failed: {}", e))
                    })?;
                    pipe.flush().map_err(|error| {
                        PicoError::Platform(format!("Named pipe flush failed: {}", error))
                    })?;

                    let mut reader = BufReader::new(pipe);
                    let line = read_bounded_ipc_line(&mut reader)?;
                    return serde_json::from_str::<IpcResponse>(line.trim()).map_err(|error| {
                        PicoError::Serialization(format!(
                            "Malformed daemon IPC response: {}",
                            error
                        ))
                    });
                }
                Err(e) => {
                    last_err = Some(e);
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
        }
        Err(PicoError::NotFound(format!(
            "Assistant daemon offline at '{}': {}",
            endpoint,
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "unavailable".into())
        )))
    }

    #[cfg(unix)]
    {
        use std::os::unix::net::UnixStream;
        let mut stream = UnixStream::connect(endpoint).map_err(|e| {
            PicoError::NotFound(format!("Assistant daemon offline at '{}': {}", endpoint, e))
        })?;
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(15)));
        let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(5)));
        stream.write_all(&payload)?;
        stream
            .flush()
            .map_err(|error| PicoError::Platform(format!("Unix socket flush failed: {}", error)))?;

        let mut reader = BufReader::new(stream);
        let line = read_bounded_ipc_line(&mut reader)?;
        serde_json::from_str::<IpcResponse>(line.trim()).map_err(|error| {
            PicoError::Serialization(format!("Malformed daemon IPC response: {}", error))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_ipc_reader_accepts_complete_line_and_rejects_unterminated_or_oversized_frames() {
        let mut valid = std::io::Cursor::new(b"{\"ok\":true}\n".to_vec());
        assert_eq!(
            read_bounded_ipc_line(&mut valid).unwrap(),
            "{\"ok\":true}\n"
        );

        let mut unterminated = std::io::Cursor::new(b"{\"ok\":true}".to_vec());
        assert!(read_bounded_ipc_line(&mut unterminated).is_err());

        let mut oversized = std::io::Cursor::new(vec![b'x'; MAX_IPC_FRAME_BYTES + 1]);
        assert!(read_bounded_ipc_line(&mut oversized).is_err());
    }

    #[test]
    fn test_ipc_envelope_validation_and_bounds() {
        let env = IpcEnvelope::new_authenticated(Some("abc".into()), IpcRequest::Ping);
        let encoded = encode_ipc_line(&env).unwrap();
        let line = String::from_utf8(encoded).unwrap();
        let decoded = decode_ipc_envelope(&line).unwrap();
        assert_eq!(decoded.protocol, IPC_PROTOCOL_VERSION);
        assert!(decoded.nonce.is_some());
        assert!(decoded.timestamp_ms.is_some());

        let bad_ver = r#"{"protocol":99,"request":{"kind":"Ping"}}"#;
        assert!(decode_ipc_envelope(bad_ver).is_err());

        let oversized = "x".repeat(MAX_IPC_FRAME_BYTES + 16);
        assert!(decode_ipc_envelope(&oversized).is_err());
    }

    #[test]
    fn test_ipc_replay_guard_enforces_token_nonce_and_freshness() {
        let guard = IpcReplayGuard::new(5_000, 32);
        let env = IpcEnvelope::new_authenticated(Some("secret-token".into()), IpcRequest::Ping);

        // First verification succeeds
        assert!(guard.verify(&env, "secret-token").is_ok());
        // Replay with same nonce is rejected
        assert!(guard.verify(&env, "secret-token").is_err());

        // Wrong token is rejected
        let bad_tok = IpcEnvelope::new_authenticated(Some("wrong".into()), IpcRequest::Ping);
        assert!(guard.verify(&bad_tok, "secret-token").is_err());

        // Missing nonce is rejected
        let mut no_nonce =
            IpcEnvelope::new_authenticated(Some("secret-token".into()), IpcRequest::Ping);
        no_nonce.nonce = None;
        assert!(guard.verify(&no_nonce, "secret-token").is_err());

        // Stale timestamp is rejected
        let mut stale =
            IpcEnvelope::new_authenticated(Some("secret-token".into()), IpcRequest::Ping);
        stale.timestamp_ms = Some(chrono::Utc::now().timestamp_millis() - 60_000);
        assert!(guard.verify(&stale, "secret-token").is_err());
    }
}
