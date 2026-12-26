use crate::provider::AdvancedReasoningProvider;
use pico_core::error::{PicoError, Result};
use pico_core::routing::{
    validate_decision_output_schema, CancellationHandle, ClarificationResponse,
    DecisionModelOutput, DecisionModelProvider, DecisionModelRequest, DeterministicBypassFlags,
    ExecutionPath, FallbackPolicy, InferenceBudget, ReasoningEscalationRequest, RoutePriority,
    RouteTrace, RoutingContext, RoutingOutcome,
};
use pico_core::tool_lifecycle::{validate_json_schema, ToolDescriptor};
use pico_router::PicoDeterministicRouter;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Bounded, TTL-expiring session context for pronoun/reference resolution without secret leakage.
#[derive(Debug)]
pub struct SessionContextResolver {
    ttl_ms: i64,
    last_target_app: Mutex<Option<(String, i64)>>,
    last_target_file: Mutex<Option<(String, i64)>>,
}

impl SessionContextResolver {
    pub fn new(ttl_secs: u64) -> Self {
        Self {
            ttl_ms: (ttl_secs.max(10) as i64) * 1000,
            last_target_app: Mutex::new(None),
            last_target_file: Mutex::new(None),
        }
    }

    pub fn record_app(&self, app_name: impl Into<String>, now_ms: i64) {
        let mut g = self.last_target_app.lock().expect("app ctx poisoned");
        *g = Some((app_name.into(), now_ms));
    }

    pub fn record_file(&self, file_name: impl Into<String>, now_ms: i64) {
        let mut g = self.last_target_file.lock().expect("file ctx poisoned");
        *g = Some((file_name.into(), now_ms));
    }

    /// Resolves common contextual references (`that window`, `this file`) within TTL.
    pub fn resolve_references(&self, utterance: &str, now_ms: i64) -> String {
        let mut resolved = utterance.to_string();
        let lower = utterance.to_lowercase();
        if lower.contains("that window") || lower.contains("that app") {
            let g = self.last_target_app.lock().expect("app ctx poisoned");
            if let Some((ref app, ts)) = *g {
                if now_ms.saturating_sub(ts) <= self.ttl_ms {
                    resolved = format!("{} [context_app={}]", resolved, app);
                }
            }
        }
        if lower.contains("this file") || lower.contains("that file") {
            let g = self.last_target_file.lock().expect("file ctx poisoned");
            if let Some((ref file, ts)) = *g {
                if now_ms.saturating_sub(ts) <= self.ttl_ms {
                    resolved = format!("{} [context_file={}]", resolved, file);
                }
            }
        }
        resolved
    }
}

type DecisionCacheMap = (
    VecDeque<String>,
    HashMap<String, (DecisionModelOutput, i64)>,
);

/// Bounded LRU/TTL cache for repeated non-mutating decision classifications.
#[derive(Debug)]
pub struct DecisionCache {
    max_entries: usize,
    ttl_ms: i64,
    inner: Mutex<DecisionCacheMap>,
}

impl DecisionCache {
    pub fn new(max_entries: usize, ttl_secs: u64) -> Self {
        Self {
            max_entries: max_entries.max(8),
            ttl_ms: (ttl_secs.max(5) as i64) * 1000,
            inner: Mutex::new((VecDeque::new(), HashMap::new())),
        }
    }

    pub fn get(&self, key: &str, now_ms: i64) -> Option<DecisionModelOutput> {
        let mut g = self.inner.lock().expect("cache lock poisoned");
        if let Some((out, ts)) = g.1.get(key).cloned() {
            if now_ms.saturating_sub(ts) <= self.ttl_ms {
                if let Some(pos) = g.0.iter().position(|k| k == key) {
                    g.0.remove(pos);
                }
                g.0.push_back(key.to_string());
                return Some(out);
            }
            g.1.remove(key);
            if let Some(pos) = g.0.iter().position(|k| k == key) {
                g.0.remove(pos);
            }
        }
        None
    }

