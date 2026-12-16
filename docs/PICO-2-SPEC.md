PICO 2.0 — MASTER ENGINEERING, REARCHITECTURE & PRODUCTION IMPLEMENTATION DIRECTIVE

0. Your role and objective

You are acting as the principal systems architect, senior Rust engineer, Windows/Linux platform engineer, audio engineer, ML engineer, security engineer, QA engineer, and product designer responsible for upgrading Pico into a production-quality personal desktop voice assistant.

This is not a demonstration, prototype, chatbot wrapper, or superficial UI redesign.

Your objective is to transform the existing Pico codebase into a genuinely capable, exceptionally responsive, resource-efficient desktop assistant that provides the level of convenience expected from modern mainstream voice assistants while offering deeper desktop integration, privacy, extensibility, and user control.

You must investigate the existing repository before making architectural decisions.

Do not blindly replace working implementations. Understand the existing architecture, identify defects, preserve useful functionality, and implement improvements systematically.

Primary requirements:

- Native Rust desktop application.
- Windows and Linux support.
- Linux support across major distributions.
- x86-64 and ARM64 releases.
- Local-first, privacy-conscious architecture.
- Intelligent decision models used selectively.
- Deterministic execution for predictable commands.
- Exceptionally reliable tool calling.
- Accurate STT and natural TTS.
- Low resource consumption and minimal latency.
- Premium, professional desktop UI.
- Extensive automated testing.
- Incremental, verified Git commits.
- Final verified push to "main".

Never sacrifice security, correctness, or stability merely to achieve a superficial performance improvement.

---

1. Strict naming and product identity

The product name is exclusively Pico.

The wake phrase is:

Pico

The user must not need to repeat the word twice.

Strict requirements:

1. Remove all references to other assistant identities from source code, documentation, interfaces, assets, comments, examples, installers, metadata, and tests.
2. Do not introduce alternative assistant names.
3. Search the entire repository for prohibited legacy naming.
4. Remove the nudge interface and all associated implementation completely.
5. Preserve and improve the existing Halo concept.
6. Halo must be a polished, unobtrusive, visually distinctive assistant interface.
7. The application must feel like a real desktop product rather than an AI experiment.

---

2. Repository investigation — mandatory first step

Before changing code:

1. Inspect every repository branch and the current working tree.
2. Identify the actual primary branch and existing release branches.
3. Inspect the complete repository structure.
4. Read the existing README, architecture documents, release notes, installation instructions, and development guides.
5. Understand the current Rust architecture.
6. Identify existing Python, C#, C++, shell and platform-specific components.
7. Map every existing executable, service, background process and IPC connection.
8. Identify the existing wake-word implementation.
9. Investigate RustPotter, MFCC, DTW and existing ONNX-related work.
10. Inspect STT and TTS implementations and their model configurations.
11. Investigate existing tool registries, tool indexes, decision models and execution backends.
12. Inspect Windows and Linux integrations independently.
13. Identify unused dependencies, duplicated functionality, obsolete code and architectural inconsistencies.
14. Examine existing tests and identify untested components.
15. Inspect CI workflows and release automation.
16. Identify security-sensitive execution paths.
17. Establish reproducible baseline benchmarks.

Produce an internal implementation plan based on actual repository evidence.

Do not invent existing capabilities.

Do not rewrite the application before understanding its dependencies.

---

3. Core architecture — deterministic first, intelligent when necessary

Design a hybrid execution architecture with three distinct processing paths.

Path A: Deterministic command execution

Simple, predictable commands must bypass:

- Decision models.
- LLM inference.
- Semantic tool retrieval.
- Tool indexing.
- Unnecessary agent orchestration.
- TTS initialization.
- Complex planning.

Examples:

User instruction| Expected behaviour
Type hello| Type the requested text into the active text input
Search on this page for authentication| Find the requested text on the current page
Copy this| Copy the selected content
Paste| Paste into the focused input
Switch to Firefox| Activate Firefox
Minimize this window| Minimize the active window
Maximize this window| Maximize the active window
Close this window| Close the active window, subject to confirmation policy
Scroll down| Scroll the current relevant surface
Scroll up| Scroll the current relevant surface
Select all| Select content in the focused editable context
Undo| Invoke the appropriate undo operation
Open settings| Open Pico settings
Mute microphone| Activate the privacy mute
Stop listening| Immediately terminate active capture

