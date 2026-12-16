use pico_core::ipc::{
    decode_ipc_envelope, IpcEnvelope, IpcReplayGuard, IpcRequest, MAX_IPC_FRAME_BYTES,
};
use pico_core::routing::{CancellationHandle, DecisionModelOutput, RoutingContext};
use pico_core::tool_lifecycle::{
    ExecutionContext, IdempotencyKey, PermissionGrant, PermissionRequirement, PostconditionResult,
    PreconditionResult, RetryPolicy, ToolDescriptor, ToolErrorCode, ToolId, ToolVersion,
    VerifiedTool,
};
use pico_core::traits::PermissionTier;
use pico_decision::validate_output_against_tools;
use pico_router::PicoDeterministicRouter;
use pico_security::{InputSanitizer, PathSandbox, SecurityPolicy};
use pico_tools::VerifiedToolExecutor;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

struct ProtectedTool(ToolDescriptor);
#[async_trait::async_trait]
impl VerifiedTool for ProtectedTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.0
    }
    async fn check_preconditions(
        &self,
        _: &serde_json::Value,
        _: &ExecutionContext,
    ) -> pico_core::error::Result<PreconditionResult> {
        Ok(PreconditionResult::ok())
    }
    async fn execute(
        &self,
        _: serde_json::Value,
        _: &ExecutionContext,
    ) -> pico_core::error::Result<serde_json::Value> {
        Ok(serde_json::json!({ "ok": true }))
    }
    async fn verify_postconditions(
        &self,
        _: &serde_json::Value,
        _: &serde_json::Value,
        _: &ExecutionContext,
    ) -> pico_core::error::Result<PostconditionResult> {
        Ok(PostconditionResult::verified("ok"))
    }
}

#[tokio::test]
async fn security_blocks_unauthorized_high_confidence_model_and_confirmation_bypass() {
    let desc = ToolDescriptor {
        id: ToolId::new("system.shutdown").unwrap(),
        version: ToolVersion::new(1, 0, 0),
        description: "Shutdown".into(),
        input_schema: serde_json::json!({ "type": "object" }),
        output_schema: serde_json::json!({ "type": "object" }),
        permission: PermissionRequirement {
            tier: PermissionTier::Restricted,
            capabilities: vec!["sys.power".into()],
            requires_confirmation: true,
            allowed_during_privacy_mute: false,
        },
        retry_policy: RetryPolicy::default(),
        timeout_ms: 1000,
        supports_rollback: false,
    };

    let mut tools_map = HashMap::new();
    tools_map.insert("system.shutdown".into(), desc.clone());

    // Even if model outputs 0.99 confidence, unknown tool or missing confirmation is blocked.
    let hallucinated = DecisionModelOutput {
        selected_tool_id: Some("shell.exec_raw".into()),
        arguments: serde_json::json!({}),
        confidence: 0.99,
        requires_clarification: false,
        clarification_question: None,
        escalate_to_reasoning: false,
        token_usage: Default::default(),
        latency_ms: 1,
    };
    assert!(validate_output_against_tools(&hallucinated, &tools_map, 0.5).is_err());

    let mut exec = VerifiedToolExecutor::new(SecurityPolicy::new(false, false), None);
    exec.register(Arc::new(ProtectedTool(desc.clone())))
        .unwrap();

    // Unconfirmed execution must be denied even with Restricted tier grant.
    let mut caps = HashSet::new();
    caps.insert("sys.power".into());
    let unconfirmed_ctx = ExecutionContext {
        idempotency_key: IdempotencyKey::generate(),
        timeout_ms: 1000,
        cancel: CancellationHandle::new(),
        grant: PermissionGrant {
            max_tier: PermissionTier::Restricted,
            granted_capabilities: caps,
            user_confirmed: false,
            privacy_muted: false,
        },
    };
    let err = exec
        .execute_step(&desc.id, serde_json::json!({}), &unconfirmed_ctx)
        .await
        .unwrap_err();
    assert_eq!(err.code, ToolErrorCode::PermissionDenied);

    // Deterministic close window must require confirmation.
    let router = PicoDeterministicRouter::default();
    let close = router
        .route_with_trace("close this window", &RoutingContext::default())
        .unwrap();
    assert!(close.matched.requires_confirmation);
}

#[test]
fn security_ipc_auth_replay_oversized_and_injection_guards() {
    let guard = IpcReplayGuard::new(5_000, 64);
    let env = IpcEnvelope::new_authenticated(Some("tok-123".into()), IpcRequest::Ping);
    assert!(guard.verify(&env, "tok-123").is_ok());
    assert!(guard.verify(&env, "tok-123").is_err()); // replay
    assert!(guard.verify(&env, "wrong").is_err()); // invalid token

    let oversized = format!(
        "{{\"protocol\":2,\"request\":{{\"kind\":\"Ping\",\"pad\":\"{}\"}}}}",
        "x".repeat(MAX_IPC_FRAME_BYTES)
    );
    assert!(decode_ipc_envelope(&oversized).is_err());

    // Path traversal & shell injection checks
    let dir = tempfile::tempdir().unwrap();
    let sandbox = PathSandbox::new(vec![dir.path().to_path_buf()], vec![]);
    assert!(sandbox
        .validate_path(Path::new("../../etc/passwd"))
        .is_err());
    assert!(!InputSanitizer::is_safe_shell_arg("firefox; rm -rf /"));
    assert!(!InputSanitizer::is_safe_shell_arg("$(whoami)"));
}

#[test]
fn security_decision_trace_redacts_secrets_and_repo_has_zero_nudge_or_legacy_names() {
    let router = PicoDeterministicRouter::default();
    let dec = router
        .route_with_trace("type MySuperSecretPassw0rd!", &RoutingContext::default())
        .unwrap();
    assert!(!dec.trace.redacted_summary.contains("MySuperSecretPassw0rd"));

    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let banned = ["nudge", "jarvis", "cortana", "alexa", "siri"];

    fn scan_dir(dir: &Path, banned: &[&str]) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                if p.file_name().is_some_and(|n| n == "target" || n == ".git") {
                    continue;
                }
                scan_dir(&p, banned);
            } else if matches!(
                p.extension().and_then(|e| e.to_str()),
                Some("rs" | "toml" | "html" | "js" | "css")
            ) {
                // Skip this security test file itself since it lists the banned words.
                if p.ends_with("security_suite.rs") {
                    continue;
                }
                let content = std::fs::read_to_string(&p)
                    .unwrap_or_default()
                    .to_lowercase();
                for word in banned {
                    assert!(
                        !content.contains(word),
                        "Prohibited legacy/nudge identifier '{}' found in {}",
                        word,
                        p.display()
                    );
                }
            }
        }
    }

    for sub in ["apps", "crates", "configs"] {
        scan_dir(&root.join(sub), &banned);
    }
}
