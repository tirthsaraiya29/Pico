use chrono::Utc;
use pico_core::error::{PicoError, Result as CoreResult};
use pico_core::routing::CancellationHandle;
use pico_core::tool_lifecycle::{
    validate_json_schema, ExecutionContext, ExecutionPlan, ExecutionReceipt, IdempotencyGuard,
    IdempotencyKey, PermissionGrant, PermissionRequirement, PostconditionResult,
    PreconditionResult, ReceiptStatus, RecoveryHint, RetryPolicy, StructuredToolError,
    ToolDescriptor, ToolErrorCode, ToolId, ToolVersion, TransactionalTool, VerifiedTool,
};
use pico_core::traits::Tool;
use pico_security::{AuditLogger, ConfirmationProvider, SecurityPolicy};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;
use uuid::Uuid;

/// 11-step verified tool executor enforcing schemas, independent permissions,
/// preconditions, bounded retries with idempotency, timeouts/cancellation,
/// postcondition verification, transactional rollback, and DAG plan ordering.
pub struct VerifiedToolExecutor {
    tools: HashMap<ToolId, Arc<dyn VerifiedTool>>,
    idempotency: IdempotencyGuard,
    security_policy: RwLock<SecurityPolicy>,
    audit_logger: Option<Arc<AuditLogger>>,
}

impl VerifiedToolExecutor {
    pub fn new(security_policy: SecurityPolicy, audit_logger: Option<Arc<AuditLogger>>) -> Self {
        Self {
            tools: HashMap::new(),
            idempotency: IdempotencyGuard::new(2048),
            security_policy: RwLock::new(security_policy),
            audit_logger,
        }
    }

    pub fn register(&mut self, tool: Arc<dyn VerifiedTool>) -> CoreResult<()> {
        let id = tool.descriptor().id.clone();
        if self.tools.contains_key(&id) {
            return Err(PicoError::Config(format!(
                "Verified tool '{}' is already registered",
                id
            )));
        }
        self.tools.insert(id, tool);
        Ok(())
    }

    pub async fn set_confirmation_provider(&self, provider: Arc<dyn ConfirmationProvider>) {
        let mut policy = self.security_policy.write().await;
        policy.set_confirmation_provider(provider);
    }

    pub fn get(&self, id: &ToolId) -> Option<&Arc<dyn VerifiedTool>> {
        self.tools.get(id)
    }

    pub fn len(&self) -> usize {
        self.tools.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }

    pub fn descriptors(&self) -> Vec<&ToolDescriptor> {
        self.tools.values().map(|t| t.descriptor()).collect()
    }

    /// Executes a single registered tool through the full 11-step verified lifecycle.
    pub async fn execute_step(
        &self,
        id: &ToolId,
        arguments: serde_json::Value,
        ctx: &ExecutionContext,
    ) -> std::result::Result<(serde_json::Value, ExecutionReceipt), StructuredToolError> {
        self.execute_step_in_session(None, id, arguments, ctx).await
    }