    pub fn remove(&self, key: &str) {
        let mut g = self.inner.lock().expect("cache lock poisoned");
        g.1.remove(key);
        if let Some(pos) = g.0.iter().position(|k| k == key) {
            g.0.remove(pos);
        }
    }

    pub fn insert(&self, key: String, output: DecisionModelOutput, now_ms: i64) {
        let mut g = self.inner.lock().expect("cache lock poisoned");
        if let Some(pos) = g.0.iter().position(|k| k == &key) {
            g.0.remove(pos);
        } else if g.0.len() >= self.max_entries {
            if let Some(oldest) = g.0.pop_front() {
                g.1.remove(&oldest);
            }
        }
        g.0.push_back(key.clone());
        g.1.insert(key, (output, now_ms));
    }
}

/// Validates decision-model output strictly against registered tool schemas (never trusts hallucinated tools).
pub fn validate_output_against_tools(
    output: &DecisionModelOutput,
    registered_tools: &HashMap<String, ToolDescriptor>,
    confidence_threshold: f32,
) -> Result<()> {
    let raw = serde_json::to_value(output)?;
    validate_decision_output_schema(&raw, confidence_threshold)?;

    if let Some(ref tool_id) = output.selected_tool_id {
        let desc = registered_tools.get(tool_id).ok_or_else(|| {
            PicoError::Security(format!(
                "Decision model proposed unknown/unregistered tool '{}'",
                tool_id
            ))
        })?;
        if !output.requires_clarification && !output.escalate_to_reasoning {
            validate_json_schema(&desc.input_schema, &output.arguments)?;
        }
    }
    Ok(())
}

/// Complete 6-priority hybrid orchestrator: deterministic first, decision model with fallback,
/// escalation for complex workflows, and explicit clarification when ambiguous.
pub struct HybridDecisionOrchestrator {
    deterministic: PicoDeterministicRouter,
    providers: HashMap<String, Arc<dyn DecisionModelProvider>>,
    fallback_policy: FallbackPolicy,
    reasoning_provider: Option<Arc<dyn AdvancedReasoningProvider>>,
    registered_tools: HashMap<String, ToolDescriptor>,
    context_resolver: SessionContextResolver,
    cache: DecisionCache,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrchestratorSummary {
    pub deterministic_first: bool,
    pub registered_tool_count: usize,
    pub primary_provider: String,
    pub fallback_count: usize,
}

impl HybridDecisionOrchestrator {
    pub fn new(deterministic: PicoDeterministicRouter, fallback_policy: FallbackPolicy) -> Self {
        Self {
            deterministic,
            providers: HashMap::new(),
            fallback_policy,
            reasoning_provider: None,
            registered_tools: HashMap::new(),
            context_resolver: SessionContextResolver::new(300),
            cache: DecisionCache::new(128, 60),
        }
    }

    pub fn register_provider(&mut self, provider: Arc<dyn DecisionModelProvider>) {
        let id = provider.capabilities().provider_id;
        self.providers.insert(id, provider);
    }

    pub fn set_reasoning_provider(&mut self, provider: Arc<dyn AdvancedReasoningProvider>) {
        self.reasoning_provider = Some(provider);
    }

    pub fn register_tool(&mut self, descriptor: ToolDescriptor) {
        self.registered_tools
            .insert(descriptor.id.as_str().to_string(), descriptor);
    }

    pub fn context_resolver(&self) -> &SessionContextResolver {
        &self.context_resolver
    }

    pub fn summary(&self) -> OrchestratorSummary {
        OrchestratorSummary {
            deterministic_first: true,
            registered_tool_count: self.registered_tools.len(),
            primary_provider: self.fallback_policy.primary_provider_id.clone(),
            fallback_count: self.fallback_policy.fallback_provider_ids.len(),
        }
    }