Implement these through a deterministic intent router, explicit command grammar, lightweight text matching and platform APIs.

Do not use a decision model to decide whether an unambiguous, predefined command should be executed.

Speech must still be transcribed when the user gives a spoken command. The requirement is to bypass unnecessary downstream AI processing, not to pretend speech recognition can occur without an input signal.

Path B: Decision-model execution

Use lightweight decision models where they provide genuine value.

Appropriate use cases:

- Understanding ambiguous natural language.
- Classifying user intent.
- Selecting between several relevant operations.
- Extracting structured parameters.
- Resolving contextual references.
- Determining whether clarification is required.
- Selecting relevant tools.
- Converting complex requests into executable plans.
- Understanding multi-step instructions.

The decision model must return a strictly validated structured representation.

It must never execute arbitrary operating-system commands directly.

Path C: Complex reasoning and orchestration

Use more capable models only when necessary.

Examples:

- Multi-application workflows.
- Complex system configuration.
- Long contextual requests.
- Research and summarisation.
- Multi-step file operations.
- Planning involving several dependent tools.
- Tasks requiring reasoning beyond deterministic routing.

Implement escalation and fallback rather than automatically invoking the largest available model.

Routing policy

Use the following priority:

1. Emergency privacy and safety commands.
2. Exact deterministic commands.
3. Contextual deterministic commands.
4. Lightweight decision model.
5. Advanced reasoning model.
6. Explicit clarification when confidence is insufficient.

Every route must produce observable execution results.

---

4. Ninety required enhancements

Implement these enhancements where applicable. Preserve existing working equivalents rather than duplicating them.

A. Intelligence and decision architecture

1. Introduce a dedicated deterministic intent router.
2. Introduce a lightweight decision-model interface.
3. Support multiple interchangeable decision-model providers.
4. Implement structured JSON outputs with schema validation.
5. Implement confidence-aware intent classification.
6. Implement contextual reference resolution.
7. Introduce ambiguity detection and clarification.
8. Implement model escalation for complex requests.
9. Implement model fallback and recovery.
10. Introduce decision traces that explain which execution path was selected without exposing private reasoning or sensitive data.

B. Tool execution and reliability

11. Implement a strongly typed tool registry.
12. Give every tool a unique identifier and version.
13. Define explicit input and output schemas.
14. Validate all parameters before execution.
15. Validate permissions independently of model output.
16. Implement tool precondition checks.
17. Implement postcondition verification.
18. Introduce bounded retries with idempotency protection.
19. Implement operation timeouts and cancellation.
20. Implement structured error codes and actionable recovery.
21. Implement execution receipts containing actual operation results.
22. Prevent fabricated success responses.
23. Prevent duplicate execution after timeouts.
24. Implement transactional execution where supported.
25. Introduce dependency-aware multi-tool execution.

C. Desktop interaction and deterministic commands

26. Implement reliable typing into the active text input.
27. Detect the focused text field through native accessibility APIs.
28. Detect cursor position and preserve existing selection behaviour.
29. Support typing Unicode, punctuation, symbols and multilingual text.
30. Handle multiline text, newlines and clipboard-based insertion where appropriate.
31. Preserve clipboard contents when using temporary clipboard insertion.
32. Implement current-page search using browser integrations and supported accessibility interfaces.
33. Implement page summarisation using actual page content rather than fabricated context.
34. Implement application switching by process/window identity.
35. Implement window minimisation, maximisation, restoration and closure.
36. Implement scrolling and navigation.
37. Implement copy, cut, paste, select-all and undo.
38. Implement application launching and file/folder opening.
39. Implement system volume, brightness and media controls where supported.
40. Introduce application-specific command adapters.

Typing must target the actual focused editable control whenever possible.

If no appropriate input is focused, use a safe fallback or ask for clarification. Never type sensitive content into an unrelated application.

Use Windows UI Automation and appropriate Linux AT-SPI/accessibility APIs. Use application-specific browser integrations where available. Do not assume every application exposes a discoverable text field.

D. Voice, STT and TTS

41. Improve single-utterance wake-word detection for Pico.
42. Eliminate the requirement to repeat the wake phrase.
43. Improve background-noise rejection.
44. Implement adaptive microphone sensitivity.
45. Improve false-activation handling.
46. Implement configurable wake-word enrollment.
47. Implement speaker verification as an optional security layer.
48. Improve STT accuracy through model evaluation and preprocessing.
49. Support punctuation, casing and natural sentence boundaries.
50. Improve multilingual recognition.
51. Improve TTS pronunciation and naturalness.
52. Implement streaming speech synthesis.
53. Implement streaming speech recognition where supported.
54. Implement immediate speech interruption and barge-in.
55. Implement echo cancellation, noise suppression and audio-device recovery.