    /// Session-attributed variant of [`Self::execute_step`].
    pub async fn execute_step_in_session(
        &self,
        session_id: Option<&str>,
        id: &ToolId,
        arguments: serde_json::Value,
        ctx: &ExecutionContext,
    ) -> std::result::Result<(serde_json::Value, ExecutionReceipt), StructuredToolError> {
        if let Some(existing) = self.idempotency.get_recorded(&ctx.idempotency_key) {
            return Err(StructuredToolError {
                code: ToolErrorCode::DuplicateIdempotencyKey,
                message: format!(
                    "Duplicate idempotency key '{}' (prior status: {:?})",
                    ctx.idempotency_key.as_str(),
                    existing.status
                ),
                recovery: RecoveryHint {
                    retryable: false,
                    suggested_action:
                        "Reuse the prior execution receipt or issue a new idempotency key."
                            .to_string(),
                },
            });
        }

        let tool = self.tools.get(id).ok_or_else(|| StructuredToolError {
            code: ToolErrorCode::ExecutionFailed,
            message: format!("Tool '{}' is not registered", id),
            recovery: RecoveryHint {
                retryable: false,
                suggested_action: "Verify the tool ID against registered descriptors.".to_string(),
            },
        })?;
        let desc = tool.descriptor();
        let started = Instant::now();

        if ctx.cancel.is_cancelled() {
            return Err(StructuredToolError {
                code: ToolErrorCode::Cancelled,
                message: format!("Tool '{}' cancelled before execution", id),
                recovery: RecoveryHint {
                    retryable: false,
                    suggested_action: "No action required; request was cancelled.".to_string(),
                },
            });
        }

        // Step 4: Validate input arguments against explicit JSON schema.
        if let Err(err) = validate_json_schema(&desc.input_schema, &arguments) {
            return Err(StructuredToolError {
                code: ToolErrorCode::InvalidArguments,
                message: err.to_string(),
                recovery: RecoveryHint {
                    retryable: false,
                    suggested_action: "Fix arguments to match the tool input_schema.".to_string(),
                },
            });
        }
        if let Err(err_msg) = crate::registry::ToolRegistry::validate_arguments(
            id.as_str(),
            &desc.input_schema,
            &arguments,
        ) {
            return Err(StructuredToolError {
                code: ToolErrorCode::InvalidArguments,
                message: err_msg,
                recovery: RecoveryHint {
                    retryable: false,
                    suggested_action: "Fix arguments to match the tool input_schema.".to_string(),
                },
            });
        }

        // Step 5: Independent permission verification (never trusting model output).
        if let Err(err) = ctx.grant.permits(&desc.permission) {
            return Err(StructuredToolError {
                code: ToolErrorCode::PermissionDenied,
                message: err.to_string(),
                recovery: RecoveryHint {
                    retryable: false,
                    suggested_action: "Request user confirmation or required capability grant."
                        .to_string(),
                },
            });
        }
        {
            let policy = self.security_policy.read().await;
            if let Err(err) = policy
                .verify_permission_for_session(
                    session_id,
                    id.as_str(),
                    desc.permission.tier,
                    &arguments,
                )
                .await
            {
                return Err(StructuredToolError {
                    code: ToolErrorCode::PermissionDenied,
                    message: err.to_string(),
                    recovery: RecoveryHint {
                        retryable: false,
                        suggested_action: "Adjust security policy or obtain confirmation."
                            .to_string(),
                    },
                });
            }
        }

        // Step 6: Precondition checks.
        let pre = tool
            .check_preconditions(&arguments, ctx)
            .await
            .map_err(|e| StructuredToolError {
                code: ToolErrorCode::PreconditionFailed,
                message: e.to_string(),
                recovery: RecoveryHint {
                    retryable: false,
                    suggested_action: "Ensure target preconditions are satisfied before retrying."
                        .to_string(),
                },
            })?;
        if !pre.passed {
            let reason = pre
                .reason
                .unwrap_or_else(|| "Precondition check returned false".to_string());
            let receipt = build_receipt(
                desc,
                &ctx.idempotency_key,
                ReceiptStatus::Failed,
                false,
                false,
                format!("precondition failed: {}", reason),
                started.elapsed(),
            );
            self.record_and_audit(receipt).await;
            return Err(StructuredToolError {
                code: ToolErrorCode::PreconditionFailed,
                message: reason,
                recovery: RecoveryHint {
                    retryable: false,
                    suggested_action: "Satisfy the reported precondition and retry with a new key."
                        .to_string(),
                },
            });
        }

        // Step 7: Bounded retry execution with per-tool timeout and cooperative cancellation.
        let effective_timeout_ms = match (ctx.timeout_ms, desc.timeout_ms) {
            (0, d) => d.max(1),
            (c, 0) => c,
            (c, d) => c.min(d),
        };
        let timeout_dur = Duration::from_millis(effective_timeout_ms);
        let max_attempts = desc.retry_policy.max_retries.saturating_add(1);
        let mut last_err: Option<StructuredToolError> = None;
        let mut output_opt: Option<serde_json::Value> = None;

        for attempt in 0..max_attempts {
            if ctx.cancel.is_cancelled() {
                let receipt = build_receipt(
                    desc,
                    &ctx.idempotency_key,
                    ReceiptStatus::Cancelled,
                    true,
                    false,
                    "cancelled during execution".to_string(),
                    started.elapsed(),
                );
                self.record_and_audit(receipt).await;
                return Err(StructuredToolError {
                    code: ToolErrorCode::Cancelled,
                    message: format!("Tool '{}' cancelled", id),
                    recovery: RecoveryHint {
                        retryable: false,
                        suggested_action: "User or runtime cancelled operation.".to_string(),
                    },
                });
            }

            let fut = tool.execute(arguments.clone(), ctx);
            match tokio::time::timeout(timeout_dur, fut).await {
                Ok(Ok(val)) => {
                    output_opt = Some(val);
                    break;
                }
                Ok(Err(PicoError::Cancelled(msg))) => {
                    let receipt = build_receipt(
                        desc,
                        &ctx.idempotency_key,
                        ReceiptStatus::Cancelled,
                        true,
                        false,
                        format!("cancelled: {}", msg),
                        started.elapsed(),
                    );
                    self.record_and_audit(receipt).await;
                    return Err(StructuredToolError {
                        code: ToolErrorCode::Cancelled,
                        message: msg,
                        recovery: RecoveryHint {
                            retryable: false,
                            suggested_action: "Operation cancelled.".to_string(),
                        },
                    });
                }
                Ok(Err(err)) => {
                    let retryable = desc
                        .retry_policy
                        .retryable_codes
                        .contains(&ToolErrorCode::ExecutionFailed);
                    last_err = Some(StructuredToolError {
                        code: ToolErrorCode::ExecutionFailed,
                        message: err.to_string(),
                        recovery: RecoveryHint {
                            retryable,
                            suggested_action: if retryable {
                                "Transient failure; bounded retry may succeed.".to_string()
                            } else {
                                "Inspect tool inputs and environment state.".to_string()
                            },
                        },
                    });
                    if !retryable || attempt + 1 >= max_attempts {
                        break;
                    }
                }
                Err(_) => {
                    // Timeout: record idempotency key immediately so a late duplicate cannot re-run.
                    let receipt = build_receipt(
                        desc,
                        &ctx.idempotency_key,
                        ReceiptStatus::TimedOut,
                        true,
                        false,
                        format!("timed out after {} ms", effective_timeout_ms),
                        started.elapsed(),
                    );
                    self.record_and_audit(receipt).await;
                    return Err(StructuredToolError {
                        code: ToolErrorCode::Timeout,
                        message: format!(
                            "Tool '{}' timed out after {} ms",
                            id, effective_timeout_ms
                        ),
                        recovery: RecoveryHint {
                            retryable: false,
                            suggested_action:
                                "Verify whether partial side effects occurred before issuing a new idempotency key."
                                    .to_string(),
                        },
                    });
                }
            }

            if desc.retry_policy.backoff_ms > 0 {
                tokio::time::sleep(Duration::from_millis(desc.retry_policy.backoff_ms)).await;
            }
        }

        let output = match output_opt {
            Some(v) => v,
            None => {
                let err = last_err.unwrap_or_else(|| StructuredToolError {
                    code: ToolErrorCode::ExecutionFailed,
                    message: "Tool failed without error details".to_string(),
                    recovery: RecoveryHint {
                        retryable: false,
                        suggested_action: "Check tool logs.".to_string(),
                    },
                });
                let receipt = build_receipt(
                    desc,
                    &ctx.idempotency_key,
                    ReceiptStatus::Failed,
                    true,
                    false,
                    format!("execution failed: {}", err.message),
                    started.elapsed(),
                );
                self.record_and_audit(receipt).await;
                return Err(err);
            }
        };

        // Step 8-9: Output schema validation and postcondition verification.
        if let Err(err) = validate_json_schema(&desc.output_schema, &output) {
            let receipt = build_receipt(
                desc,
                &ctx.idempotency_key,
                ReceiptStatus::Failed,
                true,
                false,
                "output schema validation failed".to_string(),
                started.elapsed(),
            );
            self.record_and_audit(receipt).await;
            return Err(StructuredToolError {
                code: ToolErrorCode::PostconditionFailed,
                message: format!("Output schema mismatch: {}", err),
                recovery: RecoveryHint {
                    retryable: false,
                    suggested_action: "Fix tool output to conform to output_schema.".to_string(),
                },
            });
        }

        let post = tool
            .verify_postconditions(&arguments, &output, ctx)
            .await
            .map_err(|e| StructuredToolError {
                code: ToolErrorCode::PostconditionFailed,
                message: e.to_string(),
                recovery: RecoveryHint {
                    retryable: false,
                    suggested_action: "Inspect real target state; do not assume success."
                        .to_string(),
                },
            })?;

        if !post.verified {
            let receipt = build_receipt(
                desc,
                &ctx.idempotency_key,
                ReceiptStatus::Failed,
                true,
                false,
                format!("postcondition failed: {}", post.evidence),
                started.elapsed(),
            );
            self.record_and_audit(receipt).await;
            return Err(StructuredToolError {
                code: ToolErrorCode::PostconditionFailed,
                message: post.evidence,
                recovery: RecoveryHint {
                    retryable: false,
                    suggested_action:
                        "Target state did not match expected postcondition; retry or clarify."
                            .to_string(),
                },
            });
        }

        // Step 10-11: Return actual output and record privacy-redacted ExecutionReceipt.
        let receipt = build_receipt(
            desc,
            &ctx.idempotency_key,
            ReceiptStatus::Succeeded,
            true,
            true,
            tool.summarize_redacted(&arguments, &output),
            started.elapsed(),
        );
        self.record_and_audit(receipt.clone()).await;
        Ok((output, receipt))
    }

