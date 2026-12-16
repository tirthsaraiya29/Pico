# Tool Development Guide

Every v2 tool implements `pico_core::tool_lifecycle::VerifiedTool` and is executed via `pico_tools::VerifiedToolExecutor`.

## Required Contract

1. **Identity & Semver:** `ToolId` + `ToolVersion` (`major.minor.patch`).
2. **Explicit Schemas:** JSON Schema `input_schema` and `output_schema` validated by `validate_json_schema`.
3. **Preconditions:** `check_preconditions` verifies target state before side effects occur.
4. **Execution & Cancellation:** `execute` honors `ExecutionContext::cancel` and per-tool timeouts.
5. **Postconditions:** `verify_postconditions` proves real-world completion (never fabricate success).
6. **Idempotency & Rollback:** `IdempotencyKey` prevents duplicate side effects after timeouts; reversible tools implement `TransactionalTool::prepare_transaction` and `rollback_transaction`.
7. **Multi-Tool Plans:** `ExecutionPlan::validate_dag()` enforces acyclic dependencies before `execute_plan`.
