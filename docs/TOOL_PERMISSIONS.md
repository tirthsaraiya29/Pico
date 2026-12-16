# Tool Permission Model

- **Independent Authorization:** Model confidence never grants authorization. `VerifiedToolExecutor` evaluates `PermissionGrant::permits(&desc.permission)` and `SecurityPolicy::verify_permission` independently of model output.
- **Permission Tiers (`PermissionTier`):** `ReadOnly`, `LowRisk`, `ConfirmationRequired`, `Restricted`.
- **Per-Tool Policies (`pico-settings`):** Users configure `Allow`, `Ask`, or `Deny` defaults and per-tool overrides, plus destructive-action confirmation (`confirm_destructive_actions`, e.g., `close this window`).
- **Privacy Mute Gate:** Tools with `allowed_during_privacy_mute: false` are blocked whenever privacy mute is active.
- **Execution Receipts:** Every execution records a privacy-redacted `ExecutionReceipt` without leaking sensitive arguments.