    /// Executes a dependency-aware multi-tool DAG plan in topological order.
    pub async fn execute_plan(
        &self,
        plan: &ExecutionPlan,
        grant: &PermissionGrant,
        cancel: &CancellationHandle,
        step_timeout_ms: u64,
    ) -> std::result::Result<Vec<ExecutionReceipt>, StructuredToolError> {
        let order = plan.validate_dag().map_err(|e| StructuredToolError {
            code: ToolErrorCode::InvalidArguments,
            message: e.to_string(),
            recovery: RecoveryHint {
                retryable: false,
                suggested_action: "Fix plan step dependencies or cycles.".to_string(),
            },
        })?;

        let step_map: HashMap<&str, _> =
            plan.steps.iter().map(|s| (s.step_id.as_str(), s)).collect();
        let mut completed: HashSet<String> = HashSet::new();
        let mut receipts = Vec::with_capacity(order.len());

        for step_id in order {
            let step = step_map[step_id.as_str()];
            for dep in &step.depends_on {
                if !completed.contains(dep) {
                    return Err(StructuredToolError {
                        code: ToolErrorCode::PreconditionFailed,
                        message: format!(
                            "Plan step '{}' blocked because dependency '{}' did not complete",
                            step_id, dep
                        ),
                        recovery: RecoveryHint {
                            retryable: false,
                            suggested_action: "Resolve upstream step failure first.".to_string(),
                        },
                    });
                }
            }
            let ctx = ExecutionContext {
                idempotency_key: step.idempotency_key.clone(),
                timeout_ms: step_timeout_ms,
                cancel: cancel.clone(),
                grant: grant.clone(),
            };
            let (_, receipt) = self
                .execute_step(&step.tool_id, step.arguments.clone(), &ctx)
                .await?;
            completed.insert(step_id);
            receipts.push(receipt);
        }

        Ok(receipts)
    }