    /// Routes a user utterance through Priorities 1–6.
    pub async fn route(
        &self,
        utterance: &str,
        context: RoutingContext,
        budget: InferenceBudget,
        cancel: CancellationHandle,
    ) -> Result<RoutingOutcome> {
        let started = Instant::now();

        // Priorities 1–3: Deterministic router preempts all LLM/index/TTS initialization.
        if let Some(det) = self.deterministic.route_with_trace(utterance, &context) {
            return Ok(RoutingOutcome::Deterministic {
                matched: det.matched,
                trace: det.trace.to_route_trace(),
            });
        }

        if cancel.is_cancelled() {
            return Err(PicoError::Cancelled(
                "Routing cancelled before decision model".into(),
            ));
        }

        let now_ms = chrono::Utc::now().timestamp_millis();
        let resolved_utterance = self.context_resolver.resolve_references(utterance, now_ms);
        let candidate_ids: Vec<String> = self.registered_tools.keys().cloned().collect();

        // Priority 4: Check bounded decision cache or invoke primary + fallback providers.
        let mut provider_chain =
            Vec::with_capacity(1 + self.fallback_policy.fallback_provider_ids.len());
        provider_chain.push(self.fallback_policy.primary_provider_id.clone());
        provider_chain.extend(self.fallback_policy.fallback_provider_ids.clone());

        let mut chosen_provider_id: Option<String> = None;
        let mut decision_opt: Option<DecisionModelOutput> = None;
        let mut last_err: Option<PicoError> = None;

        if let Some(cached) = self.cache.get(&resolved_utterance, now_ms) {
            if validate_output_against_tools(
                &cached,
                &self.registered_tools,
                budget.confidence_threshold,
            )
            .is_ok()
            {
                chosen_provider_id = Some("decision-cache".into());
                decision_opt = Some(cached);
            } else {
                // Evict stale entry when tool catalog or confidence threshold changes.
                self.cache.remove(&resolved_utterance);
            }
        }
        if decision_opt.is_none() {
            for pid in provider_chain {
                if cancel.is_cancelled() {
                    return Err(PicoError::Cancelled(
                        "Routing cancelled during fallback".into(),
                    ));
                }
                let Some(provider) = self.providers.get(&pid) else {
                    continue;
                };
                let req = DecisionModelRequest {
                    request_id: uuid::Uuid::new_v4().to_string(),
                    utterance: resolved_utterance.clone(),
                    candidate_tool_ids: candidate_ids.clone(),
                    context: context.clone(),
                    budget,
                };
                match tokio::time::timeout(
                    std::time::Duration::from_millis(budget.timeout_ms),
                    provider.infer(req, cancel.clone()),
                )
                .await
                {
                    Ok(Ok(out)) => {
                        match validate_output_against_tools(
                            &out,
                            &self.registered_tools,
                            budget.confidence_threshold,
                        ) {
                            Ok(()) => {
                                chosen_provider_id = Some(pid);
                                decision_opt = Some(out);
                                break;
                            }
                            Err(e) => {
                                last_err = Some(e);
                            }
                        }
                    }
                    Ok(Err(e)) => {
                        last_err = Some(e);
                    }
                    Err(_) => {
                        last_err = Some(PicoError::Timeout(budget.timeout_ms));
                    }
                }
            }
        }

        let Some(output) = decision_opt else {
            // Priority 6: Explicit clarification instead of guessing when providers fail/low-confidence.
            let reason = last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "No decision provider succeeded".into());
            return Ok(RoutingOutcome::Clarification {
                clarification: ClarificationResponse {
                    question: "Could you clarify which action you would like Pico to take?".into(),
                    candidate_actions: candidate_ids.into_iter().take(3).collect(),
                    reason,
                    confidence: 0.0,
                },
                trace: RouteTrace {
                    priority: RoutePriority::ExplicitClarification,
                    path: ExecutionPath::Clarification,
                    bypass: DeterministicBypassFlags::none(),
                    provider_id: None,
                    latency_ms: started.elapsed().as_millis() as u64,
                    summary: "priority=6 clarification (provider fallback exhausted)".into(),
                },
            });
        };

