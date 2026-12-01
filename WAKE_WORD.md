# Local Neural Wake Phrase

Pico no longer requires personal WAV recordings or per-user wake-model training. It uses a pretrained streaming Zipformer keyword-spotting model and tokenizes the configured phrase locally. A fresh installation can detect the default phrase, "Pico", without collecting a voice profile.

## Runtime

- Detector: Sherpa-ONNX streaming Zipformer keyword spotter, 3.3M-parameter GigaSpeech model, quantized INT8 CPU inference
- Language: English only for the bundled model
- Audio: one 16 kHz mono capture stream shared with VAD; there is no second microphone capture
- Privacy: wake audio remains on the device. The model archive is fetched once over HTTPS during installation; audio is never sent to the model host
- Activation: a successful wake event opens the configured follow-up speech window (10 seconds by default). Speech is then passed to the selected STT backend

The model supports custom English keywords, so changing the wake phrase does not require recording or retraining a personal model. The phrase must use English ASCII letters, digits, spaces or apostrophes and contain no more than five words.

## First-run setup

The Windows and Linux installers create a private Python virtual environment under the Pico installation directory and install the pinned Sherpa-ONNX CPU runtime. The installer downloads and validates the pretrained model before enabling the per-user daemon, so first login does not block on model acquisition.

To initialise or verify the runtime manually:

### Windows

    Set-Location "$env:LOCALAPPDATA\Programs\Pico"
    .\pico-cli.exe --config .\configs\pico.toml wakeword setup
    .\pico-cli.exe --config .\configs\pico.toml wakeword status

### Linux

    cd "$HOME/.local/lib/pico"
    ./pico-cli --config "$HOME/.config/pico/pico.toml" wakeword setup
    ./pico-cli --config "$HOME/.config/pico/pico.toml" wakeword status

The model is stored below the configured wake-word model directory (default: data/wakeword/sherpa-kws). Existing legacy .rpw reference files are left untouched; old config paths ending in .rpw are mapped to a separate sherpa-kws directory.

## Threshold behaviour

The default keyword trigger threshold is 0.25. It is an engine threshold, not a probability calibrated for your room or a guarantee of accuracy. Raising it makes the detector more conservative and can reduce false activations, but can also miss genuine wake phrases. Lowering it tends to improve recall while increasing false activations.

No 100% accuracy claim is made. Reliable false-accept and false-reject rates require a labelled test set with positive wake utterances and negative speech/noise recorded on the actual microphones and in the rooms being evaluated. Threshold tuning should be based on that test set, not on a single demonstration.

The old averaged_threshold setting remains readable so existing configuration files continue to load; neural keyword spotting does not use it.

## Using Pico

1. Start Pico through the installed launcher or the per-user startup service.
2. Confirm the desktop companion's Voice tab reports READY.
3. Say "Pico" naturally.
4. Speak the command during the follow-up window, for example: "open Firefox" or "set a timer for ten minutes".
5. The companion's Nudge or Halo treatment indicates the wake activation. The runtime routes the resulting transcript through Pico's normal intent, policy, execution and verification pipeline.

The Voice tab shows daemon and microphone state, the configured phrase, detector identity, language and the local signal path. It does not claim a recognition confidence score: the underlying keyword event is a thresholded match, not a calibrated probability.

## Troubleshooting

- MODEL SETUP REQUIRED: run the setup command above while online, then restart the per-user daemon.
- Worker/runtime error: run the setup command again and inspect the daemon journal on Linux or the scheduled task output on Windows.
- No wake response: verify the correct microphone is selected, the device is not muted, the phrase is spoken in English, and the Voice tab reports READY.
- False activations or missed wakes: adjust threshold in the [voice.wake_word] configuration section in small increments, then restart Pico. Record and compare real positive and negative trials before accepting a change.
- No microphone before login: intentional. Pico runs in the signed-in user's session, not as a privileged pre-login system service.

## Startup and privacy

Windows uses a least-privilege Scheduled Task at the current user's logon. Linux uses a systemd --user service and desktop-session autostart entry. These start after the user session begins so microphone and desktop audio access remain in the logged-in user's security context.

The wake spotter runs locally on CPU. The service does not upload microphone frames, record enrollment samples or build a personal voiceprint. The model download is the only network activity belonging to wake-word setup. The following STT backend is separately configured; choose a local STT backend and model if fully offline command transcription is required.