    /// Executes a `TransactionalTool` and rolls back on execution or postcondition failure.
    pub async fn execute_transactional<T: TransactionalTool>(
        &self,
        tool: &T,
        arguments: serde_json::Value,
        ctx: &ExecutionContext,
    ) -> std::result::Result<(serde_json::Value, ExecutionReceipt), StructuredToolError> {
        let desc = tool.descriptor();
        let started = Instant::now();

        validate_json_schema(&desc.input_schema, &arguments).map_err(|e| StructuredToolError {
            code: ToolErrorCode::InvalidArguments,
            message: e.to_string(),
            recovery: RecoveryHint {
                retryable: false,
                suggested_action: "Fix arguments to match input_schema.".to_string(),
            },
        })?;
        ctx.grant
            .permits(&desc.permission)
            .map_err(|e| StructuredToolError {
                code: ToolErrorCode::PermissionDenied,
                message: e.to_string(),
                recovery: RecoveryHint {
                    retryable: false,
                    suggested_action: "Obtain required permission.".to_string(),
                },
            })?;

        let undo = tool
            .prepare_transaction(&arguments, ctx)
            .await
            .map_err(|e| StructuredToolError {
                code: ToolErrorCode::PreconditionFailed,
                message: e.to_string(),
                recovery: RecoveryHint {
                    retryable: false,
                    suggested_action: "Transaction prepare failed.".to_string(),
                },
            })?;

        let exec_res = tool.execute(arguments.clone(), ctx).await;
        let post_ok = match &exec_res {
            Ok(out) => {
                validate_json_schema(&desc.output_schema, out).is_ok()
                    && tool
                        .verify_postconditions(&arguments, out, ctx)
                        .await
                        .map(|p| p.verified)
                        .unwrap_or(false)
            }
            Err(_) => false,
        };

        if let (Ok(out), true) = (exec_res, post_ok) {
            let receipt = build_receipt(
                desc,
                &ctx.idempotency_key,
                ReceiptStatus::Succeeded,
                true,
                true,
                tool.summarize_redacted(&arguments, &out),
                started.elapsed(),
            );
            self.record_and_audit(receipt.clone()).await;
            return Ok((out, receipt));
        }

        if let Err(rb_err) = tool.rollback_transaction(undo, ctx).await {
            return Err(StructuredToolError {
                code: ToolErrorCode::RollbackFailed,
                message: format!("Execution failed and rollback failed: {}", rb_err),
                recovery: RecoveryHint {
                    retryable: false,
                    suggested_action: "Manual recovery required; rollback did not complete."
                        .to_string(),
                },
            });
        }

        let receipt = build_receipt(
            desc,
            &ctx.idempotency_key,
            ReceiptStatus::RolledBack,
            true,
            false,
            "rolled back after failure".to_string(),
            started.elapsed(),
        );
        self.record_and_audit(receipt).await;
        Err(StructuredToolError {
            code: ToolErrorCode::ExecutionFailed,
            message: "Transactional tool failed and was rolled back".to_string(),
            recovery: RecoveryHint {
                retryable: false,
                suggested_action: "Inspect failure reason; state was restored.".to_string(),
            },
        })
    }