E. Privacy and audio architecture

56. Implement strict microphone-off mode.
57. Implement hardware-assisted wake mode where genuinely supported.
58. Implement explicitly enabled software wake mode.
59. Implement physical and keyboard activation.
60. Implement an emergency microphone mute override.
61. Separate microphone input from speaker output.
62. Preserve Bluetooth stereo playback wherever possible.
63. Prevent silent Bluetooth profile switching.
64. Implement audio-device hotplug recovery.
65. Implement accurate microphone and wake-engine state indicators.

F. UI and desktop experience

66. Remove the nudge system completely.
67. Redesign and improve Halo.
68. Create a refined assistant activation animation.
69. Implement a polished listening state.
70. Implement distinct processing, speaking, idle and error states.
71. Implement an accessible settings interface.
72. Implement device and audio configuration screens.
73. Implement decision-model configuration.
74. Implement tool management and permission controls.
75. Implement a professional onboarding experience.

G. Reliability, performance and maintenance

76. Implement comprehensive observability without recording sensitive audio.
77. Implement crash recovery and service supervision.
78. Implement application update and migration mechanisms.
79. Implement configuration validation and recovery.
80. Implement memory-efficient background operation.
81. Implement bounded resource consumption and model unloading.
82. Implement concurrency-safe execution.
83. Implement cross-platform integration testing.
84. Implement accessibility and UI automation testing.
85. Implement fault injection and recovery testing.

H. Distribution and release engineering

86. Implement Linux x86-64 and ARM64 release pipelines.
87. Implement Linux RPM, DEB, AppImage and TAR.GZ packages.
88. Implement Linux install.sh, including source-build support.
89. Implement Windows EXE distribution and BAT source-build scripts.
90. Ensure all published releases use optimized release-mode builds, while source-build scripts offer selectable debug and release modes.

---

5. An additional 100–200 enhancements — independently discovered

The ninety requirements above are the starting point, not the limit.

You must independently discover, design and document an additional 100–200 genuinely useful enhancements, refinements, reliability improvements and attention-to-detail features.

These must be based on:

- Existing codebase weaknesses.
- Actual user workflows.
- Cross-platform inconsistencies.
- Performance bottlenecks.
- Accessibility limitations.
- Audio-engine shortcomings.
- Tool execution failure modes.
- Security vulnerabilities.
- UI inconsistencies.
- Installer and upgrade issues.
- Unusual input conditions.
- Real-world edge cases.

Do not manufacture meaningless features merely to reach the numerical target.

Examples of areas to investigate:

User experience

- Context-sensitive interaction.
- Application-aware commands.
- Customisable activation behaviour.
- Focus restoration.
- Smooth animations.
- Keyboard navigation.
- Reduced-motion support.
- High-DPI rendering.
- Multi-monitor handling.
- Multiple virtual desktop support.
- Session restoration.
- Notification management.
- First-run experience.
- Contextual error explanations.
- Configurable assistant verbosity.

Intelligence

- Intent disambiguation.
- Entity extraction.
- Temporal references.
- Pronoun resolution.
- Multi-turn task continuation.
- Context expiration.
- Decision caching.
- Model warm-up.
- Dynamic model unloading.
- Confidence calibration.
- Structured plan validation.
- Model health monitoring.
- Model compatibility detection.
- Local inference acceleration.

Voice

- Automatic gain control.
- Microphone calibration.
- Device-specific profiles.
- Accent robustness.
- Speech endpoint detection.
- Silence detection.
- Pronunciation dictionaries.
- Proper noun handling.
- Voice interruption latency.
- Voice selection.
- TTS streaming recovery.
- Audio drift correction.
- Sample-rate negotiation.
- Channel conversion.
- Acoustic echo testing.

Desktop automation

- Window identity verification.
- Application launch timeouts.
- Stale window detection.
- Clipboard race prevention.
- Unicode typing verification.
- Focus-loss recovery.
- Browser tab awareness.
- Browser permission handling.
- File-dialog interaction.
- Native application accessibility.
- Multi-window ambiguity resolution.
- Application process lifecycle management.

