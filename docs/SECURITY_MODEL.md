# Security Model

- **IPC Authentication & Replay Protection:** `IpcEnvelope` carries `protocol`, bearer `token`, UUIDv4 `nonce`, and `timestamp_ms`. `IpcReplayGuard` enforces constant-time token comparison, bounded frame size (`65,536` bytes), timestamp skew window, and bounded nonce deduplication.
- **Path & Command Injection Defenses:** `PathSandbox` blocks `..` traversal and unauthorized directories; `InputSanitizer` rejects shell metacharacters. Decision models cannot execute raw shell commands.
- **Schema & Tool Allowlisting:** `validate_output_against_tools` rejects unregistered tool IDs and malformed arguments.
- **Secret Redaction:** `DecisionTrace`, `ExecutionReceipt`, and `AuditLogger` redact typed text, search queries, and sensitive fields.
- **Config Corruption Recovery:** `SettingsStore::load_or_recover` safely backs up corrupt/non-UTF-8 TOML files and restores validated defaults.
