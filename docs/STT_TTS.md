# Speech-to-Text (STT) & Text-to-Speech (TTS)

Local LLM inference is intentionally out of scope. Transcript cleanup runs deterministically inside the STT stage.

## Streaming STT & DictationCleanup (`crates/pico-stt` & `crates/pico-voice`)

- **Two-Stage Streaming:** `StreamingSttSession` accumulates 16 kHz audio chunks and emits live partial transcripts while detecting speech endpoints via `SilenceEndpointDetector`.
- **DictationCleanup:** Final transcripts pass through `DictationCleanup` and `TranscriptPostProcessor` to strip filler words (`um`, `uh`, `like`), resolve inline self-corrections (for example, `"Monday, oh actually no, Tuesday"` becomes `"Tuesday"`), apply sentence capitalization, punctuation, and custom proper-noun replacements before `type <text>` insertion.
- **Multilingual Support:** Configurable language tag passed to `StreamingSttBackend`.
- **Lazy Lifecycle:** `LazyModelLifecycle` tracks last-used timestamps for idle model unloading.

## Streaming TTS & Barge-In (`crates/pico-tts` & `crates/pico-voice`)

- **Pronunciation Dictionary & Chunking:** `PronunciationDictionary` expands acronyms and technical terms (`WASAPI`, `AT-SPI`, `CLI`, `IPC`), and `split_streaming_sentences` synthesizes sentence-by-sentence for low first-audio latency.
- **Immediate Barge-In:** `BargeInController` uses an atomic `epoch` counter. Any `BargeInTrigger` (`VoiceActivity`, `WakeWord`, `Hotkey`, `UiClick`) invalidates the active epoch immediately so queued chunks are discarded without playing stale audio.
