use async_trait::async_trait;
use pico_audio::{plan_decoupled_audio_routing, AudioDeviceInfo, BluetoothProfilePolicy};
use pico_core::error::Result;
use pico_core::ipc::{
    decode_ipc_envelope, encode_ipc_line, IpcEnvelope, IpcReplayGuard, IpcRequest,
};
use pico_core::privacy::PrivacyState;
use pico_core::routing::{
    CancellationHandle, DecisionModelOutput, DecisionModelProvider, DecisionModelRequest,
    FallbackPolicy, InferenceBudget, ModelCapabilities, ModelLocality, RoutePriority,
    RoutingContext, RoutingOutcome,
};
use pico_core::tool_lifecycle::{
    ExecutionContext, IdempotencyKey, PermissionGrant, PermissionRequirement, PostconditionResult,
    PreconditionResult, RetryPolicy, ToolDescriptor, ToolId, ToolVersion, VerifiedTool,
};
use pico_core::traits::PermissionTier;
use pico_decision::{HybridDecisionOrchestrator, OrchestratorSummary};
use pico_privacy::PrivacySupervisor;
use pico_router::PicoDeterministicRouter;
use pico_security::SecurityPolicy;
use pico_settings::{PicoSettings, SettingsStore};
use pico_stt::{StreamingSttBackend, StreamingSttSession};
use pico_tools::VerifiedToolExecutor;
use pico_ui::HaloController;
use pico_wake::PicoWakeFrontend;
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[test]
fn integration_audio_privacy_and_bluetooth_a2dp_protection() {
    let sup = PrivacySupervisor::new(PrivacyState::MicOff, false);
    assert!(sup.acquire_capture_lease().is_err());

    sup.set_software_wake_opt_in(true);
    sup.arm_software_wake().unwrap();
    let lease = sup.acquire_capture_lease().unwrap();
    assert!(lease.is_still_valid());

    let outputs = vec![AudioDeviceInfo {
        name: "WH-1000XM5 (Bluetooth A2DP)".into(),
        is_input: false,
        is_default: true,
        default_sample_rate: 48_000,
        channels: 2,
        sample_format: "F32".into(),
    }];
    let inputs = vec![
        AudioDeviceInfo {
            name: "WH-1000XM5 Hands-Free (HFP)".into(),
            is_input: true,
            is_default: true,
            default_sample_rate: 16_000,
            channels: 1,
            sample_format: "F32".into(),
        },
        AudioDeviceInfo {
            name: "USB Studio Mic".into(),
            is_input: true,
            is_default: false,
            default_sample_rate: 48_000,
            channels: 1,
            sample_format: "F32".into(),
        },
    ];
    let plan = plan_decoupled_audio_routing(
        &inputs,
        &outputs,
        BluetoothProfilePolicy::PreserveA2dpStereo,
    )
    .unwrap();
    assert_eq!(plan.input_device.as_deref(), Some("USB Studio Mic"));
    assert!(plan.a2dp_preserved);

    sup.enforce_mic_off().unwrap();
    assert!(!lease.is_still_valid());
}

#[test]
fn integration_wake_frontend_and_privacy_supervisor_emergency_mute() {
    let sup = PrivacySupervisor::new(PrivacyState::MicOff, true);
    sup.arm_software_wake().unwrap();

    let mut wake = PicoWakeFrontend::default();
    let speech = vec![0.25f32; 256];
    let silence = vec![0.0f32; 256];
    let (evt, cmd) = wake
        .process_frame(&speech, &silence, "Pico mute microphone", 1_000)
        .unwrap()
        .expect("single-utterance wake must fire");
    assert!(evt.single_utterance);
    assert_eq!(cmd, "mute microphone");

    sup.on_wake_detected().unwrap();
    assert_eq!(sup.current_state(), PrivacyState::Listening);

    let router = PicoDeterministicRouter::default();
    let routed = router
        .route_with_trace(&cmd, &RoutingContext::default())
        .unwrap();
    assert_eq!(
        routed.matched.priority,
        RoutePriority::EmergencyPrivacyOverride
    );

    sup.emergency_mute("voice override");
    assert_eq!(sup.current_state(), PrivacyState::EmergencyMuted);
    assert!(sup.acquire_capture_lease().is_err());
}