Security

- Tool allowlists.
- Least-privilege execution.
- Protected operation confirmation.
- Secret redaction.
- IPC authentication.
- Replay protection.
- Request expiration.
- Permission revocation.
- Audit-log integrity.
- Secure model loading.
- Dependency integrity.
- Update verification.
- Sandboxed operations where appropriate.

Performance

- Lazy initialisation.
- Background CPU scheduling.
- Bounded queues.
- Efficient IPC.
- Zero-copy opportunities.
- Allocation reduction.
- Startup profiling.
- Memory leak detection.
- Audio-thread scheduling.
- Inference batching.
- Cache eviction.
- Resource-pressure handling.

Cross-platform

- Wayland compatibility.
- X11 compatibility.
- GNOME integration.
- KDE integration.
- Other desktop environments.
- Different systemd configurations.
- Non-systemd Linux environments.
- PulseAudio compatibility through PipeWire/PulseAudio interfaces.
- Multiple Linux package managers.
- ARM64 dependency compatibility.
- Windows session changes.
- Windows sleep/resume.
- Windows multi-user sessions.

Product polish

- Settings search.
- Configuration import/export.
- Reset-to-default functionality.
- Native notifications.
- Consistent error presentation.
- First-class diagnostics.
- Update rollback.
- Accessibility labels.
- Screen-reader support.
- High-contrast themes.
- Locale-aware formatting.
- Consistent terminology.
- Professional release notes.
- Clear feature availability indicators.

For each independently discovered enhancement:

1. Explain the problem.
2. Provide evidence from the repository or an identified platform limitation.
3. Explain the proposed implementation.
4. Identify affected modules.
5. Identify security and performance implications.
6. Define acceptance tests.
7. Assign a priority.
8. Implement it when justified and within scope.

Maintain a separate enhancement register.

---

6. Premium desktop UI requirements

The UI is a first-class product component.

Do not create generic AI dashboards, unnecessary gradients, oversized rounded cards, excessive glow, arbitrary charts, decorative icons or cluttered settings pages.

Design a restrained, premium desktop experience.

Visual direction

- Modern native desktop aesthetic.
- Precise spacing and typography.
- Carefully controlled use of colour.
- Subtle depth and shadows.
- Consistent iconography.
- Purposeful animations.
- Smooth transitions.
- Excellent dark and light themes.
- Native platform conventions where appropriate.
- Excellent high-DPI support.

Halo redesign

Halo should:

- Be visually recognisable.
- Occupy minimal screen space.
- Appear smoothly.
- Have distinct listening, thinking, speaking and error states.
- Support interruption.
- Avoid stealing keyboard focus unnecessarily.
- Support screen edges and multiple monitors where appropriate.
- Be configurable.
- Be dismissible.
- Remain visually unobtrusive when idle.

Do not reintroduce nudge in another form.

Settings

Provide dedicated sections for:

1. General.
2. Appearance.
3. Halo.
4. Voice and wake phrase.
5. Microphones.
6. Speakers and Bluetooth.
7. Speech recognition.
8. Speech synthesis.
9. Decision models.
10. Advanced models.
11. Tool permissions.
12. Application integrations.
13. Privacy.
14. Performance.
15. Diagnostics.
16. Updates.
17. About.

Do not expose settings that do nothing.

---

7. Decision-model architecture

The decision-model layer must remain independent of the tool execution layer.

Requirements:

- Pluggable model providers.
- Local model support.
- Configurable model selection.
- Model capability discovery.
- Context and token budgets.
- Structured output.
- Schema validation.
- Confidence thresholds.
- Model timeout.
- Cancellation.
- Fallback provider.
- Inference resource monitoring.
- Model unloading.
- Deterministic routing before inference.
- No inference for basic commands.

The model must not invent tools or modify their execution schemas.

A decision model proposes an action. The trusted execution layer decides whether that action is valid and authorised.

Never equate model confidence with execution correctness.

---

8. Tool calling — extremely strict requirements

This is one of the highest-priority parts of Pico.

Every tool must correspond to a genuine implemented operation.

No fake tools, placeholder functions, simulated success, empty implementations, hardcoded success responses or mock implementations in production.

Every tool must have:

- A stable identifier.
- A clear description.
- An explicit schema.
- Typed parameters.
- Validation.
- Permission requirements.
- Preconditions.
- Timeout.
- Cancellation behaviour.
- Execution result.
- Postcondition checks.
- Error handling.
- Idempotency rules where applicable.
- Tests.

