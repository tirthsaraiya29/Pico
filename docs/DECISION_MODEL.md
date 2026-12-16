# Decision-Model Architecture

- **Separation from Tool Execution:** Decision models propose structured JSON (`DecisionModelOutput`); the trusted execution layer (`VerifiedToolExecutor`) independently validates schemas, permissions, preconditions, and postconditions.
- **Pluggable Providers (`crates/pico-decision/src/provider.rs`):** `OpenAiCompatibleProvider` supports local GGUF/OpenAI-compatible HTTP endpoints and remote endpoints with `InferenceBudget` (token caps, timeout, confidence threshold, idle TTL unload + `Drop`).
- **Capability Discovery:** `ModelCapabilityRegistry` probes health, latency, structured JSON support, and context window size.
- **Strict Validation:** `validate_output_against_tools` rejects unknown/hallucinated tool IDs and malformed arguments before execution.
- **Escalation & Fallback (`crates/pico-decision/src/orchestrator.rs`):** `HybridDecisionOrchestrator` routes Priorities 1–3 deterministically first, falls back across secondary providers on timeout/failure, escalates to `AdvancedReasoningProvider` (Priority 5) only when requested, and returns `RoutingOutcome::Clarification` (Priority 6) on low confidence.
