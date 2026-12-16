# Speech-to-Text (STT) & Text-to-Speech (TTS)

## Streaming STT (`crates/pico-stt` & `crates/pico-voice`)

- **Streaming & Endpointing:** `StreamingSttSession` accumulates 16 kHz audio chunks, detects speech endpoints via `SilenceEndpointDetector`, and applies `TranscriptPostProcessor` (sentence capitalization, question/statement punctuation, custom proper-noun dictionary).
- **Multilingual Support:** Configurable language tag passed to `StreamingSttBackend`.
- **Lazy Lifecycle:** `LazyModelLifecycle` tracks last-used timestamps for idle model unloading.

## Streaming TTS & Barge-In (`crates/pico-tts` & `crates/pico-voice`)

- **Pronunciation Dictionary & Chunking:** `PronunciationDictionary` expands acronyms/technical terms (`WASAPI`, `AT-SPI`, `CLI`, `IPC`) and `split_streaming_sentences` synthesizes sentence-by-sentence for low first-audio latency.
- **Immediate Barge-In:** `BargeInController` uses an atomic `epoch` counter. Any `BargeInTrigger` (`VoiceActivity`, `WakeWord`, `Hotkey`, `UiClick`) invalidates the active epoch immediately so queued chunks are discarded without playing stale audio.
