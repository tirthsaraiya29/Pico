use crate::error::{PicoError, Result};
use crate::routing::CancellationHandle;
use crate::traits::PermissionTier;
use async_trait::async_trait;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// Validated unique tool identifier (e.g., `"desktop.type_text"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ToolId(String);

impl ToolId {
    pub fn new(raw: impl Into<String>) -> Result<Self> {
        let s = raw.into();
        let trimmed = s.trim();
        if trimmed.is_empty()
            || !trimmed
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            return Err(PicoError::Config(format!(
                "Invalid ToolId '{}': must be non-empty ASCII alphanumeric/dot/underscore/hyphen",
                s
            )));
        }
        Ok(Self(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ToolId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Semantic version (`MAJOR.MINOR.PATCH`) for typed tool contracts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ToolVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl ToolVersion {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        let mut parts = raw.trim().split('.');
        let major = parts
            .next()
            .and_then(|p| p.parse::<u32>().ok())
            .ok_or_else(|| PicoError::Config(format!("Invalid semver '{}'", raw)))?;
        let minor = parts
            .next()
            .and_then(|p| p.parse::<u32>().ok())
            .ok_or_else(|| PicoError::Config(format!("Invalid semver '{}'", raw)))?;
        let patch = parts
            .next()
            .and_then(|p| p.parse::<u32>().ok())
            .ok_or_else(|| PicoError::Config(format!("Invalid semver '{}'", raw)))?;
        if parts.next().is_some() {
            return Err(PicoError::Config(format!("Invalid semver '{}'", raw)));
        }
        Ok(Self {
            major,
            minor,
            patch,
        })
    }
}

impl std::fmt::Display for ToolVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Independent permission descriptor evaluated by the trusted execution layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionRequirement {
    pub tier: PermissionTier,
    pub capabilities: Vec<String>,
    pub requires_confirmation: bool,
    pub allowed_during_privacy_mute: bool,
}

impl Default for PermissionRequirement {
    fn default() -> Self {
        Self {
            tier: PermissionTier::ReadOnly,
            capabilities: Vec::new(),
            requires_confirmation: false,
            allowed_during_privacy_mute: false,
        }
    }
}

/// Caller-supplied permission grant checked independently of model output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionGrant {
    pub max_tier: PermissionTier,
    pub granted_capabilities: HashSet<String>,
    pub user_confirmed: bool,
    pub privacy_muted: bool,
}

impl PermissionGrant {
    pub fn permits(&self, req: &PermissionRequirement) -> Result<()> {
        if self.privacy_muted && !req.allowed_during_privacy_mute {
            return Err(PicoError::PermissionDenied {
                action: "tool_execution".into(),
                reason: "Blocked while privacy mute is active".into(),
            });
        }
        if self.max_tier < req.tier {
            return Err(PicoError::PermissionDenied {
                action: "tool_execution".into(),
                reason: format!(
                    "Required tier {:?} exceeds granted tier {:?}",
                    req.tier, self.max_tier
                ),
            });
        }
        if req.requires_confirmation && !self.user_confirmed {
            return Err(PicoError::PermissionDenied {
                action: "tool_execution".into(),
                reason: "Explicit user confirmation required".into(),
            });
        }
        for cap in &req.capabilities {
            if !self.granted_capabilities.contains(cap) {
                return Err(PicoError::PermissionDenied {
                    action: cap.clone(),
                    reason: format!("Missing required capability '{}'", cap),
                });
            }
        }
        Ok(())
    }
}

/// Idempotency key preventing duplicate side effects across retries and timeouts.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IdempotencyKey(String);

impl IdempotencyKey {
    pub fn new(raw: impl Into<String>) -> Result<Self> {
        let s = raw.into();
        let trimmed = s.trim();
        if trimmed.is_empty() || trimmed.len() > 128 {
            return Err(PicoError::Config(
                "IdempotencyKey must be 1..=128 characters".into(),
            ));
        }
        Ok(Self(trimmed.to_string()))
    }