    async fn record_and_audit(&self, receipt: ExecutionReceipt) {
        self.idempotency.record(receipt.clone());
        if let Some(logger) = &self.audit_logger {
            let status = if receipt.status == ReceiptStatus::Succeeded {
                "success"
            } else {
                "failed"
            };
            logger.log_attempt(
                receipt.tool_id.as_str(),
                "verified",
                &serde_json::json!({ "idempotency_key": receipt.idempotency_key.as_str() }),
                status,
                Some(receipt.duration_ms),
                Some(&receipt.redacted_summary),
            );
        }
    }
}

fn build_receipt(
    desc: &ToolDescriptor,
    key: &IdempotencyKey,
    status: ReceiptStatus,
    preconditions_passed: bool,
    postconditions_passed: bool,
    redacted_summary: String,
    elapsed: Duration,
) -> ExecutionReceipt {
    ExecutionReceipt {
        receipt_id: Uuid::new_v4().to_string(),
        tool_id: desc.id.clone(),
        tool_version: desc.version,
        idempotency_key: key.clone(),
        status,
        preconditions_passed,
        postconditions_passed,
        redacted_summary,
        duration_ms: elapsed.as_millis() as u64,
        timestamp_ms: Utc::now().timestamp_millis(),
    }
}

/// Bridges an existing v1 `Tool` into `VerifiedTool` with explicit schemas and postcondition checks.
pub struct LegacyToolVerifiedAdapter {
    inner: Arc<dyn Tool>,
    descriptor: ToolDescriptor,
}

