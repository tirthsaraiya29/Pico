use crate::skydive::SkydiveController;
use chrono::Utc;
use pico_audio::BluetoothProfilePolicy;
use pico_core::config::PicoConfig;
use pico_core::error::{PicoError, Result};
use pico_core::events::PicoEvent;
use pico_core::privacy::PrivacyState;
use pico_core::routing::{
    match_emergency_privacy_command, CancellationHandle, DecisionModelOutput,
    DecisionModelProvider, DecisionModelRequest, DeterministicCommandKind, ExecutionPath,
    FallbackPolicy, InferenceBudget, MediaAction, ModelCapabilities, ModelLocality, RoutingContext,
    RoutingOutcome, ScrollDirection, SteeringAction,
};
use pico_core::session::{ClarificationState, Message, SessionId, ToolCall, ToolResult};
use pico_core::tool_lifecycle::{
    ExecutionContext, IdempotencyKey, PermissionGrant, ToolDescriptor, ToolId, ToolVersion,
};
use pico_core::traits::{CandidateScore, MemoryStore, PermissionTier};
use pico_decision::{
    resolve_followup, ClarificationOutcome, DecisionEngine, DecisionResult,
    HybridDecisionOrchestrator, ResponseSynthesizer, ToolEntry,
};
use pico_learning::{
    EvaluationMetrics, LabelQuality, LearningManager, ModelCheckpoint, ObservationRecord,
};
use pico_memory::MemoryManager;
use pico_platform::{
    DesktopAutomationBackend, PlatformAudio, PlatformMedia, WindowMatchResolution,
};
use pico_privacy::PrivacySupervisor;
use pico_router::{PicoDeterministicRouter, RouterDecision};
use pico_security::{
    AuditLogger, ChannelConfirmationManager, ConfirmationProvider, PathSandbox, SecurityPolicy,
};
use pico_tools::{
    build_default_registry, LegacyToolVerifiedAdapter, ToolRegistry, VerifiedToolExecutor,
};
use pico_voice::VoicePipeline;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{broadcast, Mutex};
use tracing::{info, warn};

type ClarificationStore = Arc<Mutex<HashMap<SessionId, ClarificationState>>>;

const MAX_PENDING_CLARIFICATIONS: usize = 256;

async fn store_clarification_bounded(
    store: &ClarificationStore,
    session_id: SessionId,
    state: ClarificationState,
) {
    let mut map = store.lock().await;
    map.retain(|_, pending| !pending.is_expired());
    if state.is_expired() {
        map.remove(&session_id);
        return;
    }

    if !map.contains_key(&session_id) && map.len() >= MAX_PENDING_CLARIFICATIONS {
        let oldest = map
            .iter()
            .min_by_key(|(_, pending)| pending.created_at.timestamp_millis())
            .map(|(id, _)| *id);
        if let Some(oldest_id) = oldest {
            map.remove(&oldest_id);
        }
    }
    map.insert(session_id, state);
}

/// Returns the only supported runtime platform. Unknown targets fail closed.
fn host_os_name() -> Result<&'static str> {
    #[cfg(target_os = "windows")]
    {
        Ok("windows")
    }
    #[cfg(target_os = "linux")]
    {
        Ok("linux")
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        Err(PicoError::Platform(
            "Pico currently supports Windows and Linux only; refusing to initialize tools".into(),
        ))
    }
}

/// Validates platform-scoped tool names before decision-index ingestion.
/// Universal/core tools are tagged with the current host, so the live index
/// contains exactly one platform and can never retrieve a foreign OS catalog.
fn tool_os_for_host<'a>(tool_name: &str, host_os: &'a str) -> Result<&'a str> {
    if (tool_name.starts_with("windows.") && host_os != "windows")
        || (tool_name.starts_with("linux.") && host_os != "linux")
    {
        return Err(PicoError::Platform(format!(
            "Refusing to ingest foreign-platform tool '{}' on {}",
            tool_name, host_os
        )));
    }
    Ok(host_os)
}

fn host_automation_backend() -> Result<Arc<dyn DesktopAutomationBackend>> {
    #[cfg(target_os = "linux")]
    {
        Ok(Arc::new(pico_platform_linux::LinuxAutomationBackend::new()))
    }
    #[cfg(target_os = "windows")]
    {
        Ok(Arc::new(
            pico_platform_windows::WindowsAutomationBackend::new(),
        ))
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        Err(PicoError::Platform(
            "Desktop automation is supported on Windows and Linux only".into(),
        ))
    }
}

/// Bridges the calibrated `DecisionEngine` into `HybridDecisionOrchestrator` as a schema-checked
/// `DecisionModelProvider` while preserving rich candidate/clarification metadata.
struct DecisionEngineProvider {
    decision: Arc<DecisionEngine>,
    invocations: Arc<AtomicU64>,
    recent_results: std::sync::Mutex<VecDeque<(String, DecisionResult)>>,
}

fn strip_context_markers(utterance: &str) -> &str {
    let mut s = utterance.trim_end();
    loop {
        if let Some(idx) = s.rfind(" [context_app=") {
            if s.ends_with(']') {
                s = s[..idx].trim_end();
                continue;
            }
        }
        if let Some(idx) = s.rfind(" [context_file=") {
            if s.ends_with(']') {
                s = s[..idx].trim_end();
                continue;
            }
        }
        break;
    }
    s
}

impl DecisionEngineProvider {
    fn new(decision: Arc<DecisionEngine>, invocations: Arc<AtomicU64>) -> Self {
        Self {
            decision,
            invocations,
            recent_results: std::sync::Mutex::new(VecDeque::with_capacity(32)),
        }
    }

    fn record_result(&self, request_id: String, res: DecisionResult) {
        if let Ok(mut guard) = self.recent_results.lock() {
            if guard.len() >= 32 {
                guard.pop_front();
            }
            guard.push_back((request_id, res));
        }
    }

    fn take_recent_by_utterance(&self, utterance: &str) -> Option<DecisionResult> {
        let mut guard = self.recent_results.lock().ok()?;
        let target = strip_context_markers(utterance);
        let pos = guard
            .iter()
            .rposition(|(u, _)| u == utterance || strip_context_markers(u) == target)?;
        guard.remove(pos).map(|(_, res)| res)
    }
}

