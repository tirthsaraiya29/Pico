use crate::error::{PicoError, Result};
use crate::privacy::PrivacyState;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Strict routing priority order (lower numeric rank = higher priority).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum RoutePriority {
    /// Priority 1: Emergency privacy and safety overrides (`mute microphone`, `stop listening`).
    EmergencyPrivacyOverride = 1,
    /// Priority 2: Exact deterministic desktop commands.
    ExactDeterministic = 2,
    /// Priority 3: Contextual deterministic desktop commands.
    ContextualDeterministic = 3,
    /// Priority 4: Lightweight structured decision model.
    LightweightDecisionModel = 4,
    /// Priority 5: Advanced reasoning & multi-step orchestration escalation.
    AdvancedReasoning = 5,
    /// Priority 6: Explicit user clarification when confidence is insufficient.
    ExplicitClarification = 6,
}

impl RoutePriority {
    pub const fn rank(self) -> u8 {
        self as u8
    }

    pub const fn execution_path(self) -> ExecutionPath {
        match self {
            Self::EmergencyPrivacyOverride => ExecutionPath::EmergencyPrivacy,
            Self::ExactDeterministic | Self::ContextualDeterministic => {
                ExecutionPath::Deterministic
            }
            Self::LightweightDecisionModel => ExecutionPath::DecisionModel,
            Self::AdvancedReasoning => ExecutionPath::AdvancedReasoning,
            Self::ExplicitClarification => ExecutionPath::Clarification,
        }
    }
}

/// High-level 3-path execution classification (+ emergency privacy & clarification).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ExecutionPath {
    EmergencyPrivacy,
    Deterministic,
    DecisionModel,
    AdvancedReasoning,
    Clarification,
}

/// Flags proving that deterministic and emergency routes bypass heavyweight AI subsystems.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeterministicBypassFlags {
    pub bypass_llm_inference: bool,
    pub bypass_embeddings: bool,
    pub bypass_tool_indexing: bool,
    pub bypass_tts_init: bool,
}

impl DeterministicBypassFlags {
    /// Full bypass for Priority 1–3 deterministic and emergency privacy commands.
    pub const fn full_bypass() -> Self {
        Self {
            bypass_llm_inference: true,
            bypass_embeddings: true,
            bypass_tool_indexing: true,
            bypass_tts_init: true,
        }
    }

    /// No bypasses active (used by Path B / Path C).
    pub const fn none() -> Self {
        Self {
            bypass_llm_inference: false,
            bypass_embeddings: false,
            bypass_tool_indexing: false,
            bypass_tts_init: false,
        }
    }
}

/// Scroll direction for deterministic navigation commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

/// Media playback actions for deterministic media controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaAction {
    PlayPause,
    Next,
    Previous,
    Stop,
    VolumeUp,
    VolumeDown,
    MuteToggle,
}

/// Mid-workflow steering controls for active agent or orchestration runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SteeringAction {
    Pause,
    Resume,
    SkipStep,
    AbortWorkflow,
}

/// Deterministic command payload routed without LLM inference.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DeterministicCommandKind {
    EmergencyMuteMicrophone,
    EmergencyStopListening,
    TypeText {
        text: String,
    },
    SendEnter,
    NewLine,
    SearchCurrentPage {
        query: String,
    },
    CopySelection,
    PasteClipboard,
    CutSelection,
    SelectAll,
    Undo,
    SwitchApplication {
        target: String,
    },
    MinimizeActiveWindow,
    MaximizeActiveWindow,
    RestoreActiveWindow,
    CloseActiveWindow,
    Scroll {
        direction: ScrollDirection,
        lines: u32,
    },
    OpenSettings,
    LaunchApplication {
        target: String,
    },
    MediaControl {
        action: MediaAction,
    },
    SteeringControl {
        action: SteeringAction,
    },
    Custom {
        action_id: String,
        arguments: serde_json::Value,
    },
}

/// Context snapshot passed to deterministic and decision-model routers.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RoutingContext {
    pub privacy_state: Option<PrivacyState>,
    pub active_app: Option<String>,
    pub active_window_title: Option<String>,
    pub has_focused_editable: bool,
    pub has_selection: bool,
}