impl LegacyToolVerifiedAdapter {
    pub fn new(
        inner: Arc<dyn Tool>,
        version: ToolVersion,
        output_schema: serde_json::Value,
    ) -> CoreResult<Self> {
        let id = ToolId::new(inner.name())?;
        let tier = inner.permission_tier();
        let descriptor = ToolDescriptor {
            id,
            version,
            description: inner.description().to_string(),
            input_schema: inner.parameters_schema(),
            output_schema,
            permission: PermissionRequirement {
                tier,
                capabilities: Vec::new(),
                requires_confirmation: tier
                    >= pico_core::traits::PermissionTier::ConfirmationRequired,
                allowed_during_privacy_mute: false,
            },
            retry_policy: RetryPolicy::default(),
            timeout_ms: 30_000,
            supports_rollback: false,
        };
        Ok(Self { inner, descriptor })
    }
}

#[async_trait::async_trait]
impl VerifiedTool for LegacyToolVerifiedAdapter {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn check_preconditions(
        &self,
        _arguments: &serde_json::Value,
        _ctx: &ExecutionContext,
    ) -> CoreResult<PreconditionResult> {
        Ok(PreconditionResult::ok())
    }

    async fn execute(
        &self,
        arguments: serde_json::Value,
        _ctx: &ExecutionContext,
    ) -> CoreResult<serde_json::Value> {
        self.inner.execute(arguments).await
    }

    async fn verify_postconditions(
        &self,
        _arguments: &serde_json::Value,
        output: &serde_json::Value,
        _ctx: &ExecutionContext,
    ) -> CoreResult<PostconditionResult> {
        if output.is_null() {
            return Ok(PostconditionResult::failed("tool returned null output"));
        }
        Ok(PostconditionResult::verified(
            "non-null structured output returned",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utility_tools::CalculatorTool;
    use pico_core::tool_lifecycle::PlanStep;
    use pico_core::traits::PermissionTier;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FlakyThenOkTool {
        desc: ToolDescriptor,
        calls: AtomicUsize,
        fail_until: usize,
        delay_ms: u64,
    }

    #[async_trait::async_trait]
    impl VerifiedTool for FlakyThenOkTool {
        fn descriptor(&self) -> &ToolDescriptor {
            &self.desc
        }

        async fn check_preconditions(
            &self,
            _arguments: &serde_json::Value,
            _ctx: &ExecutionContext,
        ) -> CoreResult<PreconditionResult> {
            Ok(PreconditionResult::ok())
        }

        async fn execute(
            &self,
            _arguments: serde_json::Value,
            _ctx: &ExecutionContext,
        ) -> CoreResult<serde_json::Value> {
            if self.delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(self.delay_ms)).await;
            }
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            if n < self.fail_until {
                return Err(PicoError::ToolExecution {
                    tool: self.desc.id.to_string(),
                    message: "transient error".into(),
                });
            }
            Ok(serde_json::json!({ "ok": true, "attempts": n + 1 }))
        }

        async fn verify_postconditions(
            &self,
            _arguments: &serde_json::Value,
            output: &serde_json::Value,
            _ctx: &ExecutionContext,
        ) -> CoreResult<PostconditionResult> {
            if output.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                Ok(PostconditionResult::verified("ok=true"))
            } else {
                Ok(PostconditionResult::failed("ok!=true"))
            }
        }
    }

