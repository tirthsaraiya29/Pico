use async_trait::async_trait;
use pico_core::error::{PicoError, Result};
use pico_core::routing::{
    validate_decision_output_schema, CancellationHandle, DecisionModelOutput,
    DecisionModelProvider, DecisionModelRequest, ModelCapabilities, ModelLocality,
    ReasoningEscalationRequest, ReasoningEscalationResponse, TokenUsage,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::RwLock;
use std::time::{Duration, Instant};

/// Endpoint configuration for local GGUF/OpenAI-compatible or remote decision-model servers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEndpointConfig {
    pub provider_id: String,
    pub model_id: String,
    pub base_url: String,
    pub locality: ModelLocality,
    pub max_context_tokens: usize,
    pub api_key_env: Option<String>,
}

/// Runtime health and capability record discovered for a provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredModelStatus {
    pub capabilities: ModelCapabilities,
    pub healthy: bool,
    pub loaded: bool,
    pub last_latency_ms: Option<u64>,
    pub compatibility_note: String,
}

/// OpenAI-compatible HTTP provider supporting local GGUF servers and remote endpoints.
pub struct OpenAiCompatibleProvider {
    config: ModelEndpointConfig,
    loaded: AtomicBool,
    last_used_ms: AtomicU64,
    client: RwLock<Option<reqwest::Client>>,
}

impl OpenAiCompatibleProvider {
    pub fn new(config: ModelEndpointConfig) -> Self {
        Self {
            config,
            loaded: AtomicBool::new(false),
            last_used_ms: AtomicU64::new(0),
            client: RwLock::new(None),
        }
    }

    pub fn warm_up(&self) -> Result<()> {
        let mut guard = self.client.write().expect("client lock poisoned");
        if guard.is_none() {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .build()
                .map_err(|e| PicoError::Inference(format!("HTTP client build failed: {}", e)))?;
            *guard = Some(client);
        }
        self.loaded.store(true, Ordering::Release);
        self.last_used_ms.store(
            chrono::Utc::now().timestamp_millis() as u64,
            Ordering::Release,
        );
        Ok(())
    }

    pub fn unload_if_idle(&self, now_ms: u64, idle_ttl_secs: u64) -> bool {
        if !self.is_loaded() {
            return false;
        }
        let last = self.last_used_ms.load(Ordering::Acquire);
        if now_ms.saturating_sub(last) >= idle_ttl_secs.saturating_mul(1000) {
            let mut guard = self.client.write().expect("client lock poisoned");
            *guard = None;
            self.loaded.store(false, Ordering::Release);
            return true;
        }
        false
    }
}

impl Drop for OpenAiCompatibleProvider {
    fn drop(&mut self) {
        self.loaded.store(false, Ordering::Release);
        if let Ok(mut guard) = self.client.write() {
            *guard = None;
        }
    }
}