    pub fn generate() -> Self {
        Self(Uuid::new_v4().to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Structured tool error codes with actionable recovery hints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ToolErrorCode {
    InvalidArguments,
    PermissionDenied,
    PreconditionFailed,
    PostconditionFailed,
    Timeout,
    Cancelled,
    DuplicateIdempotencyKey,
    ExecutionFailed,
    RollbackFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryHint {
    pub retryable: bool,
    pub suggested_action: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuredToolError {
    pub code: ToolErrorCode,
    pub message: String,
    pub recovery: RecoveryHint,
}

/// Bounded retry policy for transient tool failures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetryPolicy {
    pub max_retries: u8,
    pub backoff_ms: u64,
    pub retryable_codes: Vec<ToolErrorCode>,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 0,
            backoff_ms: 100,
            retryable_codes: Vec::new(),
        }
    }
}

/// Complete typed descriptor for a registered v2 tool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolDescriptor {
    pub id: ToolId,
    pub version: ToolVersion,
    pub description: String,
    pub input_schema: serde_json::Value,
    pub output_schema: serde_json::Value,
    pub permission: PermissionRequirement,
    pub retry_policy: RetryPolicy,
    pub timeout_ms: u64,
    pub supports_rollback: bool,
}

/// Validates a JSON value against a structural JSON Schema (`type`, `required`, `properties`).
pub fn validate_json_schema(schema: &serde_json::Value, value: &serde_json::Value) -> Result<()> {
    let schema_obj = schema
        .as_object()
        .ok_or_else(|| PicoError::Config("Tool schema definition must be a JSON object".into()))?;

    if let Some(expected_type) = schema_obj.get("type").and_then(|v| v.as_str()) {
        let matches = match expected_type {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "number" => value.is_number(),
            "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
            "boolean" => value.is_boolean(),
            "null" => value.is_null(),
            other => {
                return Err(PicoError::Config(format!(
                    "Unsupported schema type '{}'",
                    other
                )))
            }
        };
        if !matches {
            return Err(PicoError::Serialization(format!(
                "Schema validation failed: expected type '{}'",
                expected_type
            )));
        }
    }

    if let Some(obj) = value.as_object() {
        if let Some(required) = schema_obj.get("required").and_then(|v| v.as_array()) {
            for req in required {
                if let Some(field) = req.as_str() {
                    if !obj.contains_key(field) || obj.get(field).is_some_and(|v| v.is_null()) {
                        return Err(PicoError::Serialization(format!(
                            "Schema validation failed: missing required field '{}'",
                            field
                        )));
                    }
                }
            }
        }
        if let Some(props) = schema_obj.get("properties").and_then(|v| v.as_object()) {
            for (key, prop_schema) in props {
                if let Some(prop_val) = obj.get(key) {
                    if !prop_val.is_null() && prop_schema.is_object() {
                        validate_json_schema(prop_schema, prop_val)?;
                    }
                }
            }
        }
    }

    Ok(())
}

/// Result of a tool precondition check before execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreconditionResult {
    pub passed: bool,
    pub reason: Option<String>,
}

impl PreconditionResult {
    pub fn ok() -> Self {
        Self {
            passed: true,
            reason: None,
        }
    }

    pub fn fail(reason: impl Into<String>) -> Self {
        Self {
            passed: false,
            reason: Some(reason.into()),
        }
    }
}

/// Result of verifying real-world postconditions after tool execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostconditionResult {
    pub verified: bool,
    pub evidence: String,
}

impl PostconditionResult {
    pub fn verified(evidence: impl Into<String>) -> Self {
        Self {
            verified: true,
            evidence: evidence.into(),
        }
    }

    pub fn failed(evidence: impl Into<String>) -> Self {
        Self {
            verified: false,
            evidence: evidence.into(),
        }
    }
}

/// Execution context passed into every verified tool invocation.
#[derive(Debug, Clone)]
pub struct ExecutionContext {
    pub idempotency_key: IdempotencyKey,
    pub timeout_ms: u64,
    pub cancel: CancellationHandle,
    pub grant: PermissionGrant,
}

/// Outcome status recorded in a privacy-redacted execution receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReceiptStatus {
    Succeeded,
    Failed,
    TimedOut,
    Cancelled,
    RolledBack,
}

/// Privacy-redacted receipt proving what tool ran and whether postconditions passed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionReceipt {
    pub receipt_id: String,
    pub tool_id: ToolId,
    pub tool_version: ToolVersion,
    pub idempotency_key: IdempotencyKey,
    pub status: ReceiptStatus,
    pub preconditions_passed: bool,
    pub postconditions_passed: bool,
    pub redacted_summary: String,
    pub duration_ms: u64,
    pub timestamp_ms: i64,
}

/// Verified v2 tool contract with preconditions, execution, and postconditions.
#[async_trait]
pub trait VerifiedTool: Send + Sync {
    fn descriptor(&self) -> &ToolDescriptor;

    async fn check_preconditions(
        &self,
        arguments: &serde_json::Value,
        ctx: &ExecutionContext,
    ) -> Result<PreconditionResult>;

    async fn execute(
        &self,
        arguments: serde_json::Value,
        ctx: &ExecutionContext,
    ) -> Result<serde_json::Value>;

