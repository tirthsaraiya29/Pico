# Decision-Model Architecture

Local LLM inference is intentionally out of scope. Pico uses deterministic routing first and a local Jev-2 System-1 engine (`crates/pico-inference/src/system_one.rs`) for ambiguous or UI-grounded commands.

- **Separation from Tool Execution:** Decision outputs are structured proposals; the trusted execution layer (`VerifiedToolExecutor`) independently validates schemas, permissions, preconditions, and postconditions.
- **Zero-Key Deterministic Path:** Emergency privacy controls and Infina-inspired commands (`type <text>`, `send it` / `enter`, `new line`, `open <app>` with multi-agent aliases) resolve in `pico-router` before System-1 scoring runs.
- **Local Jev-2 System-1 Primitives:**
  - `Choice`: Normalized categorical probability distribution over candidate tools or accessibility nodes.
  - `Score`: Continuous confidence/relevance rating (for example, matching a spoken phrase to an AT-SPI2 or UIA control).
  - `Noul`: Boolean/abstention probability indicating whether any tool matches or clarification is required.
- **Accessibility-Tree Target Matching:** UI actions match spoken target names against live AT-SPI2 (Linux) or UIA (Windows) nodes using focused-first bounded traversal.
- **Skydive Live Steering:** Multi-step plans execute under `crates/pico-orchestrator/src/skydive.rs` with cancel-linked tokens, pause/resume/skip/abort steering, user-override pauses, and mandatory confirmation for sensitive actions.
- **Strict Validation & Fallback:** `validate_output_against_tools` rejects unknown tool IDs and malformed arguments. Low-confidence outputs return `RoutingOutcome::Clarification`.