Execution contract

The lifecycle must be:

1. Receive request.
2. Determine the appropriate route.
3. Resolve required context.
4. Validate arguments.
5. Verify permissions.
6. Verify preconditions.
7. Execute the actual operation.
8. Capture the real result.
9. Verify postconditions.
10. Return an accurate result.
11. Record a privacy-conscious execution receipt.

For example, when the user says "switch to Firefox":

- Discover matching application windows.
- Resolve ambiguity.
- Activate the correct window through the platform backend.
- Verify that the intended window became active.
- Return success only after verification.

When the user says "type hello":

- Identify the active application.
- Determine whether an appropriate editable control has focus.
- Use the native text insertion mechanism.
- Verify insertion where accessibility APIs allow it.
- Report failure if the target cannot be verified.

Never silently substitute a different action.

Never execute an untrusted shell command because a model generated it.

For operations with irreversible consequences, use explicit confirmation and appropriate permission checks.

---

9. Native Rust and platform architecture

The primary implementation must be Rust.

Do not turn Pico into a Python-first application.

Do not unnecessarily retain separate C# or Python runtime dependencies when an equivalent reliable native Rust implementation is feasible.

Existing components may be retained when replacing them would introduce unnecessary risk or reduce capability.

Windows

Investigate and implement appropriate native integrations:

- WASAPI.
- Windows Core Audio.
- Windows UI Automation.
- Windows notifications.
- Native window management.
- Global shortcuts.
- Windows process management.
- Windows accessibility.
- Windows startup and lifecycle integration.
- Hardware keyword detection where supported.

Linux

Implement proper integration with:

- PipeWire.
- WirePlumber.
- ALSA.
- D-Bus.
- AT-SPI.
- X11.
- Wayland.
- GNOME.
- KDE.
- systemd where available.

Support both systemd and non-systemd environments through appropriate lifecycle alternatives.

Do not assume that all distributions use the same desktop environment, audio server, package manager or service manager.

Wayland-specific restrictions must be handled honestly. Do not silently depend on X11-only automation mechanisms.

---

10. Distribution and installation

All official releases must be compiled in optimized release mode.

Linux

Produce:

- x86-64 RPM.
- ARM64 RPM.
- x86-64 DEB.
- ARM64 DEB.
- x86-64 AppImage.
- ARM64 AppImage where dependencies and tooling support it.
- x86-64 TAR.GZ.
- ARM64 TAR.GZ.
- install.sh.

The installation script must:

- Detect architecture.
- Detect distribution and package manager.
- Check dependencies.
- Offer installation from source.
- Offer selectable debug or release builds.
- Validate prerequisites.
- Handle installation failures.
- Support clean uninstallation.
- Avoid destructive configuration changes.
- Provide useful diagnostic output.

Do not claim universal Linux support without testing. Clearly document desktop-environment, display-server and audio-stack compatibility.

Windows

Produce:

- Optimized EXE distribution.
- BAT build-from-source script.
- Debug and release build options.
- Dependency validation.
- Installation and uninstall support.
- Configuration preservation.
- Upgrade and rollback support where feasible.

The Windows build script must build the actual project from source rather than download an already compiled binary and pretend to build it.

Release integrity

- Reproducible build configuration.
- Dependency locking.
- Checksums.
- Artifact validation.
- Architecture verification.
- Version consistency.
- Installation tests.
- Upgrade tests.
- Uninstallation tests.
- Release notes.

---

11. Testing — quality gates before builds and commits

The test suite must become substantially more comprehensive.

A successful compilation is not proof of correctness.

Before any full release build or Git commit, run the applicable pre-commit validation gates.

Use the appropriate targeted test, formatting, static-analysis, lint and security checks first. Tests may use their necessary test-build machinery; do not confuse that with authorising a premature full release build.

Never commit a change that has not passed its relevant validation.

Unit tests

Test every important function, parameter validator, state transition, permission decision and error condition.

Integration tests

Test actual interactions between:

- Audio core and platform backends.
- Wake engine and privacy supervisor.
- STT and command router.
- Decision models and tool validation.
- Tool execution and operating-system APIs.
- IPC and desktop UI.
- Audio routing and Bluetooth management.

Property-based testing

Use generated inputs to find:

- Invalid state transitions.
- Malformed tool arguments.
- Unexpected Unicode behaviour.
- Boundary errors.
- Incorrect timeout handling.
- Invalid event sequences.