    async fn verify_postconditions(
        &self,
        arguments: &serde_json::Value,
        output: &serde_json::Value,
        ctx: &ExecutionContext,
    ) -> Result<PostconditionResult>;

    fn summarize_redacted(
        &self,
        _arguments: &serde_json::Value,
        output: &serde_json::Value,
    ) -> String {
        let keys = output
            .as_object()
            .map(|m| m.keys().cloned().collect::<Vec<_>>().join(","))
            .unwrap_or_else(|| "scalar".into());
        format!("executed {} (output_keys=[{}])", self.descriptor().id, keys)
    }
}

/// Optional transactional rollback contract for reversible desktop/filesystem tools.
#[async_trait]
pub trait TransactionalTool: VerifiedTool {
    type UndoToken: Send + Sync;

    async fn prepare_transaction(
        &self,
        arguments: &serde_json::Value,
        ctx: &ExecutionContext,
    ) -> Result<Self::UndoToken>;

    async fn rollback_transaction(
        &self,
        undo: Self::UndoToken,
        ctx: &ExecutionContext,
    ) -> Result<()>;
}

/// Dependency-aware step in a multi-tool execution plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanStep {
    pub step_id: String,
    pub tool_id: ToolId,
    pub arguments: serde_json::Value,
    pub depends_on: Vec<String>,
    pub idempotency_key: IdempotencyKey,
}

/// Multi-tool plan with DAG validation (rejects missing dependencies and cycles).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecutionPlan {
    pub plan_id: String,
    pub steps: Vec<PlanStep>,
}

impl ExecutionPlan {
    /// Validates that all step IDs are unique, dependencies exist, and the graph is acyclic.
    pub fn validate_dag(&self) -> Result<Vec<String>> {
        let mut indegree: HashMap<&str, usize> = HashMap::new();
        let mut dependents: HashMap<&str, Vec<&str>> = HashMap::new();

        for step in &self.steps {
            if indegree.insert(step.step_id.as_str(), 0).is_some() {
                return Err(PicoError::Config(format!(
                    "Duplicate plan step_id '{}'",
                    step.step_id
                )));
            }
        }

        for step in &self.steps {
            for dep in &step.depends_on {
                if !indegree.contains_key(dep.as_str()) {
                    return Err(PicoError::Config(format!(
                        "Plan step '{}' depends on unknown step '{}'",
                        step.step_id, dep
                    )));
                }
                *indegree.get_mut(step.step_id.as_str()).unwrap() += 1;
                dependents
                    .entry(dep.as_str())
                    .or_default()
                    .push(step.step_id.as_str());
            }
        }

        let mut queue: VecDeque<&str> = indegree
            .iter()
            .filter_map(|(&id, &deg)| if deg == 0 { Some(id) } else { None })
            .collect();
        let mut order = Vec::with_capacity(self.steps.len());

        while let Some(node) = queue.pop_front() {
            order.push(node.to_string());
            if let Some(children) = dependents.get(node) {
                for &child in children {
                    let deg = indegree.get_mut(child).unwrap();
                    *deg -= 1;
                    if *deg == 0 {
                        queue.push_back(child);
                    }
                }
            }
        }

        if order.len() != self.steps.len() {
            return Err(PicoError::Config(
                "ExecutionPlan contains a dependency cycle".into(),
            ));
        }
        Ok(order)
    }
}

/// Bounded idempotency tracker preventing duplicate execution after timeouts/retries.
#[derive(Debug)]
pub struct IdempotencyGuard {
    max_entries: usize,
    seen: Mutex<(VecDeque<String>, HashMap<String, ExecutionReceipt>)>,
}

impl Default for IdempotencyGuard {
    fn default() -> Self {
        Self::new(1024)
    }
}

impl IdempotencyGuard {
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            seen: Mutex::new((VecDeque::new(), HashMap::new())),
        }
    }

    pub fn get_recorded(&self, key: &IdempotencyKey) -> Option<ExecutionReceipt> {
        let guard = self.seen.lock().expect("idempotency mutex poisoned");
        guard.1.get(key.as_str()).cloned()
    }

    pub fn record(&self, receipt: ExecutionReceipt) {
        let mut guard = self.seen.lock().expect("idempotency mutex poisoned");
        let k = receipt.idempotency_key.as_str().to_string();
        if !guard.1.contains_key(&k) {
            if guard.0.len() >= self.max_entries {
                if let Some(oldest) = guard.0.pop_front() {
                    guard.1.remove(&oldest);
                }
            }
            guard.0.push_back(k.clone());
        }
        guard.1.insert(k, receipt);
    }
}