    struct RollbackTestTool {
        desc: ToolDescriptor,
        rolled_back: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl VerifiedTool for RollbackTestTool {
        fn descriptor(&self) -> &ToolDescriptor {
            &self.desc
        }

        async fn check_preconditions(
            &self,
            _arguments: &serde_json::Value,
            _ctx: &ExecutionContext,
        ) -> CoreResult<PreconditionResult> {
            Ok(PreconditionResult::ok())
        }

        async fn execute(
            &self,
            _arguments: serde_json::Value,
            _ctx: &ExecutionContext,
        ) -> CoreResult<serde_json::Value> {
            Ok(serde_json::json!({ "committed": false }))
        }

        async fn verify_postconditions(
            &self,
            _arguments: &serde_json::Value,
            output: &serde_json::Value,
            _ctx: &ExecutionContext,
        ) -> CoreResult<PostconditionResult> {
            if output.get("committed").and_then(|v| v.as_bool()) == Some(true) {
                Ok(PostconditionResult::verified("committed"))
            } else {
                Ok(PostconditionResult::failed("commit postcondition failed"))
            }
        }
    }

    #[async_trait::async_trait]
    impl TransactionalTool for RollbackTestTool {
        type UndoToken = String;

        async fn prepare_transaction(
            &self,
            _arguments: &serde_json::Value,
            _ctx: &ExecutionContext,
        ) -> CoreResult<Self::UndoToken> {
            Ok("undo-snapshot-1".to_string())
        }

