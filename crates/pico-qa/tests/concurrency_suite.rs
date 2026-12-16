use pico_audio::HotplugRecoveryTracker;
use pico_core::ipc::{IpcEnvelope, IpcReplayGuard, IpcRequest};
use pico_core::privacy::PrivacyState;
use pico_core::routing::{CancellationHandle, ModelLocality};
use pico_core::tool_lifecycle::{
    ExecutionContext, IdempotencyKey, PermissionGrant, PermissionRequirement, PostconditionResult,
    PreconditionResult, RetryPolicy, ToolDescriptor, ToolErrorCode, ToolId, ToolVersion,
    VerifiedTool,
};
use pico_core::traits::PermissionTier;
use pico_decision::{ModelEndpointConfig, OpenAiCompatibleProvider};
use pico_privacy::PrivacySupervisor;
use pico_security::SecurityPolicy;
use pico_tools::VerifiedToolExecutor;
use pico_tts::{BargeInController, BargeInTrigger};
use pico_wake::FalseActivationGuard;
use std::collections::HashSet;
use std::sync::{Arc, Barrier};
use std::time::Duration;

#[test]
fn concurrency_simultaneous_wake_bursts_and_emergency_mute_mid_capture() {
    let sup = Arc::new(PrivacySupervisor::new(PrivacyState::MicOff, true));
    sup.arm_software_wake().unwrap();
    let lease = sup.acquire_capture_lease().unwrap();
    assert!(lease.is_still_valid());

    let barrier = Arc::new(Barrier::new(5));
    let mut handles = Vec::new();
    for i in 0..4 {
        let s = sup.clone();
        let b = barrier.clone();
        handles.push(std::thread::spawn(move || {
            b.wait();
            if i == 0 {
                s.emergency_mute("concurrent mute");
            } else {
                let _ = s.on_wake_detected();
            }
        }));
    }
    barrier.wait();
    for h in handles {
        h.join().unwrap();
    }

    assert_eq!(sup.current_state(), PrivacyState::EmergencyMuted);
    assert!(!lease.is_still_valid());

    // Rapid wake guard bursts allow only 1 trigger inside refractory window
    let mut guard = FalseActivationGuard::new(800, 1.5);
    let allowed: usize = (0..10)
        .filter(|i| guard.allow_trigger(1000 + (*i as u64) * 50, 0.3, 0.01))
        .count();
    assert_eq!(allowed, 1);
}

#[test]
fn concurrency_hotplug_recovery_and_barge_in_during_playback() {
    let barge = Arc::new(BargeInController::new());
    let epoch = barge.begin_utterance();
    assert!(barge.is_utterance_active(epoch));

    let b2 = barge.clone();
    let t = std::thread::spawn(move || {
        b2.interrupt(BargeInTrigger::VoiceActivity);
    });
    t.join().unwrap();
    assert!(!barge.is_utterance_active(epoch));
    assert!(!barge.is_speaking());

    let mut hp = HotplugRecoveryTracker::new(3, 10);
    assert_eq!(hp.next_backoff_ms(), Some(10));
    hp.mark_recovered();
    assert_eq!(hp.next_backoff_ms(), Some(10));
}

#[test]
fn concurrency_model_unload_racing_with_warmup_is_race_free() {
    let provider = Arc::new(OpenAiCompatibleProvider::new(ModelEndpointConfig {
        provider_id: "local".into(),
        model_id: "qwen".into(),
        base_url: "http://127.0.0.1:8080".into(),
        locality: ModelLocality::Local,
        max_context_tokens: 4096,
        api_key_env: None,
    }));

    let barrier = Arc::new(Barrier::new(5));
    let mut threads = Vec::new();
    for i in 0..4 {
        let p = provider.clone();
        let b = barrier.clone();
        threads.push(std::thread::spawn(move || {
            b.wait();
            for step in 0..25 {
                if (i + step) % 2 == 0 {
                    let _ = p.warm_up();
                } else {
                    let _ = p.unload_if_idle(u64::MAX, 1);
                }
            }
        }));
    }
    barrier.wait();
    for th in threads {
        th.join().unwrap();
    }
}

struct SlowCancellableTool(ToolDescriptor);
#[async_trait::async_trait]
impl VerifiedTool for SlowCancellableTool {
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
        ctx: &ExecutionContext,
    ) -> pico_core::error::Result<serde_json::Value> {
        for _ in 0..10 {
            if ctx.cancel.is_cancelled() {
                return Err(pico_core::error::PicoError::Cancelled(
                    "cooperative cancel".into(),
                ));
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok(serde_json::json!({ "done": true }))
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
async fn concurrency_tool_cancellation_and_duplicate_ipc_delivery() {
    let desc = ToolDescriptor {
        id: ToolId::new("test.cancellable").unwrap(),
        version: ToolVersion::new(1, 0, 0),
        description: "Cancellable tool".into(),
        input_schema: serde_json::json!({ "type": "object" }),
        output_schema: serde_json::json!({ "type": "object" }),
        permission: PermissionRequirement::default(),
        retry_policy: RetryPolicy::default(),
        timeout_ms: 2000,
        supports_rollback: false,
    };
    let mut exec = VerifiedToolExecutor::new(SecurityPolicy::new(false, false), None);
    exec.register(Arc::new(SlowCancellableTool(desc.clone())))
        .unwrap();

    let cancel = CancellationHandle::new();
    let cancel_bg = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(12)).await;
        cancel_bg.cancel();
    });

    let ctx = ExecutionContext {
        idempotency_key: IdempotencyKey::generate(),
        timeout_ms: 2000,
        cancel,
        grant: PermissionGrant {
            max_tier: PermissionTier::LowRisk,
            granted_capabilities: HashSet::new(),
            user_confirmed: false,
            privacy_muted: false,
        },
    };
    let err = exec
        .execute_step(&desc.id, serde_json::json!({}), &ctx)
        .await
        .unwrap_err();
    assert_eq!(err.code, ToolErrorCode::Cancelled);

    // Concurrent duplicate IPC delivery: exactly 1 succeeds, 1 is rejected as replay.
    let guard = Arc::new(IpcReplayGuard::default());
    let env = IpcEnvelope::new_authenticated(Some("secret".into()), IpcRequest::Ping);
    let g1 = guard.clone();
    let g2 = guard.clone();
    let e1 = env.clone();
    let e2 = env.clone();
    let (r1, r2) = tokio::join!(
        tokio::task::spawn_blocking(move || g1.verify(&e1, "secret")),
        tokio::task::spawn_blocking(move || g2.verify(&e2, "secret")),
    );
    let ok_count = [r1.unwrap().is_ok(), r2.unwrap().is_ok()]
        .into_iter()
        .filter(|&x| x)
        .count();
    assert_eq!(ok_count, 1);
}