        // Priority 5: Escalate to advanced reasoning only when requested or confidence triggers escalation.
        if output.escalate_to_reasoning {
            if let Some(ref reasoner) = self.reasoning_provider {
                let esc_req = ReasoningEscalationRequest {
                    request_id: uuid::Uuid::new_v4().to_string(),
                    utterance: resolved_utterance,
                    context,
                    prior_decision: Some(output.clone()),
                    budget,
                };
                let esc_resp = reasoner.escalate(esc_req, cancel).await?;
                return Ok(RoutingOutcome::AdvancedReasoning {
                    response: esc_resp,
                    trace: RouteTrace {
                        priority: RoutePriority::AdvancedReasoning,
                        path: ExecutionPath::AdvancedReasoning,
                        bypass: DeterministicBypassFlags::none(),
                        provider_id: Some(reasoner.provider_id().to_string()),
                        latency_ms: started.elapsed().as_millis() as u64,
                        summary: "priority=5 advanced reasoning escalation".into(),
                    },
                });
            }
        }

        if output.requires_clarification || output.confidence < budget.confidence_threshold {
            return Ok(RoutingOutcome::Clarification {
                clarification: ClarificationResponse {
                    question: output.clarification_question.clone().unwrap_or_else(|| {
                        "Could you clarify what action you want Pico to run?".into()
                    }),
                    candidate_actions: output.selected_tool_id.clone().into_iter().collect(),
                    reason: "Low confidence or ambiguous intent".into(),
                    confidence: output.confidence,
                },
                trace: RouteTrace {
                    priority: RoutePriority::ExplicitClarification,
                    path: ExecutionPath::Clarification,
                    bypass: DeterministicBypassFlags::none(),
                    provider_id: chosen_provider_id,
                    latency_ms: started.elapsed().as_millis() as u64,
                    summary: "priority=6 explicit clarification".into(),
                },
            });
        }