#[async_trait::async_trait]
impl DecisionModelProvider for DecisionEngineProvider {
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities {
            provider_id: "pico-decision-engine".into(),
            model_id: "pico-calibrated-ranker".into(),
            locality: ModelLocality::Local,
            max_context_tokens: 4096,
            supports_structured_json: true,
            supports_cancellation: true,
        }
    }

    async fn infer(
        &self,
        request: DecisionModelRequest,
        cancel: CancellationHandle,
    ) -> Result<DecisionModelOutput> {
        if cancel.is_cancelled() {
            return Err(PicoError::Cancelled(
                "Decision model invocation cancelled".into(),
            ));
        }
        self.invocations.fetch_add(1, Ordering::AcqRel);
        let started = Instant::now();
        let outcome = self.decision.decide(&request.utterance).await?;
        let latency_ms = started.elapsed().as_millis() as u64;

        let output = match &outcome {
            DecisionResult::ActionSelected {
                action_name,
                arguments,
                confidence,
                ranked_scores,
            } => {
                let effective_conf = ranked_scores
                    .first()
                    .map(|s| s.executability_probability.max(*confidence))
                    .unwrap_or(*confidence)
                    .clamp(0.0, 1.0);
                DecisionModelOutput {
                    selected_tool_id: Some(action_name.clone()),
                    arguments: arguments.clone(),
                    confidence: effective_conf,
                    requires_clarification: false,
                    clarification_question: None,
                    escalate_to_reasoning: false,
                    token_usage: Default::default(),
                    latency_ms,
                }
            }
            DecisionResult::ClarificationRequired { prompt, .. } => DecisionModelOutput {
                selected_tool_id: None,
                arguments: serde_json::Value::Null,
                confidence: 0.4,
                requires_clarification: true,
                clarification_question: Some(prompt.clone()),
                escalate_to_reasoning: false,
                token_usage: Default::default(),
                latency_ms,
            },
            DecisionResult::DirectConversation { response } => DecisionModelOutput {
                selected_tool_id: None,
                arguments: serde_json::json!({ "direct_response": response }),
                confidence: 1.0,
                requires_clarification: false,
                clarification_question: None,
                escalate_to_reasoning: false,
                token_usage: Default::default(),
                latency_ms,
            },
        };

        self.record_result(request.utterance, outcome);
        Ok(output)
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

pub struct PicoRuntime {
    config: PicoConfig,
    session_id: Arc<Mutex<SessionId>>,
    privacy: Arc<PrivacySupervisor>,
    automation: Arc<dyn DesktopAutomationBackend>,
    deterministic_router: PicoDeterministicRouter,
    hybrid_orchestrator: Arc<HybridDecisionOrchestrator>,
    decision_provider: Arc<DecisionEngineProvider>,
    decision: Arc<DecisionEngine>,
    learning: Arc<LearningManager>,
    registry: Arc<ToolRegistry>,
    verified_executor: Arc<VerifiedToolExecutor>,
    confirmation_mgr: Arc<ChannelConfirmationManager>,
    memory: Arc<MemoryManager>,
    voice: Arc<VoicePipeline>,
    skydive: Arc<SkydiveController>,
    event_tx: broadcast::Sender<PicoEvent>,
    active_turn_cancels: std::sync::Mutex<HashMap<SessionId, Arc<AtomicBool>>>,
    last_observation_by_session: Arc<Mutex<HashMap<SessionId, String>>>,
    clarifications: ClarificationStore,
    decision_invocations: Arc<AtomicU64>,
    deterministic_bypasses: Arc<AtomicU64>,
}

impl PicoRuntime {
    /// Initializes the full Pico assistant runtime with deterministic-first routing,
    /// schema-validated hybrid orchestration, verified tool execution, and privacy supervision.
    pub fn new(config: PicoConfig) -> Result<Self> {
        let host_os = host_os_name()?;

        let (event_tx, _) = broadcast::channel::<PicoEvent>(256);
        let privacy = Arc::new(PrivacySupervisor::new(
            PrivacyState::MicOff,
            config.voice.wake_word.enabled,
        ));
        let automation = host_automation_backend()?;

        let sandbox = Arc::new(PathSandbox::new(
            config.security.allowed_directories.clone(),
            config.security.blocked_directories.clone(),
        ));

        let audit_logger = if config.security.audit_log_path.as_os_str().is_empty() {
            None
        } else {
            Some(Arc::new(AuditLogger::new(&config.security.audit_log_path)))
        };

        let mut policy = SecurityPolicy::new(
            config.security.policy_mode == "Strict",
            config.security.require_confirmation_for_shell,
        );

        let confirmation_timeout =
            std::time::Duration::from_secs(config.security.command_timeout_seconds.max(10));
        let sid_ref = Arc::new(Mutex::new(SessionId::new()));
        let mut confirmation_mgr = ChannelConfirmationManager::new(confirmation_timeout);
        let ev_sender = event_tx.clone();
        confirmation_mgr.set_prompt_callback(Arc::new(move |session_id, req_id, tool, args| {
            let sid = session_id
                .and_then(|raw| uuid::Uuid::parse_str(raw).ok())
                .map(SessionId);
            let _ = ev_sender.send(PicoEvent::ToolPermissionPrompt {
                session_id: sid,
                call_id: req_id.to_string(),
                tool: tool.to_string(),
                arguments: args.clone(),
                reason: format!("Action '{}' requires user confirmation", tool),
            });
        }));
        let confirmation_mgr = Arc::new(confirmation_mgr);
        policy.set_confirmation_provider(confirmation_mgr.clone());

        let registry = Arc::new(build_default_registry(
            policy.clone(),
            sandbox,
            audit_logger.clone(),
        )?);
        let mut verified_executor = VerifiedToolExecutor::new(policy, audit_logger);
        let decision = Arc::new(DecisionEngine::new(config.decision.clone()));
        let deterministic_router =
            PicoDeterministicRouter::new(config.security.policy_mode == "Strict");
        let mut hybrid_orchestrator = HybridDecisionOrchestrator::new(
            deterministic_router.clone(),
            FallbackPolicy {
                primary_provider_id: "pico-decision-engine".into(),
                fallback_provider_ids: Vec::new(),
                escalate_on_low_confidence: false,
            },
        );

        {
            let tool_idx = decision.tool_index();
            let mut idx = tool_idx.write().unwrap();
            for tool in registry.all_tools() {
                let os = tool_os_for_host(tool.name(), host_os)?;
                let parts: Vec<&str> = tool.name().split('.').collect();
                let cat = if (tool.name().starts_with("windows.")
                    || tool.name().starts_with("linux."))
                    && parts.len() >= 2
                {
                    parts[1]
                } else {
                    match tool.name() {
                        "open_application" | "close_application" | "app_launch" => "application",
                        n if n.starts_with("app.") || n.contains("application") => "application",
                        n if n.starts_with("sys.") || n.contains("system") => "system",
                        n if n.starts_with("process.") || n.contains("process") => "process",
                        n if n.starts_with("fs.") || n.contains("file") => "filesystem",
                        n if n.starts_with("audio.") || n.contains("volume") => "audio",
                        n if n.starts_with("display.") || n.contains("brightness") => "display",
                        n if n.starts_with("power.") || n.contains("lock") => "power",
                        n if n.starts_with("network.") || n.contains("ping") => "network",
                        n if n.contains("calc") || n.contains("math") => "calculator",
                        n if n.contains("timer") => "timer",
                        n if n.contains("clip") => "clipboard",
                        n if n.contains("web") || n.contains("http") => "network",
                        _ => "utility",
                    }
                };

                idx.add_entry(ToolEntry {
                    name: tool.name().to_string(),
                    description: tool.description().to_string(),
                    category: cat.to_string(),
                    os: os.to_string(),
                    permission_tier: tool.permission_tier(),
                    parameters_schema: tool.parameters_schema(),
                });

                let adapter = LegacyToolVerifiedAdapter::new(
                    Arc::clone(&tool),
                    ToolVersion::new(1, 0, 0),
                    serde_json::json!({ "type": "object" }),
                )?;
                let descriptor: ToolDescriptor =
                    pico_core::tool_lifecycle::VerifiedTool::descriptor(&adapter).clone();
                hybrid_orchestrator.register_tool(descriptor);
                verified_executor.register(Arc::new(adapter))?;
            }
        }

        let learning = Arc::new(LearningManager::new(config.learning.clone())?);
        let memory = Arc::new(MemoryManager::new(config.memory.clone())?);

        decision.set_history_provider(learning.clone());
        decision.set_memory_store(memory.clone());

        if let Ok(Some(active_chk)) = learning.store().get_active_checkpoint() {
            decision.update_weights(active_chk.weights, active_chk.version);
        }

        let decision_invocations = Arc::new(AtomicU64::new(0));
        let decision_provider = Arc::new(DecisionEngineProvider::new(
            Arc::clone(&decision),
            Arc::clone(&decision_invocations),
        ));
        hybrid_orchestrator.register_provider(decision_provider.clone());

        let voice = Arc::new(VoicePipeline::new_with_privacy(
            config.voice.clone(),
            config.audio.clone(),
            Arc::clone(&privacy),
            BluetoothProfilePolicy::PreserveA2dpStereo,
            event_tx.clone(),
        )?);
        voice.emit_backend_status();

        Ok(Self {
            config,
            session_id: sid_ref,
            privacy,
            automation,
            deterministic_router,
            hybrid_orchestrator: Arc::new(hybrid_orchestrator),
            decision_provider,
            decision,
            learning,
            registry,
            verified_executor: Arc::new(verified_executor),
            confirmation_mgr,
            memory,
            voice,
            skydive: Arc::new(SkydiveController::new()),
            event_tx,
            active_turn_cancels: std::sync::Mutex::new(HashMap::new()),
            last_observation_by_session: Arc::new(Mutex::new(HashMap::new())),
            clarifications: Arc::new(Mutex::new(HashMap::new())),
            decision_invocations,
            deterministic_bypasses: Arc::new(AtomicU64::new(0)),
        })
    }

    pub async fn respond_confirmation(
        &self,
        request_id: &str,
        session_id: &str,
        approved: bool,
    ) -> Result<()> {
        self.confirmation_mgr
            .respond_for_session(request_id, Some(session_id), approved)
            .await
    }

    pub async fn set_confirmation_provider(&self, provider: Arc<dyn ConfirmationProvider>) {
        self.registry
            .set_confirmation_provider(Arc::clone(&provider))
            .await;
        self.verified_executor
            .set_confirmation_provider(provider)
            .await;
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<PicoEvent> {
        self.event_tx.subscribe()
    }

    pub async fn current_session_id(&self) -> SessionId {
        *self.session_id.lock().await
    }

    pub async fn reset_session(&self) -> SessionId {
        let mut sid = self.session_id.lock().await;
        *sid = SessionId::new();
        let _ = self
            .event_tx
            .send(PicoEvent::SessionCreated { session_id: *sid });
        info!(session_id = %sid, "Session reset");
        *sid
    }

    /// Returns whether the specified session currently holds an active clarification state.
    pub async fn has_pending_clarification(&self, session_id: SessionId) -> bool {
        let map = self.clarifications.lock().await;
        map.get(&session_id).is_some_and(|st| !st.is_expired())
    }

    /// Returns a snapshot of any active clarification prompt for the specified session.
    pub async fn pending_clarification_view(
        &self,
        session_id: SessionId,
    ) -> Option<pico_core::ClarificationView> {
        let map = self.clarifications.lock().await;
        map.get(&session_id)
            .filter(|st| !st.is_expired())
            .map(|st| pico_core::ClarificationView {
                question: format!("Clarify request: {}", st.original_request),
                candidates: st
                    .options
                    .iter()
                    .map(|c| format!("{}: {}", c.action_name, c.description))
                    .collect(),
            })
    }

    /// Allows tests and diagnostics to inspect or adjust clarification state for a session.
    pub async fn set_session_clarification(
        &self,
        session_id: SessionId,
        state: Option<ClarificationState>,
    ) {
        if let Some(state) = state {
            store_clarification_bounded(&self.clarifications, session_id, state).await;
        } else {
            self.clarifications.lock().await.remove(&session_id);
        }
    }

    /// Processes a turn using the active default runtime session.
    pub async fn process_turn(&self, user_input: &str, speak_response: bool) -> Result<String> {
        let sid = self.current_session_id().await;
        self.process_turn_in_session(sid, user_input, speak_response)
            .await
    }

    /// Processes a turn strictly scoped to a specific `SessionId` without cross-session state leakage.
    pub async fn process_turn_in_session(
        &self,
        sid: SessionId,
        user_input: &str,
        speak_response: bool,
    ) -> Result<String> {
        let turn_cancel = Arc::new(AtomicBool::new(false));
        {
            let mut active = self.active_turn_cancels.lock().map_err(|_| {
                PicoError::Internal("Active-turn registry lock was poisoned".into())
            })?;
            if active.contains_key(&sid) {
                return Err(PicoError::Internal(format!(
                    "A turn is already active for session {}",
                    sid
                )));
            }
            active.insert(sid, turn_cancel.clone());
        }

        let result = self
            .process_turn_inner(sid, user_input, speak_response, turn_cancel.clone())
            .await;
        if let Ok(mut active) = self.active_turn_cancels.lock() {
            if active
                .get(&sid)
                .is_some_and(|current| Arc::ptr_eq(current, &turn_cancel))
            {
                active.remove(&sid);
            }
        }
        result
    }

    async fn process_turn_inner(
        &self,
        sid: SessionId,
        user_input: &str,
        speak_response: bool,
        turn_cancel: Arc<AtomicBool>,
    ) -> Result<String> {
        let t_start = Instant::now();

        info!(session = %sid, text = %user_input, "Processing turn through deterministic-first pipeline");

        let user_msg = Message::new_user(sid, user_input);
        self.memory.save_message(&user_msg).await?;

        // Priority 1 emergency privacy/safety overrides preempt clarifications, LLM inference, and TTS.
        if let Some(em_match) = match_emergency_privacy_command(user_input) {
            self.deterministic_bypasses.fetch_add(1, Ordering::AcqRel);
            let dec = RouterDecision {
                matched: em_match.clone(),
                trace: pico_router::DecisionTrace {
                    priority: em_match.priority,
                    path: ExecutionPath::EmergencyPrivacy,
                    bypass: em_match.bypass,
                    command_kind: "emergency.privacy".to_string(),
                    requires_confirmation: false,
                    latency_us: t_start.elapsed().as_micros() as u64,
                    redacted_summary: "priority=1 route=emergency.privacy".to_string(),
                },
            };
            let reply = self
                .execute_deterministic_command(sid, user_input, &dec, t_start, &turn_cancel)
                .await?;
            return self.finalize_reply(sid, &reply, false).await;
        }

        // 1. Check active session-scoped ClarificationState without wiping on mismatch
        let pending_opt = {
            let mut map = self.clarifications.lock().await;
            map.remove(&sid)
        };

        if let Some(pending_state) = pending_opt {
            match resolve_followup(&pending_state, user_input) {
                ClarificationOutcome::ExecuteAction {
                    action_name,
                    arguments,
                    original_request,
                    selection_method,
                } => {
                    info!(
                        session = %sid,
                        action = %action_name,
                        method = %selection_method,
                        "Resolved pending clarification"
                    );
                    let _ = self.event_tx.send(PicoEvent::ClarificationResolved {
                        session_id: sid,
                        selected_action: Some(action_name.clone()),
                        cancelled: false,
                    });

                    // Record correction against the selected tool when disambiguated
                    if let Some(obs_id) = self
                        .last_observation_by_session
                        .lock()
                        .await
                        .get(&sid)
                        .cloned()
                    {
                        let learning = self.learning.clone();
                        let action = action_name.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            learning.record_correction(&obs_id, &action)
                        })
                        .await;
                    }

                    let ranked_scores: Vec<CandidateScore> = pending_state
                        .options
                        .iter()
                        .map(|o| CandidateScore {
                            action_name: o.action_name.clone(),
                            raw_score: o.probability,
                            probability: o.probability,
                            selection_probability: o.selection_probability,
                            executability_probability: o.probability,
                            intent_match: 1.0,
                            lexical_match: 0.5,
                            semantic_match: 0.5,
                            historical_success_rate: 0.5,
                        })
                        .collect();

                    let (reply, _) = self
                        .execute_verified_tool_call(
                            sid,
                            &original_request,
                            &action_name,
                            arguments,
                            1.0,
                            ranked_scores,
                            t_start,
                            &turn_cancel,
                        )
                        .await?;

                    return self.finalize_reply(sid, &reply, speak_response).await;
                }
                ClarificationOutcome::NeedMoreArguments {
                    updated_state,
                    prompt,
                }
                | ClarificationOutcome::StillPending {
                    updated_state,
                    prompt,
                } => {
                    if updated_state.attempts >= 3 {
                        let abort_msg =
                            "Cancelled clarification after multiple unclear responses.".to_string();
                        let _ = self.event_tx.send(PicoEvent::ClarificationResolved {
                            session_id: sid,
                            selected_action: None,
                            cancelled: true,
                        });
                        return self.finalize_reply(sid, &abort_msg, speak_response).await;
                    }
                    store_clarification_bounded(&self.clarifications, sid, updated_state).await;
                    let _ = self.event_tx.send(PicoEvent::ClarificationRequested {
                        session_id: Some(sid),
                        question: prompt.clone(),
                        candidates: pending_state
                            .options
                            .iter()
                            .map(|o| o.action_name.clone())
                            .collect(),
                    });
                    return self.finalize_reply(sid, &prompt, speak_response).await;
                }
                ClarificationOutcome::Cancelled { message } => {
                    let _ = self.event_tx.send(PicoEvent::ClarificationResolved {
                        session_id: sid,
                        selected_action: None,
                        cancelled: true,
                    });
                    return self.finalize_reply(sid, &message, speak_response).await;
                }
                ClarificationOutcome::Expired {
                    was_followup_reference,
                    message,
                } => {
                    let _ = self.event_tx.send(PicoEvent::ClarificationResolved {
                        session_id: sid,
                        selected_action: None,
                        cancelled: true,
                    });
                    if was_followup_reference {
                        return self.finalize_reply(sid, &message, speak_response).await;
                    }
                }
                ClarificationOutcome::InterruptedByNewCommand => {
                    let _ = self.event_tx.send(PicoEvent::ClarificationResolved {
                        session_id: sid,
                        selected_action: None,
                        cancelled: true,
                    });
                }
            }
        }

        // 2. 3-path production pipeline (Path A: Deterministic Router -> Path B/C: HybridDecisionOrchestrator)
        let sub_queries = split_compound_queries(user_input);
        let total_sub_queries = sub_queries.len();
        let mut step_responses: Vec<String> = Vec::new();
        let mut executed_actions: Vec<(String, serde_json::Value)> = Vec::new();
        let mut all_deterministic = !sub_queries.is_empty();
        let max_cands = self.config.decision.max_candidates.max(1);
        let clarify_ttl = self.config.decision.clarification_timeout_seconds;
        let routing_ctx = RoutingContext {
            privacy_state: Some(self.privacy.current_state()),
            ..Default::default()
        };
        let budget = InferenceBudget {
            confidence_threshold: self.config.decision.confidence_threshold,
            timeout_ms: self
                .config
                .security
                .command_timeout_seconds
                .saturating_mul(1000)
                .max(1000),
            ..Default::default()
        };

        let is_compound = total_sub_queries > 1;
        if is_compound {
            self.skydive.begin_workflow(total_sub_queries);
        }

        for (q_idx, query) in sub_queries.iter().enumerate() {
            if turn_cancel.load(Ordering::Acquire) {
                if is_compound {
                    self.skydive.abort("Turn cancelled by user");
                }
                return Err(PicoError::Cancelled("Turn was cancelled by user".into()));
            }

            if is_compound {
                if self.skydive.should_abort() {
                    step_responses.push("Workflow aborted by steering command.".into());
                    break;
                }
                if self.skydive.is_paused() {
                    step_responses.push("Workflow paused by steering command.".into());
                    break;
                }
                if self.skydive.take_skip_current() {
                    step_responses.push(format!("Skipped step {}: {}", q_idx + 1, query));
                    continue;
                }
                self.skydive.begin_step(q_idx + 1);
            }

            if q_idx >= 5 {
                warn!("Autonomous execution step limit of 5 reached; halting.");
                step_responses.push("Reached maximum autonomous step limit (5).".into());
                break;
            }

            if total_sub_queries > 1 {
                let _ = self.event_tx.send(PicoEvent::StatusUpdate {
                    session_id: Some(sid),
                    status: format!("Step {}/{}: {}", q_idx + 1, total_sub_queries, query),
                });
            }

            if let Some(det) = self
                .deterministic_router
                .route_with_trace(query, &routing_ctx)
            {
                self.deterministic_bypasses.fetch_add(1, Ordering::AcqRel);
                let reply = self
                    .execute_deterministic_command(sid, query, &det, t_start, &turn_cancel)
                    .await?;
                step_responses.push(reply);
                continue;
            }

            all_deterministic = false;

            let _ = self.event_tx.send(PicoEvent::DecisionStarted {
                session_id: Some(sid),
                request: query.to_string(),
                candidate_count: max_cands,
            });

            let cancel_handle = CancellationHandle::new();
            let outcome = tokio::select! {
                res = self.hybrid_orchestrator.route(query, routing_ctx.clone(), budget, cancel_handle.clone()) => res?,
                _ = wait_until_cancelled(turn_cancel.clone()) => {
                    cancel_handle.cancel();
                    if is_compound {
                        self.skydive.abort("Turn cancelled by user");
                    }
                    return Err(PicoError::Cancelled("Turn was cancelled during routing".into()));
                }
            };
            let rich_result = self.decision_provider.take_recent_by_utterance(query);

            match outcome {
                RoutingOutcome::Deterministic { matched, trace } => {
                    let det = RouterDecision {
                        matched,
                        trace: pico_router::DecisionTrace {
                            priority: trace.priority,
                            path: trace.path,
                            bypass: trace.bypass,
                            command_kind: "deterministic".to_string(),
                            requires_confirmation: false,
                            latency_us: trace.latency_ms.saturating_mul(1000),
                            redacted_summary: trace.summary,
                        },
                    };
                    let reply = self
                        .execute_deterministic_command(sid, query, &det, t_start, &turn_cancel)
                        .await?;
                    step_responses.push(reply);
                }
                RoutingOutcome::DecisionModel { output, .. } => {
                    if let Some(action_name) = output.selected_tool_id {
                        let arguments = output.arguments;
                        if executed_actions
                            .iter()
                            .any(|(a, args)| a == &action_name && args == &arguments)
                        {
                            warn!(
                                action = %action_name,
                                args = ?arguments,
                                "Loop detected: repeating identical action with identical arguments"
                            );
                            step_responses.push(format!(
                                "Execution halted: action '{}' was already performed with identical arguments in this turn.",
                                action_name
                            ));
                            break;
                        }
                        executed_actions.push((action_name.clone(), arguments.clone()));

                        let ranked_scores = match rich_result {
                            Some(DecisionResult::ActionSelected { ranked_scores, .. }) => {
                                ranked_scores
                            }
                            _ => vec![CandidateScore {
                                action_name: action_name.clone(),
                                raw_score: output.confidence,
                                probability: output.confidence,
                                selection_probability: output.confidence,
                                executability_probability: output.confidence,
                                intent_match: 1.0,
                                lexical_match: 0.5,
                                semantic_match: 0.5,
                                historical_success_rate: 0.5,
                            }],
                        };

                        let (synthesized, succeeded) = self
                            .execute_verified_tool_call(
                                sid,
                                query,
                                &action_name,
                                arguments,
                                output.confidence,
                                ranked_scores,
                                t_start,
                                &turn_cancel,
                            )
                            .await?;

                        step_responses.push(synthesized);

                        if !succeeded {
                            warn!(
                                "Step failed or failed verification; stopping compound execution."
                            );
                            break;
                        }
                    } else {
                        let direct_text = match rich_result {
                            Some(DecisionResult::DirectConversation { response }) => response,
                            _ => output
                                .arguments
                                .get("direct_response")
                                .and_then(|v| v.as_str())
                                .unwrap_or("How can I assist you?")
                                .to_string(),
                        };
                        let _ = self.event_tx.send(PicoEvent::DecisionSelected {
                            session_id: Some(sid),
                            action: None,
                            confidence: 1.0,
                            latency_ms: t_start.elapsed().as_millis() as u64,
                        });
                        step_responses.push(direct_text);
                    }
                }
                RoutingOutcome::Clarification { clarification, .. } => {
                    if let Some(DecisionResult::ClarificationRequired {
                        kind,
                        prompt,
                        options,
                        top_candidates,
                    }) = rich_result
                    {
                        let _ = self.event_tx.send(PicoEvent::ClarificationRequested {
                            session_id: Some(sid),
                            question: prompt.clone(),
                            candidates: top_candidates
                                .iter()
                                .map(|c| c.action_name.clone())
                                .collect(),
                        });

                        let obs_id = uuid::Uuid::new_v4().to_string();
                        let obs = ObservationRecord {
                            id: obs_id.clone(),
                            timestamp: Utc::now(),
                            request_text: query.to_string(),
                            primary_intent: "ambiguous".to_string(),
                            candidate_names: top_candidates
                                .iter()
                                .map(|c| c.action_name.clone())
                                .collect(),
                            candidate_scores: top_candidates
                                .iter()
                                .map(|c| c.probability)
                                .collect(),
                            selected_action: "clarify".to_string(),
                            confidence: top_candidates
                                .first()
                                .map(|c| c.probability)
                                .unwrap_or(0.0),
                            execution_status: "clarified".to_string(),
                            latency_ms: t_start.elapsed().as_millis() as u64,
                            user_feedback: None,
                            corrected_action: None,
                            quality: LabelQuality::Inferred,
                        };
                        let learning = self.learning.clone();
                        let _ =
                            tokio::task::spawn_blocking(move || learning.record_observation(obs))
                                .await;
                        remember_session_observation(
                            &self.last_observation_by_session,
                            sid,
                            obs_id,
                        )
                        .await;

                        let cstate = ClarificationState::new(
                            sid,
                            query.to_string(),
                            kind,
                            options,
                            clarify_ttl,
                        );
                        store_clarification_bounded(&self.clarifications, sid, cstate).await;
                        step_responses.push(prompt);
                    } else {
                        let _ = self.event_tx.send(PicoEvent::ClarificationRequested {
                            session_id: Some(sid),
                            question: clarification.question.clone(),
                            candidates: clarification.candidate_actions.clone(),
                        });
                        step_responses.push(clarification.question);
                    }
                    break;
                }
                RoutingOutcome::AdvancedReasoning { response, .. } => {
                    step_responses.push(response.summary);
                }
            }
        }

        if is_compound && !self.skydive.is_paused() && !self.skydive.should_abort() {
            self.skydive.finish();
        }

        let final_text = step_responses.join("\n\n");
        let effective_speak = speak_response && !all_deterministic;
        self.finalize_reply(sid, &final_text, effective_speak).await
    }

    async fn execute_deterministic_command(
        &self,
        sid: SessionId,
        query: &str,
        dec: &RouterDecision,
        t_start: Instant,
        turn_cancel: &Arc<AtomicBool>,
    ) -> Result<String> {
        let _ = self.event_tx.send(PicoEvent::DecisionSelected {
            session_id: Some(sid),
            action: Some(dec.trace.command_kind.clone()),
            confidence: 1.0,
            latency_ms: t_start.elapsed().as_millis() as u64,
        });

        match &dec.matched.command {
            DeterministicCommandKind::EmergencyMuteMicrophone => {
                self.privacy.emergency_mute("voice command mute microphone");
                self.voice.interrupt_playback();
                Ok("Microphone muted (emergency privacy override).".into())
            }
            DeterministicCommandKind::EmergencyStopListening => {
                self.privacy.enforce_mic_off()?;
                self.voice.interrupt_playback();
                Ok("Stopped listening and closed microphone capture.".into())
            }
            DeterministicCommandKind::TypeText { text } => {
                if let Ok(info) = self.automation.inspect_focused_control() {
                    if !info.is_editable {
                        return Ok(format!(
                            "Focused control ({}) in {} is not editable; refused to type text.",
                            info.control_role, info.app_name
                        ));
                    }
                }
                match self.automation.type_text_verified(text) {
                    Ok(res) if res.verified => Ok(format!(
                        "Typed {} character(s) into {}.",
                        res.chars_requested, res.target_app
                    )),
                    Ok(res) => Ok(format!(
                        "Dispatched {} character(s) to {} (text readback unavailable).",
                        res.chars_requested, res.target_app
                    )),
                    Err(e) => Ok(format!("Could not type text: {}", e)),
                }
            }
            DeterministicCommandKind::SendEnter => {
                if let Ok(info) = self.automation.inspect_focused_control() {
                    if !info.is_editable {
                        return Ok(format!(
                            "Focused control ({}) in {} is not editable; refused to send Enter.",
                            info.control_role, info.app_name
                        ));
                    }
                }
                match self.automation.type_text_verified("\n") {
                    Ok(res) if res.verified => Ok(format!("Sent Enter to {}.", res.target_app)),
                    Ok(res) => Ok(format!(
                        "Dispatched Enter to {} (readback unavailable).",
                        res.target_app
                    )),
                    Err(e) => Ok(format!("Could not send Enter: {}", e)),
                }
            }
            DeterministicCommandKind::NewLine => {
                if let Ok(info) = self.automation.inspect_focused_control() {
                    if !info.is_editable {
                        return Ok(format!(
                            "Focused control ({}) in {} is not editable; refused to insert newline.",
                            info.control_role, info.app_name
                        ));
                    }
                }
                match self.automation.type_text_verified("\n") {
                    Ok(res) if res.verified => {
                        Ok(format!("Inserted newline in {}.", res.target_app))
                    }
                    Ok(res) => Ok(format!(
                        "Dispatched newline to {} (readback unavailable).",
                        res.target_app
                    )),
                    Err(e) => Ok(format!("Could not insert newline: {}", e)),
                }
            }
            DeterministicCommandKind::SteeringControl { action } => match action {
                SteeringAction::Pause => {
                    self.skydive.pause("user steering pause");
                    Ok("Workflow paused.".into())
                }
                SteeringAction::Resume => {
                    self.skydive.resume();
                    Ok("Workflow resumed.".into())
                }
                SteeringAction::SkipStep => {
                    self.skydive.request_skip_current();
                    Ok("Requested skipping the next workflow step.".into())
                }
                SteeringAction::AbortWorkflow => {
                    self.skydive.abort("user steering abort");
                    Ok("Workflow abort requested.".into())
                }
            },
            DeterministicCommandKind::SearchCurrentPage { query } => {
                match self.automation.search_in_active_page(query) {
                    Ok(res) if res.dispatched => Ok(format!(
                        "Searched for '{}' in {}.",
                        res.query, res.target_app
                    )),
                    Ok(res) => Ok(format!(
                        "Search for '{}' was not dispatched in {}.",
                        res.query, res.target_app
                    )),
                    Err(e) => Ok(format!("In-page search failed: {}", e)),
                }
            }
            DeterministicCommandKind::CopySelection => {
                match self.automation.send_edit_shortcut("copy") {
                    Ok(()) => Ok("Copied selection.".into()),
                    Err(e) => Ok(format!("Copy failed: {}", e)),
                }
            }
            DeterministicCommandKind::CutSelection => {
                match self.automation.send_edit_shortcut("cut") {
                    Ok(()) => Ok("Cut selection.".into()),
                    Err(e) => Ok(format!("Cut failed: {}", e)),
                }
            }
            DeterministicCommandKind::PasteClipboard => {
                match self.automation.send_edit_shortcut("paste") {
                    Ok(()) => Ok("Pasted clipboard contents.".into()),
                    Err(e) => Ok(format!("Paste failed: {}", e)),
                }
            }
            DeterministicCommandKind::SelectAll => {
                match self.automation.send_edit_shortcut("select_all") {
                    Ok(()) => Ok("Selected all content.".into()),
                    Err(e) => Ok(format!("Select all failed: {}", e)),
                }
            }
            DeterministicCommandKind::Undo => match self.automation.send_edit_shortcut("undo") {
                Ok(()) => Ok("Undid last action.".into()),
                Err(e) => Ok(format!("Undo failed: {}", e)),
            },
            DeterministicCommandKind::SwitchApplication { target } => {
                match self.automation.resolve_window(target) {
                    Ok(WindowMatchResolution::Unique(win)) => {
                        match self.automation.focus_window(&win.window_id) {
                            Ok(focused) => Ok(format!(
                                "Switched to {} ({}).",
                                focused.title, focused.process_name
                            )),
                            Err(e) => Ok(format!("Failed to switch to '{}': {}", target, e)),
                        }
                    }
                    Ok(WindowMatchResolution::Ambiguous(wins)) => {
                        let labels: Vec<String> = wins
                            .iter()
                            .take(4)
                            .map(|w| format!("{} ({})", w.title, w.process_name))
                            .collect();
                        Ok(format!(
                            "Multiple windows matched '{}': {}.",
                            target,
                            labels.join(", ")
                        ))
                    }
                    Ok(WindowMatchResolution::NotFound) => {
                        Ok(format!("No open window matched '{}'.", target))
                    }
                    Err(e) => Ok(format!("Window switch failed: {}", e)),
                }
            }
            DeterministicCommandKind::MinimizeActiveWindow => {
                match self.automation.minimize_active_window() {
                    Ok(()) => Ok("Minimized active window.".into()),
                    Err(e) => Ok(format!("Minimize window failed: {}", e)),
                }
            }
            DeterministicCommandKind::MaximizeActiveWindow => {
                match self.automation.maximize_active_window() {
                    Ok(()) => Ok("Maximized active window.".into()),
                    Err(e) => Ok(format!("Maximize window failed: {}", e)),
                }
            }
            DeterministicCommandKind::RestoreActiveWindow => {
                match self.automation.restore_active_window() {
                    Ok(()) => Ok("Restored active window.".into()),
                    Err(e) => Ok(format!("Restore window failed: {}", e)),
                }
            }
            DeterministicCommandKind::CloseActiveWindow => {
                if dec.matched.requires_confirmation {
                    let (msg, _) = self
                        .execute_verified_tool_call(
                            sid,
                            query,
                            "close_application",
                            serde_json::json!({ "name": "active_window" }),
                            1.0,
                            Vec::new(),
                            t_start,
                            turn_cancel,
                        )
                        .await?;
                    Ok(msg)
                } else {
                    match self.automation.close_active_window() {
                        Ok(()) => Ok("Closed active window.".into()),
                        Err(e) => Ok(format!("Close window failed: {}", e)),
                    }
                }
            }
            DeterministicCommandKind::Scroll { direction, lines } => {
                let delta = match direction {
                    ScrollDirection::Down | ScrollDirection::Right => -(*lines as i32),
                    ScrollDirection::Up | ScrollDirection::Left => *lines as i32,
                };
                match self.automation.scroll_active_surface(delta) {
                    Ok(()) => Ok(format!("Scrolled {:?}.", direction)),
                    Err(e) => Ok(format!("Scroll failed: {}", e)),
                }
            }
            DeterministicCommandKind::OpenSettings => {
                let _ = self.event_tx.send(PicoEvent::StatusUpdate {
                    session_id: Some(sid),
                    status: "open_settings".into(),
                });
                Ok("Opened Pico settings.".into())
            }
            DeterministicCommandKind::LaunchApplication { target } => {
                let (msg, _) = self
                    .execute_verified_tool_call(
                        sid,
                        query,
                        "open_application",
                        serde_json::json!({ "application": target }),
                        1.0,
                        Vec::new(),
                        t_start,
                        turn_cancel,
                    )
                    .await?;
                Ok(msg)
            }
            DeterministicCommandKind::MediaControl { action } => {
                let res = match action {
                    MediaAction::VolumeUp => PlatformAudio::get_state().and_then(|st| {
                        let target = st.volume_percent.saturating_add(5).min(100);
                        PlatformAudio::set_volume(target)
                            .map(|updated| format!("Volume set to {}%.", updated.volume_percent))
                    }),
                    MediaAction::VolumeDown => PlatformAudio::get_state().and_then(|st| {
                        let target = st.volume_percent.saturating_sub(5);
                        PlatformAudio::set_volume(target)
                            .map(|updated| format!("Volume set to {}%.", updated.volume_percent))
                    }),
                    MediaAction::MuteToggle => PlatformAudio::toggle_mute().map(|updated| {
                        if updated.muted {
                            "Audio muted.".into()
                        } else {
                            "Audio unmuted.".into()
                        }
                    }),
                    MediaAction::PlayPause => {
                        PlatformMedia::toggle_play_pause().map(|_| "Toggled media playback.".into())
                    }
                    MediaAction::Next => {
                        PlatformMedia::next_track().map(|_| "Skipped to next track.".into())
                    }
                    MediaAction::Previous => PlatformMedia::previous_track()
                        .map(|_| "Returned to previous track.".into()),
                    MediaAction::Stop => {
                        if PlatformMedia::current_track().is_some_and(|t| t.is_playing) {
                            PlatformMedia::toggle_play_pause()
                                .map(|_| "Paused active media playback.".into())
                        } else {
                            Ok("No active media playback to stop.".into())
                        }
                    }
                };
                match res {
                    Ok(msg) => Ok(msg),
                    Err(e) => Ok(format!("Media control failed: {}", e)),
                }
            }
            DeterministicCommandKind::Custom {
                action_id,
                arguments,
            } => {
                if action_id == "browser.extract_page_content" {
                    return match self.automation.extract_active_page_content() {
                        Ok(page) => Ok(format!(
                            "Extracted {} characters from {} ({}): {}",
                            page.content.chars().count(),
                            page.target_app,
                            page.source,
                            page.content.chars().take(400).collect::<String>()
                        )),
                        Err(e) => Ok(format!("Could not extract active page content: {}", e)),
                    };
                }
                let mapped_tool = match action_id.as_str() {
                    "display.brightness_up" | "display.brightness_down" => "display.set_brightness",
                    other => other,
                };
                let args = if mapped_tool == "display.set_brightness" {
                    let delta = arguments
                        .get("delta")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(10);
                    let cur = pico_platform::PlatformDisplay::get_brightness().unwrap_or(50) as i64;
                    serde_json::json!({ "level": (cur + delta).clamp(0, 100) })
                } else {
                    arguments.clone()
                };
                let (msg, _) = self
                    .execute_verified_tool_call(
                        sid,
                        query,
                        mapped_tool,
                        args,
                        1.0,
                        Vec::new(),
                        t_start,
                        turn_cancel,
                    )
                    .await?;
                Ok(msg)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_verified_tool_call(
        &self,
        sid: SessionId,
        request_text: &str,
        action_name: &str,
        arguments: serde_json::Value,
        confidence: f32,
        ranked_scores: Vec<CandidateScore>,
        t_start: Instant,
        turn_cancel: &Arc<AtomicBool>,
    ) -> Result<(String, bool)> {
        let Ok(tool_id) = ToolId::new(action_name) else {
            return Ok((
                ResponseSynthesizer::format_failure(action_name, "Tool identifier is invalid."),
                false,
            ));
        };
        let Some(verified_tool) = self.verified_executor.get(&tool_id) else {
            return Ok((
                ResponseSynthesizer::format_failure(
                    action_name,
                    "Tool is not registered in this runtime.",
                ),
                false,
            ));
        };
        let schema = verified_tool.descriptor().input_schema.clone();
        if let Some(req_arr) = schema.get("required").and_then(|r| r.as_array()) {
            let missing: Vec<String> = req_arr
                .iter()
                .filter_map(|v| v.as_str())
                .filter(|k| !arguments.as_object().is_some_and(|m| m.contains_key(*k)))
                .map(String::from)
                .collect();
            if !missing.is_empty() {
                return Ok((
                    ResponseSynthesizer::format_missing_args_prompt(action_name, &missing),
                    false,
                ));
            }
        }

        let _ = self.event_tx.send(PicoEvent::CandidatesRanked {
            session_id: Some(sid),
            candidates: ranked_scores.clone(),
        });

        let _ = self.event_tx.send(PicoEvent::DecisionSelected {
            session_id: Some(sid),
            action: Some(action_name.to_string()),
            confidence,
            latency_ms: t_start.elapsed().as_millis() as u64,
        });

        if turn_cancel.load(Ordering::Acquire) {
            return Err(PicoError::Cancelled("Turn was cancelled by user".into()));
        }

        let call_id = uuid::Uuid::new_v4().to_string();
        let tool_call = ToolCall {
            id: call_id.clone(),
            name: action_name.to_string(),
            arguments: arguments.clone(),
            reason: None,
        };

        let _ = self.event_tx.send(PicoEvent::ToolCallRequested {
            session_id: Some(sid),
            call: tool_call,
        });
        let _ = self.event_tx.send(PicoEvent::ToolExecutionStarted {
            session_id: Some(sid),
            call_id: call_id.clone(),
            tool: action_name.to_string(),
        });

        let session_key = sid.to_string();
        let cancel_handle = CancellationHandle::new();
        let exec_ctx = ExecutionContext {
            idempotency_key: IdempotencyKey::new(&call_id)?,
            timeout_ms: self
                .config
                .security
                .command_timeout_seconds
                .saturating_mul(1000)
                .max(1000),
            cancel: cancel_handle.clone(),
            grant: PermissionGrant {
                max_tier: PermissionTier::Restricted,
                granted_capabilities: HashSet::new(),
                user_confirmed: true,
                privacy_muted: self.privacy.current_state() == PrivacyState::EmergencyMuted,
            },
        };
        let step_started = Instant::now();
        let exec_res = tokio::select! {
            result = self.verified_executor.execute_step_in_session(Some(&session_key), &tool_id, arguments.clone(), &exec_ctx) => result,
            _ = wait_until_cancelled(turn_cancel.clone()) => {
                cancel_handle.cancel();
                return Err(PicoError::Cancelled("Tool execution was cancelled by user".into()));
            }
        };

        let result = match exec_res {
            Ok((content, receipt)) => ToolResult {
                call_id: call_id.clone(),
                name: action_name.to_string(),
                content,
                error: None,
                success: receipt.status == pico_core::tool_lifecycle::ReceiptStatus::Succeeded,
                execution_duration_ms: receipt.duration_ms,
            },
            Err(structured) => ToolResult {
                call_id: call_id.clone(),
                name: action_name.to_string(),
                content: serde_json::json!({
                    "error": structured.message,
                    "code": structured.code,
                    "suggested_action": structured.recovery.suggested_action,
                }),
                error: Some(structured.message),
                success: false,
                execution_duration_ms: step_started.elapsed().as_millis() as u64,
            },
        };

        let _ = self.event_tx.send(PicoEvent::ToolExecutionFinished {
            session_id: Some(sid),
            result: result.clone(),
        });

        let verification = crate::verification::ObjectiveVerifier::verify_execution(
            action_name,
            &arguments,
            &result,
        )
        .await;

        let _ = self
            .event_tx
            .send(PicoEvent::ObjectiveVerificationCompleted {
                session_id: Some(sid),
                tool: action_name.to_string(),
                verified: verification.verified,
                evidence: verification.evidence.clone(),
            });

        if !verification.verified {
            warn!(
                action = %action_name,
                evidence = %verification.evidence,
                "Independent objective verification failed"
            );
        }

        let tool_msg = Message::new_tool_result(sid, &result);
        self.memory.save_message(&tool_msg).await?;

        let all_ok = result.success && verification.verified;
        let synthesized = if !result.success {
            let err_msg = result
                .error
                .as_deref()
                .or_else(|| result.content.get("error").and_then(|e| e.as_str()))
                .unwrap_or("Execution failed");
            ResponseSynthesizer::format_failure(action_name, err_msg)
        } else if !verification.verified {
            ResponseSynthesizer::format_failure(action_name, &verification.evidence)
        } else {
            ResponseSynthesizer::format_tool_result(action_name, &arguments, &result.content)
        };

        let obs_id = uuid::Uuid::new_v4().to_string();
        let obs = ObservationRecord {
            id: obs_id.clone(),
            timestamp: Utc::now(),
            request_text: request_text.to_string(),
            primary_intent: action_name.to_string(),
            candidate_names: ranked_scores
                .iter()
                .map(|c| c.action_name.clone())
                .collect(),
            candidate_scores: ranked_scores.iter().map(|c| c.probability).collect(),
            selected_action: action_name.to_string(),
            confidence,
            execution_status: if all_ok {
                "success".into()
            } else {
                "failure".into()
            },
            latency_ms: t_start.elapsed().as_millis() as u64,
            user_feedback: None,
            corrected_action: None,
            quality: if all_ok {
                LabelQuality::ExecutionOutcome
            } else {
                LabelQuality::Inferred
            },
        };
        let learning = self.learning.clone();
        let _ = tokio::task::spawn_blocking(move || learning.record_observation(obs)).await;
        remember_session_observation(&self.last_observation_by_session, sid, obs_id.clone()).await;

        let _ = self.event_tx.send(PicoEvent::ExperienceObserved {
            session_id: Some(sid),
            observation_id: obs_id,
            action: action_name.to_string(),
            success: all_ok,
        });

        Ok((synthesized, all_ok))
    }

    async fn finalize_reply(
        &self,
        sid: SessionId,
        reply: &str,
        speak_response: bool,
    ) -> Result<String> {
        let asst_msg = Message::new_assistant(sid, reply, None);
        self.memory.save_message(&asst_msg).await?;

        if speak_response && !reply.is_empty() {
            if let Err(e) = self.voice.speak_in_session(Some(sid), reply).await {
                warn!(error = %e, "Voice synthesis skipped or failed");
            }
        }

        Ok(reply.to_string())
    }

    pub async fn provide_feedback(&self, feedback: i32) -> Result<()> {
        let sid = self.current_session_id().await;
        let obs_id = self
            .last_observation_by_session
            .lock()
            .await
            .get(&sid)
            .cloned();
        if let Some(obs_id) = obs_id {
            let learning = self.learning.clone();
            tokio::task::spawn_blocking(move || learning.record_feedback(&obs_id, feedback))
                .await
                .map_err(|e| PicoError::Internal(format!("Feedback worker failed: {}", e)))??;
            info!(feedback, session = %sid, "Recorded feedback for turn");
            Ok(())
        } else {
            Err(PicoError::NotFound(
                "No recent observation found for the active session".into(),
            ))
        }
    }

    pub async fn provide_correction(&self, target_action: &str) -> Result<()> {
        let sid = self.current_session_id().await;
        let obs_id = self
            .last_observation_by_session
            .lock()
            .await
            .get(&sid)
            .cloned();
        if let Some(obs_id) = obs_id {
            let learning = self.learning.clone();
            let target_action = target_action.to_string();
            let target_action_log = target_action.clone();
            tokio::task::spawn_blocking(move || {
                learning.record_correction(&obs_id, &target_action)
            })
            .await
            .map_err(|e| PicoError::Internal(format!("Correction worker failed: {}", e)))??;
            info!(target_action = %target_action_log, session = %sid, "Recorded user correction");
            Ok(())
        } else {
            Err(PicoError::NotFound(
                "No recent observation found for the active session".into(),
            ))
        }
    }

    pub async fn trigger_training(&self) -> Result<Option<(String, EvaluationMetrics)>> {
        let curr_weights = self.decision.current_weights();
        let learning = self.learning.clone();
        let obs_count =
            tokio::task::spawn_blocking(move || learning.store().count_observations().unwrap_or(0))
                .await
                .map_err(|e| {
                    PicoError::Internal(format!("Training observation-count worker failed: {}", e))
                })?;

        let _ = self.event_tx.send(PicoEvent::ModelTrainingStarted {
            version: "candidate".to_string(),
            eligible_observations: obs_count,
        });

        let learning = self.learning.clone();
        let res = tokio::task::spawn_blocking(move || learning.train_and_evaluate(&curr_weights))
            .await
            .map_err(|e| PicoError::Internal(format!("Training worker failed: {}", e)))??;
        if let Some((new_weights, version, metrics)) = res {
            self.decision.update_weights(new_weights, version.clone());
            let _ = self.event_tx.send(PicoEvent::ModelTrainingCompleted {
                version: version.clone(),
                top1_accuracy: metrics.top1_accuracy,
                top3_accuracy: metrics.top3_recall,
                promoted: metrics.passed_promotion,
            });
            Ok(Some((version, metrics)))
        } else {
            Ok(None)
        }
    }

    pub async fn rollback_model(&self, target_version: Option<&str>) -> Result<ModelCheckpoint> {
        let learning = self.learning.clone();
        let target_version = target_version.map(str::to_string);
        let cp = tokio::task::spawn_blocking(move || learning.rollback(target_version.as_deref()))
            .await
            .map_err(|e| PicoError::Internal(format!("Model rollback worker failed: {}", e)))??;
        self.decision
            .update_weights(cp.weights.clone(), cp.version.clone());
        let _ = self.event_tx.send(PicoEvent::ModelRollbackOccurred {
            target_version: cp.version.clone(),
        });
        Ok(cp)
    }

    /// Cancels every currently active session turn. Each turn owns an independent token,
    /// so starting a new session cannot clear or replace another session's cancellation state.
    pub fn cancel(&self) {
        if let Ok(active) = self.active_turn_cancels.lock() {
            for token in active.values() {
                token.store(true, Ordering::Release);
            }
        }
        self.voice.interrupt_playback();
        info!("PicoRuntime active turns cancelled");
    }

    /// Cancels only the specified session's active turn and pending confirmation.
    pub async fn cancel_session(&self, session_id: &str) -> Result<()> {
        let parsed = uuid::Uuid::parse_str(session_id)
            .map(SessionId)
            .map_err(|_| PicoError::Security("Invalid session identifier".into()))?;
        if let Ok(active) = self.active_turn_cancels.lock() {
            if let Some(token) = active.get(&parsed) {
                token.store(true, Ordering::Release);
            }
        }
        self.confirmation_mgr.cancel_session(session_id).await;
        self.voice.interrupt_playback_in_session(Some(parsed));
        info!(session_id, "PicoRuntime session turn cancelled");
        Ok(())
    }

    /// Gracefully shuts down active turns, voice listener workers, playback, and pending session
    /// clarifications. Callers hosting an external `IpcServerHandle` must stop/drop that handle separately.
    pub async fn shutdown(&self) {
        self.cancel();
        self.voice.shutdown();
        self.clarifications.lock().await.clear();
        let _ = self.event_tx.send(PicoEvent::StatusUpdate {
            session_id: None,
            status: "Runtime shutting down".into(),
        });
        info!("PicoRuntime shut down cleanly");
    }

    pub fn voice(&self) -> &Arc<VoicePipeline> {
        &self.voice
    }

    pub fn skydive(&self) -> &Arc<SkydiveController> {
        &self.skydive
    }

    pub fn memory(&self) -> &Arc<MemoryManager> {
        &self.memory
    }

    pub fn registry(&self) -> &Arc<ToolRegistry> {
        &self.registry
    }

    pub fn decision(&self) -> &Arc<DecisionEngine> {
        &self.decision
    }

    pub fn learning(&self) -> &Arc<LearningManager> {
        &self.learning
    }

    pub fn config(&self) -> &PicoConfig {
        &self.config
    }

    pub fn privacy(&self) -> &Arc<PrivacySupervisor> {
        &self.privacy
    }

    pub fn verified_executor(&self) -> &Arc<VerifiedToolExecutor> {
        &self.verified_executor
    }

    pub fn hybrid_orchestrator(&self) -> &Arc<HybridDecisionOrchestrator> {
        &self.hybrid_orchestrator
    }

    pub fn deterministic_router(&self) -> &PicoDeterministicRouter {
        &self.deterministic_router
    }

    pub fn decision_model_invocations(&self) -> u64 {
        self.decision_invocations.load(Ordering::Acquire)
    }

    pub fn deterministic_bypass_count(&self) -> u64 {
        self.deterministic_bypasses.load(Ordering::Acquire)
    }
}

/// Remembers the latest learning observation independently for each conversation session.
/// The bounded map prevents abandoned session IDs from growing without limit.
async fn remember_session_observation(
    observations: &Arc<Mutex<HashMap<SessionId, String>>>,
    sid: SessionId,
    observation_id: String,
) {
    const MAX_TRACKED_SESSIONS: usize = 256;
    let mut map = observations.lock().await;
    if map.len() >= MAX_TRACKED_SESSIONS && !map.contains_key(&sid) {
        if let Some(oldest_key) = map.keys().next().copied() {
            map.remove(&oldest_key);
        }
    }
    map.insert(sid, observation_id);
}

async fn wait_until_cancelled(token: Arc<AtomicBool>) {
    while !token.load(Ordering::Acquire) {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

/// Splits compound multi-step commands into sequenced independent queries.
fn split_compound_queries(input: &str) -> Vec<String> {
    let delimiters = [" and then ", " then ", "; ", " && "];
    let lower = input.to_lowercase();
    let mut matched_delim = None;
    for delim in delimiters {
        if lower.contains(delim) {
            matched_delim = Some(delim);
            break;
        }
    }

    if let Some(delim) = matched_delim {
        let mut parts = Vec::new();
        let mut cur = input;
        while let Some(pos) = cur.to_lowercase().find(delim) {
            let left = cur[..pos].trim();
            if !left.is_empty() {
                parts.push(left.to_string());
            }
            cur = &cur[pos + delim.len()..];
        }
        let rest = cur.trim();
        if !rest.is_empty() {
            parts.push(rest.to_string());
        }
        parts
    } else {
        vec![input.trim().to_string()]
    }
}

#[cfg(test)]
mod session_turn_state_tests {
    use super::*;

    #[tokio::test]
    async fn clarification_store_prunes_expired_entries_and_caps_session_growth() {
        let store = Arc::new(Mutex::new(HashMap::new()));
        let oldest_id = SessionId::new();
        let mut oldest = ClarificationState::new(
            oldest_id,
            "old request",
            pico_core::session::ClarificationKind::CandidateChoice,
            Vec::new(),
            3600,
        );
        oldest.created_at = Utc::now() - chrono::Duration::seconds(30);
        store_clarification_bounded(&store, oldest_id, oldest).await;

        let expired_id = SessionId::new();
        let mut expired = ClarificationState::new(
            expired_id,
            "expired request",
            pico_core::session::ClarificationKind::CandidateChoice,
            Vec::new(),
            3600,
        );
        expired.expires_at = Utc::now() - chrono::Duration::seconds(1);
        store.lock().await.insert(expired_id, expired);

        for _ in 0..MAX_PENDING_CLARIFICATIONS {
            let session_id = SessionId::new();
            let state = ClarificationState::new(
                session_id,
                "pending request",
                pico_core::session::ClarificationKind::CandidateChoice,
                Vec::new(),
                3600,
            );
            store_clarification_bounded(&store, session_id, state).await;
        }

        let guard = store.lock().await;
        assert_eq!(guard.len(), MAX_PENDING_CLARIFICATIONS);
        assert!(!guard.contains_key(&oldest_id));
        assert!(!guard.contains_key(&expired_id));
    }

    #[tokio::test]
    async fn learning_observations_are_isolated_by_session() {
        let store = Arc::new(Mutex::new(HashMap::new()));
        let session_a = SessionId::new();
        let session_b = SessionId::new();

        remember_session_observation(&store, session_a, "observation-a".into()).await;
        remember_session_observation(&store, session_b, "observation-b".into()).await;

        let guard = store.lock().await;
        assert_eq!(
            guard.get(&session_a).map(String::as_str),
            Some("observation-a")
        );
        assert_eq!(
            guard.get(&session_b).map(String::as_str),
            Some("observation-b")
        );
    }

    #[tokio::test]
    async fn cancellation_waiter_observes_only_its_own_token() {
        let token_a = Arc::new(AtomicBool::new(false));
        let token_b = Arc::new(AtomicBool::new(false));
        let waiter_a = tokio::spawn(wait_until_cancelled(token_a.clone()));
        let waiter_b = tokio::spawn(wait_until_cancelled(token_b.clone()));

        token_a.store(true, Ordering::Release);
        tokio::time::timeout(std::time::Duration::from_secs(1), waiter_a)
            .await
            .expect("session A cancellation timed out")
            .unwrap();
        assert!(!token_b.load(Ordering::Acquire));

        token_b.store(true, Ordering::Release);
        tokio::time::timeout(std::time::Duration::from_secs(1), waiter_b)
            .await
            .expect("session B cancellation timed out")
            .unwrap();
    }
}

#[cfg(test)]
mod host_platform_ingestion_tests {
    use super::*;

    #[test]
    fn host_index_tags_every_tool_as_exactly_one_platform() {
        assert_eq!(
            tool_os_for_host("set_master_volume", "windows").unwrap(),
            "windows"
        );
        assert_eq!(
            tool_os_for_host("windows.filesystem.list_directory", "windows").unwrap(),
            "windows"
        );
        assert_eq!(
            tool_os_for_host("linux.filesystem.list_directory", "linux").unwrap(),
            "linux"
        );
    }

    #[test]
    fn foreign_platform_tools_are_rejected_before_indexing() {
        assert!(tool_os_for_host("linux.filesystem.list_directory", "windows").is_err());
        assert!(tool_os_for_host("windows.filesystem.list_directory", "linux").is_err());
    }

    #[test]
    fn decision_provider_matches_utterance_with_context_markers() {
        let decision = Arc::new(DecisionEngine::new(
            pico_core::config::DecisionConfig::default(),
        ));
        let provider = DecisionEngineProvider::new(decision, Arc::new(AtomicU64::new(0)));
        provider.record_result(
            "close that window [context_app=Firefox] [context_file=notes.txt]".into(),
            DecisionResult::DirectConversation {
                response: "matched".into(),
            },
        );
        let found = provider.take_recent_by_utterance("close that window");
        assert!(matches!(
            found,
            Some(DecisionResult::DirectConversation { response }) if response == "matched"
        ));
    }
}

#[cfg(test)]
mod milestone2_orchestration_tests {
    use super::*;

    fn test_runtime() -> PicoRuntime {
        let mut config = PicoConfig::default();
        config.voice.wake_word.enabled = false;
        config.voice.stt_engine = "mock".into();
        config.voice.tts_engine = "mock".into();
        config.security.audit_log_path = std::path::PathBuf::new();
        config.memory.database_path = std::env::temp_dir().join(format!(
            "pico_m2_mem_{}.sqlite",
            uuid::Uuid::new_v4().simple()
        ));
        config.learning.database_path = std::env::temp_dir().join(format!(
            "pico_m2_learn_{}.sqlite",
            uuid::Uuid::new_v4().simple()
        ));
        PicoRuntime::new(config).expect("Runtime initialization failed")
    }

    #[tokio::test]
    async fn deterministic_commands_bypass_hybrid_orchestrator_and_tts_init() {
        let rt = test_runtime();
        assert!(!rt.voice().is_tts_initialized());
        assert_eq!(rt.decision_model_invocations(), 0);
        assert_eq!(rt.deterministic_bypass_count(), 0);

        // Priority 1 emergency privacy command: must bypass DecisionEngine/HybridOrchestrator and TTS.
        rt.privacy().trigger_hotkey_listen().unwrap();
        let mute_reply = rt.process_turn("mute microphone", true).await.unwrap();
        assert!(mute_reply.to_lowercase().contains("muted"));
        assert_eq!(rt.privacy().current_state(), PrivacyState::EmergencyMuted);
        assert_eq!(rt.decision_model_invocations(), 0);
        assert_eq!(rt.deterministic_bypass_count(), 1);
        assert!(!rt.voice().is_tts_initialized());

        // Priority 2 deterministic command (`open settings`): also bypasses model and TTS init.
        let settings_reply = rt.process_turn("open settings", true).await.unwrap();
        assert!(settings_reply.to_lowercase().contains("settings"));
        assert_eq!(rt.decision_model_invocations(), 0);
        assert_eq!(rt.deterministic_bypass_count(), 2);
        assert!(!rt.voice().is_tts_initialized());

        // Clear emergency mute before invoking non-deterministic tool path.
        rt.privacy().clear_emergency_mute().unwrap();

        // Non-deterministic turn (`Calculate 6 * 7`) routes through HybridDecisionOrchestrator + VerifiedToolExecutor.
        let calc_reply = rt.process_turn("Calculate 6 * 7", false).await.unwrap();
        assert!(calc_reply.contains("42"));
        assert_eq!(rt.decision_model_invocations(), 1);
        assert_eq!(rt.deterministic_bypass_count(), 2);
    }

    #[tokio::test]
    async fn verified_executor_enforces_privacy_mute_and_schema_in_production_turns() {
        let rt = test_runtime();
        assert!(rt.verified_executor().len() >= 20);

        // Emergency mute blocks tool execution through VerifiedToolExecutor PermissionGrant.
        rt.privacy().emergency_mute("test lock");
        let muted_reply = rt.process_turn("Calculate 9 + 1", false).await.unwrap();
        assert!(
            muted_reply.to_lowercase().contains("privacy mute")
                || muted_reply.to_lowercase().contains("failed")
                || muted_reply.to_lowercase().contains("could not"),
            "EmergencyMuted must block tool execution via VerifiedToolExecutor, got: {}",
            muted_reply
        );

        // Clear emergency mute and verify normal execution succeeds through VerifiedToolExecutor.
        rt.privacy().clear_emergency_mute().unwrap();
        let ok_reply = rt.process_turn("Calculate 9 + 1", false).await.unwrap();
        assert!(ok_reply.contains("10"), "Expected 10, got: {}", ok_reply);
    }
}