/// Result of a Priority 1–3 deterministic route match.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeterministicRouteMatch {
    pub priority: RoutePriority,
    pub command: DeterministicCommandKind,
    pub bypass: DeterministicBypassFlags,
    pub requires_confirmation: bool,
}

/// Checks Priority 1 emergency privacy and safety commands before any other routing.
pub fn match_emergency_privacy_command(transcript: &str) -> Option<DeterministicRouteMatch> {
    let normalized = transcript
        .trim()
        .to_lowercase()
        .trim_end_matches(['.', '!', '?'])
        .to_string();

    let cmd = match normalized.as_str() {
        "mute microphone"
        | "mute mic"
        | "privacy mute"
        | "emergency mute"
        | "turn off microphone"
        | "mic off" => DeterministicCommandKind::EmergencyMuteMicrophone,
        "stop listening" | "cancel listening" | "abort listening" => {
            DeterministicCommandKind::EmergencyStopListening
        }
        _ => return None,
    };

    Some(DeterministicRouteMatch {
        priority: RoutePriority::EmergencyPrivacyOverride,
        command: cmd,
        bypass: DeterministicBypassFlags::full_bypass(),
        requires_confirmation: false,
    })
}

/// Contract for Priority 2–3 deterministic intent routers.
pub trait DeterministicIntentRouter: Send + Sync {
    /// Attempts to resolve `transcript` deterministically without AI inference.
    fn route(&self, transcript: &str, context: &RoutingContext) -> Option<DeterministicRouteMatch>;
}

/// Locality of a decision-model provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelLocality {
    Local,
    Remote,
}

/// Capability metadata advertised by a decision-model provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCapabilities {
    pub provider_id: String,
    pub model_id: String,
    pub locality: ModelLocality,
    pub max_context_tokens: usize,
    pub supports_structured_json: bool,
    pub supports_cancellation: bool,
}

/// Token and latency budget enforced on a decision-model invocation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct InferenceBudget {
    pub max_input_tokens: usize,
    pub max_output_tokens: usize,
    pub timeout_ms: u64,
    pub confidence_threshold: f32,
    pub idle_unload_after_secs: u64,
}

impl Default for InferenceBudget {
    fn default() -> Self {
        Self {
            max_input_tokens: 2048,
            max_output_tokens: 512,
            timeout_ms: 3000,
            confidence_threshold: 0.65,
            idle_unload_after_secs: 120,
        }
    }
}

impl InferenceBudget {
    pub fn validate(&self) -> Result<()> {
        if self.max_input_tokens == 0 || self.max_output_tokens == 0 {
            return Err(PicoError::Config(
                "Decision model token budgets must be greater than zero".into(),
            ));
        }
        if self.timeout_ms == 0 {
            return Err(PicoError::Config(
                "Decision model timeout_ms must be greater than zero".into(),
            ));
        }
        if !self.confidence_threshold.is_finite()
            || self.confidence_threshold <= 0.0
            || self.confidence_threshold > 1.0
        {
            return Err(PicoError::Config(
                "Decision model confidence_threshold must be in (0.0, 1.0]".into(),
            ));
        }
        Ok(())
    }
}

/// Cooperative cancellation handle shared between caller and model provider.
#[derive(Debug, Clone, Default)]
pub struct CancellationHandle {
    cancelled: Arc<AtomicBool>,
}

impl CancellationHandle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

/// Token accounting for a model inference call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: usize,
    pub output_tokens: usize,
}

/// Request sent to a Priority 4 lightweight decision-model provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionModelRequest {
    pub request_id: String,
    pub utterance: String,
    pub candidate_tool_ids: Vec<String>,
    pub context: RoutingContext,
    pub budget: InferenceBudget,
}

/// Strictly validated structured output from a decision-model provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionModelOutput {
    #[serde(default)]
    pub selected_tool_id: Option<String>,
    #[serde(default)]
    pub arguments: serde_json::Value,
    pub confidence: f32,
    #[serde(default)]
    pub requires_clarification: bool,
    #[serde(default)]
    pub clarification_question: Option<String>,
    #[serde(default)]
    pub escalate_to_reasoning: bool,
    #[serde(default)]
    pub token_usage: TokenUsage,
    #[serde(default)]
    pub latency_ms: u64,
}