        self.cache
            .insert(resolved_utterance, output.clone(), now_ms);
        Ok(RoutingOutcome::DecisionModel {
            output,
            trace: RouteTrace {
                priority: RoutePriority::LightweightDecisionModel,
                path: ExecutionPath::DecisionModel,
                bypass: DeterministicBypassFlags::none(),
                provider_id: chosen_provider_id,
                latency_ms: started.elapsed().as_millis() as u64,
                summary: "priority=4 lightweight decision model".into(),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::OpenAiCompatibleProvider;
    use pico_core::routing::{ModelCapabilities, ModelLocality};
    use pico_core::tool_lifecycle::{PermissionRequirement, RetryPolicy, ToolId, ToolVersion};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct MockProvider {
        id: String,
        delay_ms: u64,
        output: Option<DecisionModelOutput>,
        calls: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl DecisionModelProvider for MockProvider {
        fn capabilities(&self) -> ModelCapabilities {
            ModelCapabilities {
                provider_id: self.id.clone(),
                model_id: "mock-model".into(),
                locality: ModelLocality::Local,
                max_context_tokens: 4096,
                supports_structured_json: true,
                supports_cancellation: true,
            }
        }

        async fn infer(
            &self,
            _request: DecisionModelRequest,
            _cancel: CancellationHandle,
        ) -> Result<DecisionModelOutput> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.delay_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(self.delay_ms)).await;
            }
            self.output
                .clone()
                .ok_or_else(|| PicoError::Inference("mock failure".into()))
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

    fn sample_tool(name: &str) -> ToolDescriptor {
        ToolDescriptor {
            id: ToolId::new(name).unwrap(),
            version: ToolVersion::new(1, 0, 0),
            description: "Sample tool".into(),
            input_schema: serde_json::json!({
                "type": "object",
                "required": ["query"],
                "properties": { "query": { "type": "string" } }
            }),
            output_schema: serde_json::json!({ "type": "object" }),
            permission: PermissionRequirement::default(),
            retry_policy: RetryPolicy::default(),
            timeout_ms: 1000,
            supports_rollback: false,
        }
    }

    #[tokio::test]
    async fn deterministic_commands_bypass_decision_providers_completely() {
        let primary_calls = Arc::new(AtomicUsize::new(0));
        let mut orch = HybridDecisionOrchestrator::new(
            PicoDeterministicRouter::default(),
            FallbackPolicy {
                primary_provider_id: "primary".into(),
                fallback_provider_ids: vec![],
                escalate_on_low_confidence: false,
            },
        );
        orch.register_provider(Arc::new(MockProvider {
            id: "primary".into(),
            delay_ms: 0,
            output: None,
            calls: primary_calls.clone(),
        }));

        let out = orch
            .route(
                "mute microphone",
                RoutingContext::default(),
                InferenceBudget::default(),
                CancellationHandle::new(),
            )
            .await
            .unwrap();
        assert_eq!(out.priority(), RoutePriority::EmergencyPrivacyOverride);
        assert_eq!(primary_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn timeout_and_hallucinated_tool_trigger_fallback_and_rejection() {
        let primary_calls = Arc::new(AtomicUsize::new(0));
        let fallback_calls = Arc::new(AtomicUsize::new(0));
        let mut orch = HybridDecisionOrchestrator::new(
            PicoDeterministicRouter::default(),
            FallbackPolicy {
                primary_provider_id: "slow-primary".into(),
                fallback_provider_ids: vec!["good-fallback".into()],
                escalate_on_low_confidence: false,
            },
        );
        orch.register_tool(sample_tool("web.search"));

        // Primary times out
        orch.register_provider(Arc::new(MockProvider {
            id: "slow-primary".into(),
            delay_ms: 100,
            output: Some(DecisionModelOutput {
                selected_tool_id: Some("web.search".into()),
                arguments: serde_json::json!({ "query": "rust" }),
                confidence: 0.9,
                requires_clarification: false,
                clarification_question: None,
                escalate_to_reasoning: false,
                token_usage: Default::default(),
                latency_ms: 0,
            }),
            calls: primary_calls.clone(),
        }));

        // Fallback succeeds
        orch.register_provider(Arc::new(MockProvider {
            id: "good-fallback".into(),
            delay_ms: 0,
            output: Some(DecisionModelOutput {
                selected_tool_id: Some("web.search".into()),
                arguments: serde_json::json!({ "query": "rust" }),
                confidence: 0.88,
                requires_clarification: false,
                clarification_question: None,
                escalate_to_reasoning: false,
                token_usage: Default::default(),
                latency_ms: 0,
            }),
            calls: fallback_calls.clone(),
        }));

        let budget = InferenceBudget {
            timeout_ms: 25,
            ..Default::default()
        };
        let out = orch
            .route(
                "find information about rust",
                RoutingContext::default(),
                budget,
                CancellationHandle::new(),
            )
            .await
            .unwrap();
        assert_eq!(out.priority(), RoutePriority::LightweightDecisionModel);
        assert_eq!(primary_calls.load(Ordering::SeqCst), 1);
        assert_eq!(fallback_calls.load(Ordering::SeqCst), 1);

        // Hallucinated tool name must be rejected by validate_output_against_tools
        let bad_out = DecisionModelOutput {
            selected_tool_id: Some("invented.hack_tool".into()),
            arguments: serde_json::json!({ "query": "x" }),
            confidence: 0.99,
            requires_clarification: false,
            clarification_question: None,
            escalate_to_reasoning: false,
            token_usage: Default::default(),
            latency_ms: 0,
        };
        assert!(validate_output_against_tools(&bad_out, &orch.registered_tools, 0.65).is_err());
    }

    #[test]
    fn openai_provider_unloads_when_idle_ttl_expires() {
        let provider = OpenAiCompatibleProvider::new(crate::provider::ModelEndpointConfig {
            provider_id: "local-gguf".into(),
            model_id: "qwen2.5-3b".into(),
            base_url: "http://127.0.0.1:8080".into(),
            locality: ModelLocality::Local,
            max_context_tokens: 4096,
            api_key_env: None,
        });
        provider.warm_up().unwrap();
        assert!(provider.is_loaded());
        let future_ms = (chrono::Utc::now().timestamp_millis() as u64) + 120_000;
        assert!(provider.unload_if_idle(future_ms, 60));
        assert!(!provider.is_loaded());
    }

    #[test]
    fn decision_cache_refreshes_lru_order_on_hit_and_update() {
        let cache = DecisionCache::new(8, 60);
        let mk = |tool: &str| DecisionModelOutput {
            selected_tool_id: Some(tool.into()),
            arguments: serde_json::json!({}),
            confidence: 0.9,
            requires_clarification: false,
            clarification_question: None,
            escalate_to_reasoning: false,
            token_usage: Default::default(),
            latency_ms: 0,
        };
        for i in 0..8 {
            cache.insert(format!("k{i}"), mk("t"), 1_000);
        }
        // Touch k0 so k1 becomes the least recently used entry.
        assert!(cache.get("k0", 1_100).is_some());
        cache.insert("k8".into(), mk("t"), 1_200);
        assert!(cache.get("k0", 1_300).is_some());
        assert!(cache.get("k1", 1_300).is_none());

        // Re-inserting k2 should refresh its recency over k3.
        cache.insert("k2".into(), mk("t2"), 1_400);
        cache.insert("k9".into(), mk("t"), 1_500);
        assert!(cache.get("k2", 1_600).is_some());
        assert!(cache.get("k3", 1_600).is_none());
    }

    #[tokio::test]
    async fn decision_cache_evicts_entry_when_tool_missing_or_threshold_tightens() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut orch = HybridDecisionOrchestrator::new(
            PicoDeterministicRouter::default(),
            FallbackPolicy {
                primary_provider_id: "p".into(),
                fallback_provider_ids: vec![],
                escalate_on_low_confidence: false,
            },
        );
        orch.register_tool(sample_tool("web.search"));
        orch.register_provider(Arc::new(MockProvider {
            id: "p".into(),
            delay_ms: 0,
            output: Some(DecisionModelOutput {
                selected_tool_id: Some("web.search".into()),
                arguments: serde_json::json!({ "query": "pico" }),
                confidence: 0.72,
                requires_clarification: false,
                clarification_question: None,
                escalate_to_reasoning: false,
                token_usage: Default::default(),
                latency_ms: 0,
            }),
            calls: calls.clone(),
        }));

        let q = "search the web for pico";
        let loose = InferenceBudget {
            confidence_threshold: 0.65,
            ..Default::default()
        };
        let out1 = orch
            .route(
                q,
                RoutingContext::default(),
                loose,
                CancellationHandle::new(),
            )
            .await
            .unwrap();
        assert_eq!(out1.priority(), RoutePriority::LightweightDecisionModel);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Tighter threshold invalidates the cached 0.72 result and forces re-evaluation.
        let strict = InferenceBudget {
            confidence_threshold: 0.85,
            ..Default::default()
        };
        let _ = orch
            .route(
                q,
                RoutingContext::default(),
                strict,
                CancellationHandle::new(),
            )
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        // Removing the registered tool must also evict stale cache entries.
        let now_ms = chrono::Utc::now().timestamp_millis();
        let resolved = orch.context_resolver().resolve_references(q, now_ms);
        orch.cache.insert(
            resolved.clone(),
            DecisionModelOutput {
                selected_tool_id: Some("removed.tool".into()),
                arguments: serde_json::json!({ "query": "pico" }),
                confidence: 0.99,
                requires_clarification: false,
                clarification_question: None,
                escalate_to_reasoning: false,
                token_usage: Default::default(),
                latency_ms: 0,
            },
            now_ms,
        );
        let _ = orch
            .route(
                q,
                RoutingContext::default(),
                loose,
                CancellationHandle::new(),
            )
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }
}