struct MockStt(&'static str);
#[async_trait]
impl StreamingSttBackend for MockStt {
    fn backend_name(&self) -> &str {
        "mock"
    }
    fn supported_languages(&self) -> &[&str] {
        &["en"]
    }
    async fn transcribe_chunk(&self, _: &[f32], _: &str) -> Result<String> {
        Ok(self.0.to_string())
    }
}

struct CountingProvider(Arc<AtomicUsize>);
#[async_trait]
impl DecisionModelProvider for CountingProvider {
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities {
            provider_id: "counting".into(),
            model_id: "test".into(),
            locality: ModelLocality::Local,
            max_context_tokens: 2048,
            supports_structured_json: true,
            supports_cancellation: true,
        }
    }
    async fn infer(
        &self,
        _: DecisionModelRequest,
        _: CancellationHandle,
    ) -> Result<DecisionModelOutput> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(DecisionModelOutput {
            selected_tool_id: None,
            arguments: serde_json::json!({}),
            confidence: 0.9,
            requires_clarification: false,
            clarification_question: None,
            escalate_to_reasoning: false,
            token_usage: Default::default(),
            latency_ms: 1,
        })
    }
    async fn unload(&self) -> Result<()> {
        Ok(())
    }
    fn is_loaded(&self) -> bool {
        true
    }
    async fn health_check(&self) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn integration_stt_to_deterministic_router_bypasses_decision_model() {
    let mut stt = StreamingSttSession::new(MockStt("copy this"), "en", 10_000);
    let _ = stt.push_audio(&vec![0.1f32; 1600], 1000).await.unwrap();
    let fin = stt.finalize(1500).await.unwrap();

    let calls = Arc::new(AtomicUsize::new(0));
    let mut orch = HybridDecisionOrchestrator::new(
        PicoDeterministicRouter::default(),
        FallbackPolicy {
            primary_provider_id: "counting".into(),
            fallback_provider_ids: vec![],
            escalate_on_low_confidence: false,
        },
    );
    orch.register_provider(Arc::new(CountingProvider(calls.clone())));
    let _: OrchestratorSummary = orch.summary();

    let out = orch
        .route(
            &fin.text,
            RoutingContext::default(),
            InferenceBudget::default(),
            CancellationHandle::new(),
        )
        .await
        .unwrap();
    assert!(matches!(out, RoutingOutcome::Deterministic { .. }));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

struct FailingPostconditionTool(ToolDescriptor);
#[async_trait]
impl VerifiedTool for FailingPostconditionTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.0
    }
    async fn check_preconditions(
        &self,
        _: &serde_json::Value,
        _: &ExecutionContext,
    ) -> Result<PreconditionResult> {
        Ok(PreconditionResult::ok())
    }
    async fn execute(
        &self,
        _: serde_json::Value,
        _: &ExecutionContext,
    ) -> Result<serde_json::Value> {
        Ok(serde_json::json!({ "focused": false }))
    }
    async fn verify_postconditions(
        &self,
        _: &serde_json::Value,
        out: &serde_json::Value,
        _: &ExecutionContext,
    ) -> Result<PostconditionResult> {
        if out["focused"].as_bool() == Some(true) {
            Ok(PostconditionResult::verified("window focused"))
        } else {
            Ok(PostconditionResult::failed(
                "foreground window did not change",
            ))
        }
    }
}

#[tokio::test]
async fn integration_decision_and_verified_executor_enforce_permissions_and_postconditions() {
    let desc = ToolDescriptor {
        id: ToolId::new("window.focus").unwrap(),
        version: ToolVersion::new(1, 0, 0),
        description: "Focus window".into(),
        input_schema: serde_json::json!({ "type": "object", "required": ["app"] }),
        output_schema: serde_json::json!({ "type": "object", "required": ["focused"] }),
        permission: PermissionRequirement {
            tier: PermissionTier::LowRisk,
            capabilities: vec!["ui.window".into()],
            requires_confirmation: false,
            allowed_during_privacy_mute: false,
        },
        retry_policy: RetryPolicy::default(),
        timeout_ms: 1000,
        supports_rollback: false,
    };

    let mut exec = VerifiedToolExecutor::new(SecurityPolicy::new(false, false), None);
    exec.register(Arc::new(FailingPostconditionTool(desc.clone())))
        .unwrap();

    // Missing capability -> PermissionDenied
    let bad_ctx = ExecutionContext {
        idempotency_key: IdempotencyKey::generate(),
        timeout_ms: 1000,
        cancel: CancellationHandle::new(),
        grant: PermissionGrant {
            max_tier: PermissionTier::LowRisk,
            granted_capabilities: HashSet::new(),
            user_confirmed: false,
            privacy_muted: false,
        },
    };
    assert!(exec
        .execute_step(&desc.id, serde_json::json!({ "app": "firefox" }), &bad_ctx)
        .await
        .is_err());

    // Granted capability -> executes, catches postcondition failure
    let mut caps = HashSet::new();
    caps.insert("ui.window".into());
    let good_ctx = ExecutionContext {
        idempotency_key: IdempotencyKey::generate(),
        timeout_ms: 1000,
        cancel: CancellationHandle::new(),
        grant: PermissionGrant {
            max_tier: PermissionTier::LowRisk,
            granted_capabilities: caps,
            user_confirmed: false,
            privacy_muted: false,
        },
    };
    let err = exec
        .execute_step(&desc.id, serde_json::json!({ "app": "firefox" }), &good_ctx)
        .await
        .unwrap_err();
    assert_eq!(
        err.code,
        pico_core::tool_lifecycle::ToolErrorCode::PostconditionFailed
    );
}

#[test]
fn integration_ipc_halo_and_settings_sync() {
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(dir.path().join("settings.toml"));
    let mut settings = PicoSettings::default();
    settings.halo.click_to_barge_in = true;
    store.save_atomic(&settings).unwrap();

    let (loaded, _) = store.load_or_recover().unwrap();
    let mut halo = HaloController::new(loaded.halo, loaded.appearance.theme);
    assert!(!halo.steal_keyboard_focus());

    let guard = IpcReplayGuard::default();
    let env = IpcEnvelope::new_authenticated(Some("tok".into()), IpcRequest::GetSnapshot);
    let line = String::from_utf8(encode_ipc_line(&env).unwrap()).unwrap();
    let decoded = decode_ipc_envelope(&line).unwrap();
    guard.verify(&decoded, "tok").unwrap();

    halo.update_from_privacy(PrivacyState::Listening, 0.5, None);
    assert_eq!(halo.state.status_badge(), "LISTENING");
    halo.update_from_privacy(PrivacyState::Processing, 0.0, None);
    assert_eq!(halo.state.status_badge(), "THINKING");
    halo.update_from_privacy(PrivacyState::Speaking, 0.0, None);
    assert_eq!(halo.state.status_badge(), "SPEAKING");
    assert!(halo.on_primary_click());
    halo.update_from_privacy(PrivacyState::MicOff, 0.0, None);
    assert_eq!(halo.state.status_badge(), "IDLE");
}