#[async_trait]
impl DecisionModelProvider for OpenAiCompatibleProvider {
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities {
            provider_id: self.config.provider_id.clone(),
            model_id: self.config.model_id.clone(),
            locality: self.config.locality,
            max_context_tokens: self.config.max_context_tokens,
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
                "Decision inference cancelled before dispatch".into(),
            ));
        }
        request.budget.validate()?;
        self.warm_up()?;

        let client = {
            let guard = self.client.read().expect("client lock poisoned");
            guard.clone().ok_or_else(|| {
                PicoError::Inference("Decision HTTP client failed to initialize".into())
            })?
        };

        let url = format!(
            "{}/v1/chat/completions",
            self.config.base_url.trim_end_matches('/')
        );
        let system_prompt = format!(
            "Return strict JSON matching DecisionModelOutput for candidate_tool_ids: {:?}. Never invent tool IDs.",
            request.candidate_tool_ids
        );
        let body = serde_json::json!({
            "model": self.config.model_id,
            "temperature": 0.0,
            "max_tokens": request.budget.max_output_tokens,
            "response_format": { "type": "json_object" },
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": request.utterance }
            ]
        });

        let mut req_builder = client
            .post(&url)
            .timeout(Duration::from_millis(request.budget.timeout_ms))
            .json(&body);

        if let Some(ref env_name) = self.config.api_key_env {
            if let Ok(key) = std::env::var(env_name) {
                if !key.trim().is_empty() {
                    req_builder = req_builder.bearer_auth(key.trim());
                }
            }
        }

        let started = Instant::now();
        let resp = tokio::time::timeout(
            Duration::from_millis(request.budget.timeout_ms),
            req_builder.send(),
        )
        .await
        .map_err(|_| PicoError::Timeout(request.budget.timeout_ms))?
        .map_err(|e| {
            PicoError::Inference(format!(
                "Provider '{}' request failed: {}",
                self.config.provider_id, e
            ))
        })?;

        if cancel.is_cancelled() {
            return Err(PicoError::Cancelled("Decision inference cancelled".into()));
        }
        if !resp.status().is_success() {
            return Err(PicoError::Inference(format!(
                "Provider '{}' returned HTTP {}",
                self.config.provider_id,
                resp.status()
            )));
        }

        let json: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| PicoError::Serialization(format!("Invalid provider JSON: {}", e)))?;
        let content_str = json["choices"][0]["message"]["content"]
            .as_str()
            .ok_or_else(|| PicoError::Serialization("Missing choices[0].message.content".into()))?;
        let raw_decision: serde_json::Value = serde_json::from_str(content_str)?;
        let mut output =
            validate_decision_output_schema(&raw_decision, request.budget.confidence_threshold)?;
        output.latency_ms = started.elapsed().as_millis() as u64;
        output.token_usage = TokenUsage {
            input_tokens: json["usage"]["prompt_tokens"].as_u64().unwrap_or(0) as usize,
            output_tokens: json["usage"]["completion_tokens"].as_u64().unwrap_or(0) as usize,
        };
        Ok(output)
    }

    async fn unload(&self) -> Result<()> {
        let mut guard = self.client.write().expect("client lock poisoned");
        *guard = None;
        self.loaded.store(false, Ordering::Release);
        Ok(())
    }

    fn is_loaded(&self) -> bool {
        self.loaded.load(Ordering::Acquire)
    }

    async fn health_check(&self) -> Result<()> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|e| PicoError::Inference(e.to_string()))?;
        let url = format!("{}/v1/models", self.config.base_url.trim_end_matches('/'));
        let resp = client
            .get(&url)
            .send()
            .await
            .map_err(|e| PicoError::Inference(format!("Health check failed: {}", e)))?;
        if !resp.status().is_success() {
            return Err(PicoError::Inference(format!(
                "Model endpoint unhealthy: HTTP {}",
                resp.status()
            )));
        }
        Ok(())
    }
}

/// Priority 5 advanced reasoning escalation provider contract.
#[async_trait]
pub trait AdvancedReasoningProvider: Send + Sync {
    fn provider_id(&self) -> &str;
    async fn escalate(
        &self,
        request: ReasoningEscalationRequest,
        cancel: CancellationHandle,
    ) -> Result<ReasoningEscalationResponse>;
}

/// Runtime capability discovery registry across configured decision providers.
#[derive(Default)]
pub struct ModelCapabilityRegistry {
    statuses: RwLock<HashMap<String, DiscoveredModelStatus>>,
}

impl ModelCapabilityRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn probe_provider(
        &self,
        provider: &dyn DecisionModelProvider,
    ) -> DiscoveredModelStatus {
        let caps = provider.capabilities();
        let started = Instant::now();
        let health = provider.health_check().await;
        let latency = started.elapsed().as_millis() as u64;
        let compatible = caps.supports_structured_json && caps.max_context_tokens >= 512;
        let status = DiscoveredModelStatus {
            capabilities: caps.clone(),
            healthy: health.is_ok(),
            loaded: provider.is_loaded(),
            last_latency_ms: health.as_ref().ok().map(|_| latency),
            compatibility_note: match (&health, compatible) {
                (Ok(()), true) => "ready".into(),
                (Ok(()), false) => {
                    "incompatible: requires structured JSON and >=512 context".into()
                }
                (Err(e), _) => format!("unavailable: {}", e),
            },
        };
        let mut guard = self.statuses.write().expect("capability lock poisoned");
        guard.insert(caps.provider_id, status.clone());
        status
    }

    pub fn list_statuses(&self) -> Vec<DiscoveredModelStatus> {
        let guard = self.statuses.read().expect("capability lock poisoned");
        guard.values().cloned().collect()
    }
}