/// Strongly typed v2 tool registry enforcing schemas, permissions, idempotency, and postconditions.
pub struct TypedToolRegistry {
    tools: HashMap<ToolId, Arc<dyn VerifiedTool>>,
    idempotency: IdempotencyGuard,
}

impl Default for TypedToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl TypedToolRegistry {
    pub fn new() -> Self {
        Self {
            tools: HashMap::new(),
            idempotency: IdempotencyGuard::new(1024),
        }
    }

    pub fn register(&mut self, tool: Arc<dyn VerifiedTool>) -> Result<()> {
        let id = tool.descriptor().id.clone();
        if self.tools.contains_key(&id) {
            return Err(PicoError::Config(format!(
                "Tool '{}' is already registered",
                id
            )));
        }
        self.tools.insert(id, tool);
        Ok(())
    }

    pub fn get(&self, id: &ToolId) -> Option<&Arc<dyn VerifiedTool>> {
        self.tools.get(id)
    }

    pub fn descriptors(&self) -> Vec<&ToolDescriptor> {
        self.tools.values().map(|t| t.descriptor()).collect()
    }

    /// Executes a registered tool through the complete verified lifecycle.
    pub async fn execute_verified(
        &self,
        id: &ToolId,
        arguments: serde_json::Value,
        ctx: &ExecutionContext,
    ) -> Result<(serde_json::Value, ExecutionReceipt)> {
        if let Some(existing) = self.idempotency.get_recorded(&ctx.idempotency_key) {
            return Err(PicoError::Security(format!(
                "Duplicate idempotency key '{}' (prior status: {:?})",
                ctx.idempotency_key.as_str(),
                existing.status
            )));
        }

        let tool = self
            .tools
            .get(id)
            .ok_or_else(|| PicoError::ToolNotFound(id.to_string()))?;
        let desc = tool.descriptor();
        let started = std::time::Instant::now();

        if ctx.cancel.is_cancelled() {
            return Err(PicoError::Cancelled(format!(
                "Tool '{}' cancelled before start",
                id
            )));
        }

        validate_json_schema(&desc.input_schema, &arguments)?;
        ctx.grant.permits(&desc.permission)?;

        let pre = tool.check_preconditions(&arguments, ctx).await?;
        if !pre.passed {
            let reason = pre
                .reason
                .unwrap_or_else(|| "Precondition check failed".into());
            let receipt = ExecutionReceipt {
                receipt_id: Uuid::new_v4().to_string(),
                tool_id: desc.id.clone(),
                tool_version: desc.version,
                idempotency_key: ctx.idempotency_key.clone(),
                status: ReceiptStatus::Failed,
                preconditions_passed: false,
                postconditions_passed: false,
                redacted_summary: format!("precondition failed: {}", reason),
                duration_ms: started.elapsed().as_millis() as u64,
                timestamp_ms: Utc::now().timestamp_millis(),
            };
            self.idempotency.record(receipt);
            return Err(PicoError::ToolExecution {
                tool: id.to_string(),
                message: reason,
            });
        }

        let output = tool.execute(arguments.clone(), ctx).await?;
        validate_json_schema(&desc.output_schema, &output)?;

        let post = tool.verify_postconditions(&arguments, &output, ctx).await?;
        if !post.verified {
            let receipt = ExecutionReceipt {
                receipt_id: Uuid::new_v4().to_string(),
                tool_id: desc.id.clone(),
                tool_version: desc.version,
                idempotency_key: ctx.idempotency_key.clone(),
                status: ReceiptStatus::Failed,
                preconditions_passed: true,
                postconditions_passed: false,
                redacted_summary: format!("postcondition failed: {}", post.evidence),
                duration_ms: started.elapsed().as_millis() as u64,
                timestamp_ms: Utc::now().timestamp_millis(),
            };
            self.idempotency.record(receipt);
            return Err(PicoError::ToolExecution {
                tool: id.to_string(),
                message: format!("Postcondition verification failed: {}", post.evidence),
            });
        }

        let receipt = ExecutionReceipt {
            receipt_id: Uuid::new_v4().to_string(),
            tool_id: desc.id.clone(),
            tool_version: desc.version,
            idempotency_key: ctx.idempotency_key.clone(),
            status: ReceiptStatus::Succeeded,
            preconditions_passed: true,
            postconditions_passed: true,
            redacted_summary: tool.summarize_redacted(&arguments, &output),
            duration_ms: started.elapsed().as_millis() as u64,
            timestamp_ms: Utc::now().timestamp_millis(),
        };
        self.idempotency.record(receipt.clone());
        Ok((output, receipt))
    }
}