        async fn rollback_transaction(
            &self,
            _undo: Self::UndoToken,
            _ctx: &ExecutionContext,
        ) -> CoreResult<()> {
            self.rolled_back.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    fn base_grant() -> PermissionGrant {
        PermissionGrant {
            max_tier: PermissionTier::LowRisk,
            granted_capabilities: HashSet::new(),
            user_confirmed: false,
            privacy_muted: false,
        }
    }

    #[tokio::test]
    async fn verified_executor_runs_retries_timeout_idempotency_and_dag() {
        let mut exec = VerifiedToolExecutor::new(SecurityPolicy::new(false, false), None);

        let calc_adapter = LegacyToolVerifiedAdapter::new(
            Arc::new(CalculatorTool),
            ToolVersion::new(1, 0, 0),
            serde_json::json!({ "type": "object", "required": ["result"] }),
        )
        .unwrap();
        exec.register(Arc::new(calc_adapter)).unwrap();

        let retry_desc = ToolDescriptor {
            id: ToolId::new("test.retryable").unwrap(),
            version: ToolVersion::new(1, 0, 0),
            description: "Retry test".into(),
            input_schema: serde_json::json!({ "type": "object" }),
            output_schema: serde_json::json!({ "type": "object", "required": ["ok"] }),
            permission: PermissionRequirement::default(),
            retry_policy: RetryPolicy {
                max_retries: 2,
                backoff_ms: 1,
                retryable_codes: vec![ToolErrorCode::ExecutionFailed],
            },
            timeout_ms: 500,
            supports_rollback: false,
        };
        exec.register(Arc::new(FlakyThenOkTool {
            desc: retry_desc.clone(),
            calls: AtomicUsize::new(0),
            fail_until: 1,
            delay_ms: 0,
        }))
        .unwrap();

        let slow_desc = ToolDescriptor {
            id: ToolId::new("test.slow").unwrap(),
            version: ToolVersion::new(1, 0, 0),
            description: "Timeout test".into(),
            input_schema: serde_json::json!({ "type": "object" }),
            output_schema: serde_json::json!({ "type": "object" }),
            permission: PermissionRequirement::default(),
            retry_policy: RetryPolicy::default(),
            timeout_ms: 20,
            supports_rollback: false,
        };
        exec.register(Arc::new(FlakyThenOkTool {
            desc: slow_desc.clone(),
            calls: AtomicUsize::new(0),
            fail_until: 0,
            delay_ms: 100,
        }))
        .unwrap();

        // DAG plan: step1 (retryable) -> step2 (calculator)
        let plan = ExecutionPlan {
            plan_id: "plan-1".into(),
            steps: vec![
                PlanStep {
                    step_id: "s2".into(),
                    tool_id: ToolId::new("calculator").unwrap(),
                    arguments: serde_json::json!({ "expression": "6 * 7" }),
                    depends_on: vec!["s1".into()],
                    idempotency_key: IdempotencyKey::new("k-s2").unwrap(),
                },
                PlanStep {
                    step_id: "s1".into(),
                    tool_id: retry_desc.id.clone(),
                    arguments: serde_json::json!({}),
                    depends_on: vec![],
                    idempotency_key: IdempotencyKey::new("k-s1").unwrap(),
                },
            ],
        };
        let cancel = CancellationHandle::new();
        let receipts = exec
            .execute_plan(&plan, &base_grant(), &cancel, 1000)
            .await
            .unwrap();
        assert_eq!(receipts.len(), 2);
        assert_eq!(receipts[0].tool_id, retry_desc.id);
        assert_eq!(receipts[1].tool_id.as_str(), "calculator");

        // Timeout records idempotency key so duplicate retry is blocked.
        let timeout_ctx = ExecutionContext {
            idempotency_key: IdempotencyKey::new("k-timeout").unwrap(),
            timeout_ms: 20,
            cancel: CancellationHandle::new(),
            grant: base_grant(),
        };
        let err = exec
            .execute_step(&slow_desc.id, serde_json::json!({}), &timeout_ctx)
            .await
            .unwrap_err();
        assert_eq!(err.code, ToolErrorCode::Timeout);

        let dup_err = exec
            .execute_step(&slow_desc.id, serde_json::json!({}), &timeout_ctx)
            .await
            .unwrap_err();
        assert_eq!(dup_err.code, ToolErrorCode::DuplicateIdempotencyKey);
    }

    #[tokio::test]
    async fn transactional_tool_rolls_back_on_postcondition_failure() {
        let exec = VerifiedToolExecutor::new(SecurityPolicy::new(false, false), None);
        let rolled_back = Arc::new(AtomicUsize::new(0));
        let tool = RollbackTestTool {
            desc: ToolDescriptor {
                id: ToolId::new("test.tx").unwrap(),
                version: ToolVersion::new(1, 0, 0),
                description: "Transactional test".into(),
                input_schema: serde_json::json!({ "type": "object" }),
                output_schema: serde_json::json!({ "type": "object" }),
                permission: PermissionRequirement::default(),
                retry_policy: RetryPolicy::default(),
                timeout_ms: 1000,
                supports_rollback: true,
            },
            rolled_back: rolled_back.clone(),
        };
        let ctx = ExecutionContext {
            idempotency_key: IdempotencyKey::generate(),
            timeout_ms: 1000,
            cancel: CancellationHandle::new(),
            grant: base_grant(),
        };
        assert!(exec
            .execute_transactional(&tool, serde_json::json!({}), &ctx)
            .await
            .is_err());
        assert_eq!(rolled_back.load(Ordering::SeqCst), 1);
    }
}