/// Validates raw JSON output from a decision-model provider against the strict v2 schema.
pub fn validate_decision_output_schema(
    raw: &serde_json::Value,
    confidence_threshold: f32,
) -> Result<DecisionModelOutput> {
    if !raw.is_object() {
        return Err(PicoError::Serialization(
            "Decision model output must be a JSON object".into(),
        ));
    }
    let output: DecisionModelOutput = serde_json::from_value(raw.clone()).map_err(|e| {
        PicoError::Serialization(format!("Decision model output schema mismatch: {}", e))
    })?;

    if !output.confidence.is_finite() || !(0.0..=1.0).contains(&output.confidence) {
        return Err(PicoError::Serialization(format!(
            "Decision model confidence {} out of [0.0, 1.0]",
            output.confidence
        )));
    }
    if !output.arguments.is_null() && !output.arguments.is_object() {
        return Err(PicoError::Serialization(
            "Decision model 'arguments' must be a JSON object or null".into(),
        ));
    }
    if output.requires_clarification
        && output
            .clarification_question
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
    {
        return Err(PicoError::Serialization(
            "Decision model set requires_clarification=true without clarification_question".into(),
        ));
    }
    if output.selected_tool_id.is_some()
        && !output.requires_clarification
        && !output.escalate_to_reasoning
        && output.confidence < confidence_threshold
    {
        return Err(PicoError::Inference(format!(
            "Decision model confidence {:.3} below threshold {:.3}",
            output.confidence, confidence_threshold
        )));
    }
    Ok(output)
}

/// Pluggable Priority 4 decision-model provider trait (local or remote).
#[async_trait]
pub trait DecisionModelProvider: Send + Sync {
    fn capabilities(&self) -> ModelCapabilities;

    async fn infer(
        &self,
        request: DecisionModelRequest,
        cancel: CancellationHandle,
    ) -> Result<DecisionModelOutput>;

    /// Unloads model weights from memory when idle or under memory pressure.
    async fn unload(&self) -> Result<()>;

    fn is_loaded(&self) -> bool;

    async fn health_check(&self) -> Result<()>;
}

/// Fallback configuration when a primary decision-model provider fails or times out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FallbackPolicy {
    pub primary_provider_id: String,
    pub fallback_provider_ids: Vec<String>,
    pub escalate_on_low_confidence: bool,
}

/// Priority 5 advanced reasoning escalation request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReasoningEscalationRequest {
    pub request_id: String,
    pub utterance: String,
    pub context: RoutingContext,
    pub prior_decision: Option<DecisionModelOutput>,
    pub budget: InferenceBudget,
}

/// Priority 5 advanced reasoning escalation response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReasoningEscalationResponse {
    pub plan_step_ids: Vec<String>,
    pub summary: String,
    pub confidence: f32,
    pub token_usage: TokenUsage,
}

/// Priority 6 explicit clarification response when confidence is insufficient.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClarificationResponse {
    pub question: String,
    pub candidate_actions: Vec<String>,
    pub reason: String,
    pub confidence: f32,
}

/// Privacy-redacted routing trace explaining which path was selected without exposing sensitive payloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteTrace {
    pub priority: RoutePriority,
    pub path: ExecutionPath,
    pub bypass: DeterministicBypassFlags,
    pub provider_id: Option<String>,
    pub latency_ms: u64,
    pub summary: String,
}

/// Unified routing outcome across Priorities 1–6.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RoutingOutcome {
    Deterministic {
        matched: DeterministicRouteMatch,
        trace: RouteTrace,
    },
    DecisionModel {
        output: DecisionModelOutput,
        trace: RouteTrace,
    },
    AdvancedReasoning {
        response: ReasoningEscalationResponse,
        trace: RouteTrace,
    },
    Clarification {
        clarification: ClarificationResponse,
        trace: RouteTrace,
    },
}

impl RoutingOutcome {
    pub fn priority(&self) -> RoutePriority {
        match self {
            Self::Deterministic { trace, .. }
            | Self::DecisionModel { trace, .. }
            | Self::AdvancedReasoning { trace, .. }
            | Self::Clarification { trace, .. } => trace.priority,
        }
    }

    pub fn trace(&self) -> &RouteTrace {
        match self {
            Self::Deterministic { trace, .. }
            | Self::DecisionModel { trace, .. }
            | Self::AdvancedReasoning { trace, .. }
            | Self::Clarification { trace, .. } => trace,
        }
    }
}
