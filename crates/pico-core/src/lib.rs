pub mod config;
pub mod error;
pub mod events;
pub mod ipc;
pub mod privacy;
pub mod routing;
pub mod session;
pub mod tool_lifecycle;
pub mod traits;

pub use config::{
    AudioConfig, DecisionConfig, DesktopConfig, LearningConfig, MemoryConfig, PicoConfig,
    SecurityConfig, VoiceConfig,
};
pub use error::{PicoError, PicoErrorCode, Result};
pub use events::PicoEvent;
pub use ipc::{
    decode_ipc_envelope, default_ipc_endpoint, default_ipc_token_path, encode_ipc_line,
    read_ipc_token, send_ipc_request_sync, ClarificationView, DaemonSnapshot, IpcEnvelope,
    IpcReplayGuard, IpcRequest, IpcResponse, PendingConfirmationView, IPC_PROTOCOL_VERSION,
    MAX_IPC_FRAME_BYTES,
};
pub use privacy::{
    PrivacyState, PrivacyStateMachine, PrivacyTransitionReason, PrivacyTransitionRecord,
};
pub use routing::{
    match_emergency_privacy_command, validate_decision_output_schema, CancellationHandle,
    ClarificationResponse, DecisionModelOutput, DecisionModelProvider, DecisionModelRequest,
    DeterministicBypassFlags, DeterministicCommandKind, DeterministicIntentRouter,
    DeterministicRouteMatch, ExecutionPath, FallbackPolicy, InferenceBudget, MediaAction,
    ModelCapabilities, ModelLocality, ReasoningEscalationRequest, ReasoningEscalationResponse,
    RoutePriority, RouteTrace, RoutingContext, RoutingOutcome, ScrollDirection, TokenUsage,
};
pub use session::{
    ClarificationKind, ClarificationOption, ClarificationState, Message, Role, SessionId, ToolCall,
    ToolResult,
};
pub use tool_lifecycle::{
    validate_json_schema, ExecutionContext, ExecutionPlan, ExecutionReceipt, IdempotencyGuard,
    IdempotencyKey, PermissionGrant, PermissionRequirement, PlanStep, PostconditionResult,
    PreconditionResult, ReceiptStatus, RecoveryHint, RetryPolicy, StructuredToolError,
    ToolDescriptor, ToolErrorCode, ToolId, ToolVersion, TransactionalTool, TypedToolRegistry,
    VerifiedTool,
};
pub use traits::{
    AudioFormat, AudioSampleEncoding, CandidateAction, CandidateScore, DecisionModel, MemoryStore,
    PermissionTier, SpeechRecognizer, SpeechSynthesizer, SynthesizedAudio, Tool, VoiceInfo,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_id_generation() {
        let id1 = SessionId::new();
        let id2 = SessionId::new();
        assert_ne!(id1, id2);
        assert!(!id1.to_string().is_empty());
    }

    #[test]
    fn test_message_creation() {
        let sid = SessionId::new();
        let msg = Message::new_user(sid, "Hello Pico");
        assert_eq!(msg.role, Role::User);
        assert_eq!(msg.content, "Hello Pico");
        assert_eq!(msg.session_id, sid);
    }

    #[test]
    fn test_config_defaults() {
        let config = PicoConfig::default();
        assert_eq!(config.decision.model_version, "pico-decision-v1.0.0");
        assert_eq!(config.audio.sample_rate, 16000);
        assert!(config.learning.enabled);
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_event_serialization() {
        let sid = SessionId::new();
        let event = PicoEvent::VoiceActivityStarted {
            session_id: Some(sid),
            timestamp: chrono::Utc::now(),
        };
        assert_eq!(event.session_id(), Some(sid));
        let serialized = serde_json::to_string(&event).expect("Serialization failed");
        let deserialized: PicoEvent =
            serde_json::from_str(&serialized).expect("Deserialization failed");
        assert_eq!(event, deserialized);
    }

    #[test]
    fn test_error_codes_and_tool_result_truncation() {
        assert_eq!(
            PicoError::ToolNotFound("foo".into()).code(),
            PicoErrorCode::PicoToolNotFound
        );
        assert_eq!(
            PicoError::Security("bad".into()).code_str(),
            "PICO_SECURITY_VIOLATION"
        );

        let sid = SessionId::new();
        let huge = "🦀".repeat(20_000);
        let result = ToolResult {
            call_id: "c1".into(),
            name: "read_file".into(),
            success: true,
            content: serde_json::json!({ "text": huge }),
            error: None,
            execution_duration_ms: 1,
        };
        let msg = Message::new_tool_result(sid, &result);
        assert!(msg.content.ends_with("...[truncated]"));
        assert!(msg.content.chars().count() <= 16_384 + "...[truncated]".len());
    }

    #[test]
    fn test_privacy_state_machine_transitions_and_emergency_preemption() {
        let sm = PrivacyStateMachine::new(PrivacyState::MicOff);
        assert_eq!(sm.current_state(), PrivacyState::MicOff);
        assert!(!sm.allows_audio_capture());

        // Arm software wake -> Listening -> Processing -> Speaking -> Listening (barge-in)
        sm.transition_to(
            PrivacyState::SoftwareWakeArmed,
            PrivacyTransitionReason::UserCommand,
        )
        .unwrap();
        assert!(sm.allows_audio_capture());
        sm.transition_to(
            PrivacyState::Listening,
            PrivacyTransitionReason::WakePhraseDetected,
        )
        .unwrap();
        sm.transition_to(
            PrivacyState::Processing,
            PrivacyTransitionReason::SpeechEndpointDetected,
        )
        .unwrap();
        assert!(!sm.allows_audio_capture());
        sm.transition_to(
            PrivacyState::Speaking,
            PrivacyTransitionReason::ResponseReady,
        )
        .unwrap();
        assert!(sm.allows_audio_capture());
        sm.transition_to(PrivacyState::Listening, PrivacyTransitionReason::BargeIn)
            .unwrap();

        // Invalid jump directly from MicOff to Speaking must fail
        let sm2 = PrivacyStateMachine::new(PrivacyState::MicOff);
        assert!(sm2
            .transition_to(
                PrivacyState::Speaking,
                PrivacyTransitionReason::ResponseReady
            )
            .is_err());

        // Emergency mute preempts active Listening immediately
        let rec = sm.emergency_mute("user said mute microphone");
        assert_eq!(rec.from, PrivacyState::Listening);
        assert_eq!(rec.to, PrivacyState::EmergencyMuted);
        assert_eq!(sm.current_state(), PrivacyState::EmergencyMuted);
        assert!(!sm.allows_audio_capture());

        // Cannot transition directly out of EmergencyMuted
        assert!(sm
            .transition_to(
                PrivacyState::SoftwareWakeArmed,
                PrivacyTransitionReason::UserCommand
            )
            .is_err());

        // Errors cannot bypass EmergencyMuted
        let err_rec = sm.enter_error("audio backend hiccup");
        assert_eq!(err_rec.to, PrivacyState::EmergencyMuted);
        assert_eq!(sm.current_state(), PrivacyState::EmergencyMuted);

        // Explicit unmute transitions strictly to MicOff
        let cleared = sm.clear_emergency_mute().unwrap();
        assert_eq!(cleared.to, PrivacyState::MicOff);
        assert_eq!(sm.current_state(), PrivacyState::MicOff);
    }

    #[test]
    fn test_routing_priority_ordering_and_schema_validation() {
        assert!(RoutePriority::EmergencyPrivacyOverride < RoutePriority::ExactDeterministic);
        assert!(RoutePriority::ExactDeterministic < RoutePriority::ContextualDeterministic);
        assert!(RoutePriority::ContextualDeterministic < RoutePriority::LightweightDecisionModel);
        assert!(RoutePriority::LightweightDecisionModel < RoutePriority::AdvancedReasoning);
        assert!(RoutePriority::AdvancedReasoning < RoutePriority::ExplicitClarification);

        let em = match_emergency_privacy_command("Mute microphone!").unwrap();
        assert_eq!(em.priority, RoutePriority::EmergencyPrivacyOverride);
        assert_eq!(
            em.command,
            DeterministicCommandKind::EmergencyMuteMicrophone
        );
        assert_eq!(em.bypass, DeterministicBypassFlags::full_bypass());

        let stop = match_emergency_privacy_command("stop listening").unwrap();
        assert_eq!(
            stop.command,
            DeterministicCommandKind::EmergencyStopListening
        );
        assert!(match_emergency_privacy_command("open firefox").is_none());

        let valid_json = serde_json::json!({
            "selected_tool_id": "window.focus",
            "arguments": { "app": "firefox" },
            "confidence": 0.91
        });
        let parsed = validate_decision_output_schema(&valid_json, 0.65).unwrap();
        assert_eq!(parsed.selected_tool_id.as_deref(), Some("window.focus"));

        let low_conf = serde_json::json!({
            "selected_tool_id": "window.focus",
            "arguments": { "app": "firefox" },
            "confidence": 0.40
        });
        assert!(validate_decision_output_schema(&low_conf, 0.65).is_err());

        let missing_question = serde_json::json!({
            "confidence": 0.40,
            "requires_clarification": true
        });
        assert!(validate_decision_output_schema(&missing_question, 0.65).is_err());
    }

    struct MockVerifiedEchoTool {
        desc: ToolDescriptor,
        fail_postcondition: bool,
    }

    #[async_trait::async_trait]
    impl VerifiedTool for MockVerifiedEchoTool {
        fn descriptor(&self) -> &ToolDescriptor {
            &self.desc
        }

        async fn check_preconditions(
            &self,
            arguments: &serde_json::Value,
            _ctx: &ExecutionContext,
        ) -> Result<PreconditionResult> {
            if arguments.get("text").and_then(|v| v.as_str()) == Some("forbidden") {
                return Ok(PreconditionResult::fail("blocked by precondition"));
            }
            Ok(PreconditionResult::ok())
        }

        async fn execute(
            &self,
            arguments: serde_json::Value,
            _ctx: &ExecutionContext,
        ) -> Result<serde_json::Value> {
            Ok(serde_json::json!({ "typed": arguments["text"] }))
        }

        async fn verify_postconditions(
            &self,
            _arguments: &serde_json::Value,
            _output: &serde_json::Value,
            _ctx: &ExecutionContext,
        ) -> Result<PostconditionResult> {
            if self.fail_postcondition {
                Ok(PostconditionResult::failed("focused input unchanged"))
            } else {
                Ok(PostconditionResult::verified("text verified in target"))
            }
        }
    }

    #[tokio::test]
    async fn test_typed_tool_lifecycle_idempotency_and_plan_dag() {
        let desc = ToolDescriptor {
            id: ToolId::new("desktop.type_text").unwrap(),
            version: ToolVersion::parse("1.2.0").unwrap(),
            description: "Type text".into(),
            input_schema: serde_json::json!({
                "type": "object",
                "required": ["text"],
                "properties": { "text": { "type": "string" } }
            }),
            output_schema: serde_json::json!({
                "type": "object",
                "required": ["typed"],
                "properties": { "typed": { "type": "string" } }
            }),
            permission: PermissionRequirement {
                tier: PermissionTier::LowRisk,
                capabilities: vec!["ui.input".into()],
                requires_confirmation: false,
                allowed_during_privacy_mute: false,
            },
            retry_policy: RetryPolicy::default(),
            timeout_ms: 2000,
            supports_rollback: false,
        };

        let mut reg = TypedToolRegistry::new();
        reg.register(std::sync::Arc::new(MockVerifiedEchoTool {
            desc: desc.clone(),
            fail_postcondition: false,
        }))
        .unwrap();

        let mut caps = std::collections::HashSet::new();
        caps.insert("ui.input".to_string());
        let ctx = ExecutionContext {
            idempotency_key: IdempotencyKey::new("req-1").unwrap(),
            timeout_ms: 2000,
            cancel: CancellationHandle::new(),
            grant: PermissionGrant {
                max_tier: PermissionTier::LowRisk,
                granted_capabilities: caps.clone(),
                user_confirmed: false,
                privacy_muted: false,
            },
        };

        let (out, receipt) = reg
            .execute_verified(&desc.id, serde_json::json!({ "text": "hello" }), &ctx)
            .await
            .unwrap();
        assert_eq!(out["typed"], "hello");
        assert_eq!(receipt.status, ReceiptStatus::Succeeded);
        assert!(receipt.preconditions_passed && receipt.postconditions_passed);

        // Duplicate idempotency key must be rejected
        assert!(reg
            .execute_verified(&desc.id, serde_json::json!({ "text": "hello" }), &ctx)
            .await
            .is_err());

        // Precondition failure is recorded and fails closed
        let ctx2 = ExecutionContext {
            idempotency_key: IdempotencyKey::new("req-2").unwrap(),
            timeout_ms: 2000,
            cancel: CancellationHandle::new(),
            grant: ctx.grant.clone(),
        };
        assert!(reg
            .execute_verified(&desc.id, serde_json::json!({ "text": "forbidden" }), &ctx2)
            .await
            .is_err());

        // Plan DAG validation accepts valid DAG and rejects cycles
        let valid_plan = ExecutionPlan {
            plan_id: "p1".into(),
            steps: vec![
                PlanStep {
                    step_id: "a".into(),
                    tool_id: desc.id.clone(),
                    arguments: serde_json::json!({ "text": "1" }),
                    depends_on: vec![],
                    idempotency_key: IdempotencyKey::generate(),
                },
                PlanStep {
                    step_id: "b".into(),
                    tool_id: desc.id.clone(),
                    arguments: serde_json::json!({ "text": "2" }),
                    depends_on: vec!["a".into()],
                    idempotency_key: IdempotencyKey::generate(),
                },
            ],
        };
        assert_eq!(valid_plan.validate_dag().unwrap(), vec!["a", "b"]);

        let cyclic_plan = ExecutionPlan {
            plan_id: "p2".into(),
            steps: vec![
                PlanStep {
                    step_id: "a".into(),
                    tool_id: desc.id.clone(),
                    arguments: serde_json::json!({}),
                    depends_on: vec!["b".into()],
                    idempotency_key: IdempotencyKey::generate(),
                },
                PlanStep {
                    step_id: "b".into(),
                    tool_id: desc.id,
                    arguments: serde_json::json!({}),
                    depends_on: vec!["a".into()],
                    idempotency_key: IdempotencyKey::generate(),
                },
            ],
        };
        assert!(cyclic_plan.validate_dag().is_err());
    }
}