Fuzz testing

Fuzz:

- IPC parsers.
- Structured tool inputs.
- Configuration loaders.
- Model outputs.
- Audio frame handling.
- Text normalization.
- Command parsers.

Concurrency and race-condition testing

Explicitly test:

- Simultaneous wake events.
- Repeated activation.
- Emergency mute during capture.
- Device removal during recording.
- Audio service restart.
- Model unloading during inference.
- Tool cancellation during execution.
- Duplicate IPC messages.
- Concurrent application switching.
- Clipboard modification during typing.
- Focus changes during text insertion.
- Multiple overlapping commands.
- Sleep and resume during an active session.
- Application shutdown during tool execution.

Security tests

Test:

- Unauthorized tool execution.
- Privilege escalation.
- Malformed model outputs.
- IPC impersonation.
- Replay attacks.
- Permission revocation.
- Unsafe file paths.
- Shell injection.
- Secret leakage.
- Unexpected network transmission.
- Untrusted model and plugin data.

Performance tests

Benchmark:

- Cold startup.
- Warm startup.
- Idle CPU.
- Idle RAM.
- Wake detection latency.
- STT latency.
- TTS latency.
- Deterministic command latency.
- Model inference latency.
- Tool execution latency.
- Memory growth.
- Battery consumption.

End-to-end tests

Build realistic user scenarios and verify actual results.

Examples:

1. Activate Pico and type text into an editor.
2. Search for text on an active webpage.
3. Switch between two running applications.
4. Summarise an actual accessible webpage.
5. Activate privacy mute during a conversation.
6. Disconnect Bluetooth during TTS.
7. Change microphone devices during standby.
8. Interrupt speech synthesis.
9. Run a multi-step workflow with a failure in the middle.
10. Restart Pico and verify that privacy settings remain intact.

Do not claim that every edge case is covered. Maintain a coverage matrix showing what has been tested, what remains untested, and why.

Mandatory pre-commit gate

Before each commit:

1. Inspect the diff.
2. Run formatting checks.
3. Run relevant unit tests.
4. Run relevant integration tests.
5. Run lint and static-analysis checks.
6. Run applicable security checks.
7. Check for accidental secrets and generated files.
8. Verify that documentation matches the implementation.
9. Verify that no unrelated files have changed.
10. Commit only when all applicable gates pass.

Do not bypass failing tests by deleting them, weakening assertions, ignoring errors or hiding failures.

---

12. Performance and resource discipline

Pico must be fast without unnecessarily consuming resources.

Priorities:

- Avoid unnecessary allocations.
- Avoid unnecessary threads.
- Use bounded queues.
- Avoid busy polling.
- Use event-driven processing.
- Avoid repeatedly loading models.
- Unload unused models.
- Use lazy initialisation.
- Avoid unnecessary background services.
- Avoid repeated tool-index scans.
- Avoid running advanced models for basic commands.
- Avoid unnecessary TTS initialisation.
- Avoid unnecessary audio capture.
- Minimise IPC overhead.
- Optimise hot paths only after profiling.

Establish performance baselines before optimisation.

Do not invent benchmark results.

Compare before and after measurements on identical hardware and workloads.

---

13. Documentation

Update all relevant documentation to reflect the actual implementation.

Required documentation:

- README.
- Architecture.
- Installation.
- Linux compatibility.
- Windows compatibility.
- Audio architecture.
- Privacy architecture.
- Wake-word configuration.
- STT and TTS configuration.
- Decision-model architecture.
- Tool development guide.
- Tool permission model.
- Security model.
- Testing guide.
- Build instructions.
- Release instructions.
- Troubleshooting.
- Known limitations.
- Changelog.

Remove obsolete instructions and unsupported feature claims.

Never document a planned capability as an implemented capability.

---

14. Git workflow — incremental commits and final push

Work on the actual primary repository branch after inspecting the current branch state.

Make small, meaningful commits after every independently completed and successfully validated implementation.

Examples:

- "feat(audio): introduce privacy state machine"
- "feat(audio): implement independent device routing"
- "fix(wake): improve single-phrase activation"
- "feat(tools): add execution postcondition verification"
- "feat(ui): redesign Halo interaction states"
- "test(audio): cover device-removal races"

Do not accumulate hundreds of unrelated changes into one final commit.

Do not create commits for incomplete or failing work.

