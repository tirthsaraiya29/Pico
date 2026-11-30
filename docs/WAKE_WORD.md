# Local Wake Phrase

Pico can keep its microphone capture worker active while withholding speech from the speech-to-text engine until a locally enrolled wake phrase is detected. The wake detector and the rest of the voice pipeline run on the same 16 kHz mono capture stream; the companion UI does not open a second microphone.

## What happens

1. The voice runtime opens the selected input device and normalizes its audio to 16 kHz mono.
2. A small streaming reference matcher processes fixed-size frames. Voice-activity gating rejects silence before wake comparison.
3. A match publishes a \`WakeWordDetected\` event and opens a short activation window.
4. Speech captured inside that window is passed to the configured local STT backend. The leading wake phrase is stripped from the transcript before it is routed as a user command.
5. The authenticated local IPC snapshot signals the desktop companion. It displays the selected activation treatment and returns to its prior visibility and geometry when the activation window expires.

Pico uses a reference-based MFCC/DTW detector with a personal reference file. It does not bundle a pre-trained neural model or download one. Reference matching is compact and local, but is less robust than a well-trained neural wake-word model in noisy environments, with far-field microphones, or across different speakers.

## Enroll your voice

Record **3 to 8 separate WAV recordings** containing only the configured wake phrase. Use the microphone you intend to use with Pico. Make the recordings at slightly different natural distances and speaking volumes, but avoid music, other people speaking, clipping, and long silences.

From a terminal, run the installed CLI **with the Pico installation directory as the working directory** so the relative \`data/wakeword/pico.rpw\` path is consistent with the user service:

### Windows

\`\`\`powershell
Set-Location "$env:LOCALAPPDATA\\Programs\\Pico"
.\\pico-cli.exe --config .\\configs\\pico.toml wakeword enroll C:\\path\\to\\wake-1.wav C:\\path\\to\\wake-2.wav C:\\path\\to\\wake-3.wav
.\\pico-cli.exe --config .\\configs\\pico.toml wakeword status
\`\`\`

### Linux

\`\`\`bash
cd "$HOME/.local/lib/pico"
./pico-cli --config "$HOME/.config/pico/pico.toml" wakeword enroll "$HOME/recordings/wake-1.wav" "$HOME/recordings/wake-2.wav" "$HOME/recordings/wake-3.wav"
./pico-cli --config "$HOME/.config/pico/pico.toml" wakeword status
\`\`\`

The personal reference is written to \`data/wakeword/pico.rpw\` beneath the installation directory. On Unix, the file is restricted to the current user (\`0600\`). The recordings remain at their original locations; Pico does not upload them.

## Thresholds

The default reference thresholds are starting points, not universal accuracy guarantees:

- \`threshold = 0.58\`: the individual match threshold.
- \`averaged_threshold = 0.22\`: early average-score threshold; it must remain below the individual threshold.
- \`activation_window_seconds = 10\`: maximum follow-up speech window after a match.

The thresholds must be calibrated with an evaluation set containing both positive recordings and negative speech/noise from the real room and microphone. Raising thresholds tends to reduce false activations at the cost of missed wake phrases; lowering them has the opposite trade-off. No false-accept rate, false-reject rate, or acoustic hardware benchmark is claimed until that evaluation has been run.

## Disable wake gating

Set \`enabled = false\` under \`[voice.wake_word]\` in the configuration to return to the existing voice-activity-to-STT flow. With wake gating enabled but no valid enrolled reference, Pico deliberately does **not** send arbitrary background speech to STT; the CLI reports the missing model and the detector is marked not ready.

## Presentation modes

The desktop preference persists in its companion state:

- **Nudge**: a compact top-centred panel with a restrained listening indicator.
- **Halo**: a circular listening treatment with thin transparent accent strips along the current display's perimeter.

The overlays are local desktop windows; they do not capture the screen or inject content into other applications. The current halo implementation targets the primary/current monitor rather than every connected display.

## Startup and privacy

The installers register a least-privilege, per-user startup mechanism. Windows uses Task Scheduler at the current user's logon; Linux uses a \`systemd --user\` service and desktop-session autostart entry. These start after the user session begins, not before the login screen: the microphone and user audio stack are intentionally kept out of a privileged system service.

Wake processing is on-device. Audio is not transmitted to a remote wake service. After wake activation, any configured STT backend is still responsible for recognition; configure a local STT backend and model if you require fully offline command transcription.