Do not amend or rewrite unrelated historical commits.

Do not discard uncommitted user changes.

Do not force-push.

Final main-branch procedure

Only after the implementation is complete and validated:

1. Check the entire working tree.
2. Confirm all intended changes are committed.
3. Run the complete applicable test suite.
4. Run release-mode builds for supported targets.
5. Verify Linux packages and Windows artifacts.
6. Inspect the complete commit history.
7. Fetch the latest remote state.
8. Check for remote changes and conflicts.
9. Resolve integration issues without losing work.
10. Push the verified commits to "main".
11. Verify that the remote branch contains the intended commits.
12. Verify CI status.
13. Report the final commit hash and push result.

Do not report a successful push unless the remote confirms it.

If any critical test, security check or build fails, do not push an unstable result merely to satisfy the instruction.

---

15. Execution strategy

Work in independently verifiable implementation milestones.

Recommended order:

Milestone 1: Repository audit, architecture mapping and baseline measurements.

Milestone 2: Rust core, deterministic router and privacy enforcement.

Milestone 3: Tool execution reliability and native desktop interaction.

Milestone 4: Windows and Linux audio backends.

Milestone 5: Wake detection, STT, TTS and audio quality.

Milestone 6: Decision-model architecture and advanced orchestration.

Milestone 7: Halo, desktop interface and settings.

Milestone 8: Cross-platform installers and release automation.

Milestone 9: Comprehensive testing, security review and performance optimisation.

Milestone 10: Documentation, final verification and push to main.

Adjust the order when repository dependencies require it, but explain any substantial deviation.

For every milestone:

- State what was discovered.
- State what was implemented.
- Identify changed files.
- Describe tests executed.
- Report actual results.
- Record remaining issues.
- Commit successful work.

Continue autonomously through the implementation rather than stopping after producing a plan.

If an essential external dependency, hardware limitation or unavailable test environment blocks a feature, document it and continue with the remaining work.

---

16. Final acceptance criteria

Pico 2.0 is not ready merely because it launches.

It must demonstrate:

- Single-utterance wake activation.
- Strict privacy mode.
- Hardware wake where supported.
- Physical activation.
- Reliable speech recognition.
- Natural speech synthesis.
- Deterministic basic desktop commands.
- Accurate text insertion into the intended input.
- Actual page search and summarisation.
- Reliable application switching.
- Verified tool execution.
- Safe multi-step orchestration.
- Independent microphone and speaker routing.
- Bluetooth audio preservation.
- Professional Halo interface.
- No nudge functionality.
- Native Windows integration.
- Broad Linux compatibility.
- x86-64 and ARM64 build support.
- Complete release packaging.
- Extensive automated tests.
- Security validation.
- Performance benchmarks.
- Accurate documentation.
- Verified incremental commits.
- Successful final push to main.

---

17. Final reporting requirements

At completion, provide a detailed engineering report containing:

1. Original architecture assessment.
2. Final architecture.
3. All implemented enhancements.
4. The independently discovered enhancement register.
5. Implemented versus deferred features.
6. Windows compatibility.
7. Linux distribution and desktop compatibility.
8. ARM64 and x86-64 build results.
9. STT and TTS benchmark results.
10. Wake-word accuracy results.
11. Tool execution accuracy results.
12. CPU and RAM measurements.
13. Bluetooth audio test results.
14. Security findings and remediation.
15. Test coverage and outstanding gaps.
16. Build and installer results.
17. Documentation updates.
18. Commit-by-commit summary.
19. Final branch and remote verification.
20. Remaining known limitations.

Distinguish measured results from estimates and untested claims.

Do not hide incomplete functionality.

Do not exaggerate reliability.

---

FINAL DIRECTIVE

Build Pico as a serious desktop product.

Prioritise actual correctness over impressive-looking demonstrations.

Prioritise deterministic execution over unnecessary AI inference.

Prioritise native platform integration over fragile generic automation.

Prioritise privacy over convenience when the user has selected a strict privacy mode.

Prioritise verified execution over model-generated claims.

Prioritise maintainability over unnecessary architectural complexity.

The final result should be exceptionally fast, lightweight, intelligent, reliable, visually polished, secure and genuinely useful in everyday desktop workflows.

Do not stop at recommendations. Investigate, implement, test, fix, document, commit incrementally and complete the work.

Only push to github after the entire implementation has passed its applicable acceptance and verification gates.
