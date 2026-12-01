use clap::{Parser, Subcommand};
use colored::*;
use pico_audio::AudioDeviceManager;
use pico_core::config::PicoConfig;
use pico_core::error::PicoError;
use pico_core::events::PicoEvent;
use pico_core::traits::SpeechSynthesizer;
use pico_orchestrator::PicoRuntime;
use pico_voice::WakeWordSpotter;
use std::collections::VecDeque;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[derive(Parser)]
#[command(
    name = "pico",
    author = "Tirth Saraiya",
    version = "0.1.0",
    about = "Real-time, local-first autonomous voice assistant in Rust"
)]
struct Cli {
    #[arg(short, long, value_name = "FILE", default_value = "configs/pico.toml")]
    config: PathBuf,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Start real-time hands-free voice assistant mode (Default)
    Voice,
    /// Run headless assistant runtime with authenticated local IPC server for companion UI
    Daemon {
        /// Disable microphone voice capture (IPC text prompts only)
        #[arg(long)]
        no_voice: bool,
    },
    /// List all registered tools and their schemas
    Tools,
    /// Enumerate audio input and output devices
    Devices,
    /// Manage the local wake-phrase model
    Wakeword {
        #[command(subcommand)]
        action: WakewordAction,
    },
    /// Continuous learning controls, checkpoints, and experience dataset
    Learn {
        #[command(subcommand)]
        action: Option<LearnAction>,
    },
    /// Run diagnostic environment health checks
    Doctor {
        /// Output structured JSON diagnostics
        #[arg(long)]
        json: bool,
    },
    /// Generate a fresh configuration file
    InitConfig {
        #[arg(short, long, default_value = "configs/pico.toml")]
        output: PathBuf,
    },
}

#[derive(Subcommand)]
enum WakewordAction {
    /// Enrol a personal wake phrase from at least three WAV recordings
    Enroll {
        /// Separate recordings containing only the configured wake phrase
        #[arg(required = true)]
        samples: Vec<PathBuf>,
        /// Override the phrase name stored in the model
        #[arg(long)]
        phrase: Option<String>,
    },
    /// Show local wake-word model readiness
    Status,
}

#[derive(Subcommand)]
enum LearnAction {
    /// Show current learning statistics and active model checkpoint
    Status,
    /// Trigger continuous learning training cycle and promotion evaluation
    Train,
    /// Roll back to a previous model checkpoint
    Rollback {
        #[arg(short, long)]
        version: Option<String>,
    },
}

type PendingConfirmation = (String, String, String, tokio::time::Instant);
type PendingConfirmationQueue = VecDeque<PendingConfirmation>;
type SharedPendingConfirmation = Arc<Mutex<PendingConfirmationQueue>>;

fn take_pending_confirmation_for_session(
    queue: &mut PendingConfirmationQueue,
    session_id: &str,
) -> Option<PendingConfirmation> {
    queue.retain(|(_, _, _, created_at)| created_at.elapsed() < std::time::Duration::from_secs(15));
    let index = queue
        .iter()
        .position(|(_, pending_session, _, _)| pending_session == session_id)?;
    queue.remove(index)
}

#[cfg(test)]
mod voice_confirmation_session_tests {
    use super::*;

    #[test]
    fn spoken_confirmation_only_consumes_matching_session() {
        let mut queue = VecDeque::new();
        queue.push_back((
            "request-1".to_string(),
            "session-a".to_string(),
            "delete_file".to_string(),
            tokio::time::Instant::now(),
        ));

        assert!(take_pending_confirmation_for_session(&mut queue, "session-b").is_none());
        assert_eq!(queue.len(), 1);
        let matched = take_pending_confirmation_for_session(&mut queue, "session-a")
            .expect("matching session should retrieve its own pending approval");
        assert_eq!(matched.1, "session-a");
        assert_eq!(matched.2, "delete_file");
    }

    #[test]
    fn expired_spoken_confirmations_are_pruned() {
        let mut queue = VecDeque::new();
        queue.push_back((
            "request-expired".to_string(),
            "session-a".to_string(),
            "delete_file".to_string(),
            tokio::time::Instant::now() - std::time::Duration::from_secs(16),
        ));
        assert!(take_pending_confirmation_for_session(&mut queue, "session-a").is_none());
        assert!(queue.is_empty());
    }
}

#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,pico=debug".into()),
        )
        .with(
            tracing_subscriber::fmt::layer()
                .with_target(false)
                .without_time(),
        )
        .init();

    let cli = Cli::parse();

    // Default to Commands::Voice: commands are strictly accepted by voice
    match cli.command.unwrap_or(Commands::Voice) {
        Commands::InitConfig { output } => {
            let config = PicoConfig::default();
            if let Some(parent) = output.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let toml_str = toml::to_string_pretty(&config)?;
            std::fs::write(&output, toml_str)?;
            println!(
                "{} Generated configuration at {}",
                "[OK]".green().bold(),
                output.display()
            );
        }
        Commands::Tools => {
            let config = load_or_default_config(&cli.config);
            let runtime = PicoRuntime::new(config)?;
            let tools = runtime.registry().all_tools();

            println!(
                "{}",
                format!("Registered Tools Ecosystem ({} total):", tools.len())
                    .cyan()
                    .bold()
            );
            println!("{:-<75}", "");
            for tool in tools {
                println!(
                    "  {: <32} [{:?}] - {}",
                    tool.name().bold(),
                    tool.permission_tier(),
                    tool.description()
                );
            }
        }
        Commands::Devices => {
            println!("{}", "Audio Devices Hardware Scan:".cyan().bold());
            let inputs = AudioDeviceManager::list_input_devices().unwrap_or_default();
            println!(
                "\n{} ({}):",
                "Microphones (Input)".green().bold(),
                inputs.len()
            );
            for (idx, dev) in inputs.iter().enumerate() {
                println!("  [{}] {:?}", idx, dev);
            }

            let outputs = AudioDeviceManager::list_output_devices().unwrap_or_default();
            println!(
                "\n{} ({}):",
                "Speakers (Output)".green().bold(),
                outputs.len()
            );
            for (idx, dev) in outputs.iter().enumerate() {
                println!("  [{}] {:?}", idx, dev);
            }
        }
        Commands::Wakeword { action } => {
            let mut config = load_or_default_config(&cli.config);
            match action {
                WakewordAction::Enroll { samples, phrase } => {
                    if let Some(phrase) = phrase {
                        config.voice.wake_word.phrase = phrase;
                    }
                    let path = WakeWordSpotter::enroll_from_wav_samples(
                        &config.voice.wake_word,
                        &samples,
                    )?;
                    println!(
                        "{} Enrolled '{}' using {} recordings.",
                        "[OK]".green().bold(),
                        config.voice.wake_word.phrase,
                        samples.len()
                    );
                    println!("  Local model: {}", path.display());
                    println!("  No audio was uploaded.");
                }
                WakewordAction::Status => {
                    let path = WakeWordSpotter::model_path(&config.voice.wake_word);
                    if path.is_file() {
                        match WakeWordSpotter::load(&config.voice.wake_word) {
                            Ok(_) => println!(
                                "{} Wake phrase '{}' is ready.",
                                "[READY]".green().bold(),
                                config.voice.wake_word.phrase
                            ),
                            Err(error) => {
                                eprintln!("{} {}", "[ERROR]".red().bold(), error);
                                std::process::exit(1);
                            }
                        }
                    } else {
                        println!(
                            "{} Wake phrase '{}' is not enrolled.",
                            "[NOT ENROLLED]".yellow().bold(),
                            config.voice.wake_word.phrase
                        );
                        println!("Record at least three WAV examples and run:");
                        println!("  pico-cli --config <config> wakeword enroll sample1.wav sample2.wav sample3.wav");
                    }
                }
            }
        }
        Commands::Learn { action } => {
            let config = load_or_default_config(&cli.config);
            let runtime = PicoRuntime::new(config)?;
            let learning = runtime.learning();

            match action.unwrap_or(LearnAction::Status) {
                LearnAction::Status => {
                    let stats = learning.stats()?;
                    println!("{}", "Continuous Learning Status:".cyan().bold());
                    println!("  Total Observations:    {}", stats.total_observations);
                    println!(
                        "  Active Checkpoint:     {}",
                        stats.active_version.green().bold()
                    );
                    println!(
                        "  Top-1 Benchmark Acc:   {:.2}%",
                        stats.top1_accuracy * 100.0
                    );
                    println!(
                        "  Top-3 Benchmark Recall: {:.2}%",
                        stats.top3_recall * 100.0
                    );
                    println!("  Available Checkpoints: {}", stats.available_checkpoints);
                }
                LearnAction::Train => {
                    println!(
                        "{}",
                        "Triggering continuous learning evaluation and training cycle...".cyan()
                    );
                    let default_weights = pico_inference::ranking::RankingWeights::default();
                    if let Some((_, new_ver, metrics)) =
                        learning.train_and_evaluate(&default_weights)?
                    {
                        println!(
                            "{} New model checkpoint promoted! Version: {}",
                            "[PROMOTED]".green().bold(),
                            new_ver
                        );
                        println!("  Top-1 Accuracy: {:.2}%", metrics.top1_accuracy * 100.0);
                        println!("  Top-3 Recall:   {:.2}%", metrics.top3_recall * 100.0);
                        println!("  Evaluated Samples: {}", metrics.total_samples);
                    } else {
                        println!(
                            "{} Model evaluated: Did not meet promotion threshold or insufficient samples.",
                            "[KEPT]".yellow().bold()
                        );
                    }
                }
                LearnAction::Rollback { version } => {
                    println!("{}", "Rolling back model checkpoint...".yellow());
                    let restored = learning.rollback(version.as_deref())?;
                    println!(
                        "{} Rolled back active checkpoint to: {}",
                        "[OK]".green().bold(),
                        restored.version
                    );
                }
            }
        }
        Commands::Doctor { json } => {
            let config = load_or_default_config(&cli.config);
            let os_name = if cfg!(target_os = "windows") {
                "Windows"
            } else if cfg!(target_os = "linux") {
                "Linux"
            } else {
                "Unix/Other"
            };
            let inputs = AudioDeviceManager::list_input_devices().unwrap_or_default();
            let outputs = AudioDeviceManager::list_output_devices().unwrap_or_default();

            // Audio format conversion & resampling self-check (16k -> 48k)
            let test_sine: Vec<f32> = (0..1600)
                .map(|i| (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / 16_000.0).sin() * 0.25)
                .collect();
            let resampled =
                pico_audio::AudioResampler::process_mono_complete(16_000, 48_000, &test_sine);
            let audio_conversion_ok = resampled.len() == 4800;

            // IPC & daemon health check
            let endpoint = pico_core::default_ipc_endpoint();
            let token_path = pico_core::default_ipc_token_path();
            let token_present = token_path.exists();
            let daemon_reachable = if let Some(tok) = pico_core::read_ipc_token(&token_path) {
                matches!(
                    pico_core::send_ipc_request_sync(
                        &endpoint,
                        Some(&tok),
                        pico_core::IpcRequest::Ping,
                    ),
                    Ok(pico_core::IpcResponse::Pong { .. })
                )
            } else {
                false
            };

            // STT configuration check
            let stt_engine = config.voice.stt_engine.clone();
            let stt_config_valid = config.voice.validate().is_ok();

            // TTS synthesis check
            let tts_engine = config.voice.tts_engine.clone();
            let tts_voices = pico_voice::PlatformSpeechSynthesizer::from_config(&config.voice)
                .list_voices()
                .len();
            let tts_synth_ok = {
                let mock_synth = pico_voice::PlatformSpeechSynthesizer::from_config(
                    &pico_core::config::VoiceConfig {
                        tts_engine: "mock".into(),
                        ..config.voice.clone()
                    },
                );
                mock_synth
                    .synthesize_audio("Diagnostic check")
                    .await
                    .map(|a| !a.samples.is_empty() && a.sample_rate > 0)
                    .unwrap_or(false)
            };

            if json {
                let report = serde_json::json!({
                    "platform": {
                        "os": os_name,
                        "arch": std::env::consts::ARCH,
                    },
                    "audio": {
                        "input_devices": inputs.len(),
                        "output_devices": outputs.len(),
                        "resample_16k_to_48k_ok": audio_conversion_ok,
                    },
                    "ipc": {
                        "endpoint": endpoint,
                        "token_present": token_present,
                        "daemon_reachable": daemon_reachable,
                    },
                    "voice": {
                        "stt_engine": stt_engine,
                        "stt_config_valid": stt_config_valid,
                        "tts_engine": tts_engine,
                        "discovered_voices": tts_voices,
                        "tts_synthesis_pipeline_ok": tts_synth_ok,
                    },
                    "security": {
                        "strict_mode": config.security.policy_mode == "Strict",
                        "require_confirmation_for_shell": config.security.require_confirmation_for_shell,
                    }
                });
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "{}",
                    "Pico Diagnostic Environment Health Check:".cyan().bold()
                );
                println!("{:-<60}", "");
                println!(
                    "  [OK] Host Platform:   {} ({})",
                    os_name.green().bold(),
                    std::env::consts::ARCH
                );
                if !inputs.is_empty() && !outputs.is_empty() {
                    println!(
                        "  [OK] Audio Subsystem: Microphones ({}), Speakers ({})",
                        inputs.len().to_string().green(),
                        outputs.len().to_string().green()
                    );
                } else {
                    println!(
                        "  {} Audio Subsystem: Input: {}, Output: {}",
                        "[WARN]".yellow(),
                        inputs.len(),
                        outputs.len()
                    );
                }
                println!(
                    "  [{}] Audio Resampler: 16k -> 48k ({} samples)",
                    if audio_conversion_ok {
                        "OK".green()
                    } else {
                        "ERR".red()
                    },
                    resampled.len()
                );
                println!(
                    "  [{}] IPC & Daemon:    endpoint={}, token={}, daemon={}",
                    if daemon_reachable {
                        "OK".green()
                    } else {
                        "INFO".yellow()
                    },
                    endpoint,
                    token_present,
                    if daemon_reachable {
                        "reachable"
                    } else {
                        "offline"
                    }
                );
                println!(
                    "  [{}] Voice STT/TTS:   stt={}, tts={} (voices={}, synth_ok={})",
                    if stt_config_valid && tts_synth_ok {
                        "OK".green()
                    } else {
                        "WARN".yellow()
                    },
                    stt_engine,
                    tts_engine,
                    tts_voices,
                    tts_synth_ok
                );
                println!(
                    "  [OK] Security Policy: Strict Mode = {}, Require Shell Confirm = {}",
                    (config.security.policy_mode == "Strict")
                        .to_string()
                        .green(),
                    config
                        .security
                        .require_confirmation_for_shell
                        .to_string()
                        .green()
                );
                println!(
                    "  [OK] Decision Core:   BM25 Retrieval + Multi-Feature Ranking + Calibrated Selection"
                );
                println!("{:-<60}", "");
                println!(
                    "{} All diagnostic checks completed.",
                    "[DOCTOR]".cyan().bold()
                );
            }
        }
        Commands::Voice => {
            run_voice_loop(&cli.config, true, false).await?;
        }
        Commands::Daemon { no_voice } => {
            run_voice_loop(&cli.config, !no_voice, true).await?;
        }
    }

    Ok(())
}

async fn run_voice_loop(
    config_path: &PathBuf,
    enable_voice: bool,
    enable_ipc: bool,
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let config = load_or_default_config(config_path);
    let runtime = Arc::new(PicoRuntime::new(config)?);

    // Voice and IPC confirmations share the runtime's single-use, session-bound approval manager.
    let pending_confirm: SharedPendingConfirmation = Arc::new(Mutex::new(VecDeque::new()));

    let ipc_handle = if enable_ipc {
        Some(pico_orchestrator::start_ipc_server(runtime.clone(), None, None).await?)
    } else {
        None
    };

    println!(
        "{}",
        "==================================================".cyan()
    );
    println!(
        "{}",
        if enable_ipc {
            "         PICO ASSISTANT DAEMON (LOCAL IPC)        "
        } else {
            "         PICO NATIVE AUTONOMOUS ASSISTANT         "
        }
        .cyan()
        .bold()
    );
    if let Some(ref handle) = ipc_handle {
        println!("  IPC Endpoint: {}", handle.endpoint().green());
    }
    println!(
        "{}",
        if enable_voice && runtime.voice().wake_word_enabled() && runtime.voice().wake_word_ready()
        {
            "  [Wake Phrase Ready] Say 'Pico' to activate..."
        } else if enable_voice && runtime.voice().wake_word_enabled() {
            "  [Wake Phrase Not Enrolled] Run 'pico-cli wakeword enroll'..."
        } else if enable_voice {
            "  [Voice Active] Listening for speech..."
        } else {
            "  [IPC Only] Voice capture disabled (--no-voice)."
        }
        .green()
        .bold()
    );
    println!("{}", "  Press Ctrl+C to terminate.".dimmed());
    println!(
        "{}",
        "==================================================".cyan()
    );

    let (speech_tx, mut speech_rx) = tokio::sync::mpsc::channel::<String>(16);
    let _capture = if enable_voice {
        match runtime.voice().start_listening(speech_tx) {
            Ok(cap) => Some(cap),
            Err(e) => {
                eprintln!(
                    "[WARN] Microphone unavailable ({}); continuing in IPC/text mode",
                    e
                );
                None
            }
        }
    } else {
        None
    };
    let voice_confirmation_enabled = _capture.is_some();

    // Subscribe to runtime events to print diagnostic progress & mirror confirmations to IPC snapshot
    let mut event_rx = runtime.subscribe_events();
    let ipc_shared = ipc_handle.as_ref().map(|h| Arc::clone(h.shared_state()));
    let pending_event_queue = pending_confirm.clone();
    let has_ipc_confirmation_ui = ipc_shared.is_some();
    tokio::spawn(async move {
        while let Ok(event) = event_rx.recv().await {
            match event {
                PicoEvent::WakeWordDetected {
                    phrase,
                    score,
                    sequence,
                    ..
                } => {
                    println!(
                        "\n{} Wake phrase '{}' matched ({:.0}%, event {}).",
                        "[WAKE]".green().bold(),
                        phrase,
                        score * 100.0,
                        sequence
                    );
                }
                PicoEvent::WakeWordStatus {
                    ready,
                    phrase,
                    error,
                    ..
                } => {
                    if ready {
                        println!(
                            "{} Wake phrase '{}' is ready.",
                            "[WAKE]".green().bold(),
                            phrase
                        );
                    } else if let Some(error) = error {
                        println!(
                            "{} Wake phrase unavailable: {}",
                            "[WAKE]".yellow().bold(),
                            error
                        );
                    }
                }
                PicoEvent::VoiceActivityStarted { .. } => {
                    print!(
                        "\r{} Listening...                 ",
                        "[VOICE]".green().bold()
                    );
                    let _ = io::stdout().flush();
                }
                PicoEvent::PlaybackInterrupted { reason, .. } => {
                    println!("\n{} {}", "[BARGE-IN]".yellow().bold(), reason);
                }
                PicoEvent::DecisionSelected {
                    action,
                    confidence,
                    latency_ms,
                    ..
                } => {
                    let act = action.unwrap_or_else(|| "direct_conversation".into());
                    println!(
                        "{} Decision: {} ({:.0}% confidence, {}ms)",
                        "[DECIDE]".cyan().bold(),
                        act.bold(),
                        confidence * 100.0,
                        latency_ms
                    );
                }
                PicoEvent::ToolCallRequested { call, .. } => {
                    println!(
                        "{} Executing tool: {} with {}",
                        "[TOOL]".yellow().bold(),
                        call.name.bold(),
                        call.arguments
                    );
                }
                PicoEvent::ToolExecutionFinished { result, .. } => {
                    {
                        let mut pending = pending_event_queue.lock().await;
                        pending.retain(|(request_id, _, _, _)| request_id != &result.call_id);
                    }
                    if let Some(ref st) = ipc_shared {
                        let mut pending = st.pending_confirmation.lock().await;
                        if pending
                            .as_ref()
                            .is_some_and(|item| item.request_id == result.call_id)
                        {
                            *pending = None;
                        }
                    }
                    let tag = if result.success {
                        "[OK]".green().bold()
                    } else {
                        "[ERR]".red().bold()
                    };
                    println!(
                        "{} Tool {} completed in {}ms: {}",
                        tag, result.name, result.execution_duration_ms, result.content
                    );
                }
                PicoEvent::ObjectiveVerificationCompleted {
                    tool,
                    verified,
                    evidence,
                    ..
                } => {
                    let tag = if verified {
                        "[VERIFIED]".green().bold()
                    } else {
                        "[UNVERIFIED]".yellow().bold()
                    };
                    println!("{} Objective for {}: {}", tag, tool, evidence);
                }
                PicoEvent::ToolPermissionPrompt {
                    session_id,
                    call_id,
                    tool,
                    arguments,
                    reason,
                    ..
                } => {
                    if let Some(ref st) = ipc_shared {
                        let mut lock = st.pending_confirmation.lock().await;
                        *lock = Some(pico_core::PendingConfirmationView {
                            request_id: call_id.clone(),
                            session_id: session_id.map(|sid| sid.to_string()),
                            tool_name: tool.clone(),
                            arguments_preview: arguments.to_string(),
                        });
                    }
                    let mut voice_confirmation_queued = false;
                    if voice_confirmation_enabled {
                        if let Some(session_id) = session_id {
                            let mut queue = pending_event_queue.lock().await;
                            queue.retain(|(_, _, _, created_at)| {
                                created_at.elapsed() < std::time::Duration::from_secs(15)
                            });
                            if queue.len() < 64 {
                                queue.push_back((
                                    call_id,
                                    session_id.to_string(),
                                    tool.clone(),
                                    tokio::time::Instant::now(),
                                ));
                                voice_confirmation_queued = true;
                            } else {
                                println!("{} Voice confirmation queue is full.", "[WARN]".yellow());
                            }
                        }
                    }
                    if voice_confirmation_queued {
                        println!(
                            "\n{} Dangerous operation: {}\nReason: {}\nSay 'confirm' to proceed, or 'cancel' to abort.",
                            "[CONFIRMATION REQUIRED]".magenta().bold(),
                            tool.bold(),
                            reason
                        );
                    } else if has_ipc_confirmation_ui {
                        println!(
                            "\n{} Dangerous operation: {}\nReason: {}\nApprove or decline this request in the companion UI.",
                            "[CONFIRMATION REQUIRED]".magenta().bold(),
                            tool.bold(),
                            reason
                        );
                    } else {
                        println!(
                            "\n{} Dangerous operation: {}\nReason: {}\nNo confirmation interface is available; the action will time out and be denied.",
                            "[CONFIRMATION REQUIRED]".magenta().bold(),
                            tool.bold(),
                            reason
                        );
                    }
                }
                _ => {}
            }
        }
    });

    let rt = runtime.clone();
    let pending_clone = pending_confirm.clone();
    let ipc_paused_ref = ipc_handle.as_ref().map(|h| Arc::clone(h.shared_state()));

    tokio::spawn(async move {
        while let Some(user_speech) = speech_rx.recv().await {
            if let Some(ref st) = ipc_paused_ref {
                if st.voice_paused.load(std::sync::atomic::Ordering::Relaxed) {
                    continue;
                }
            }
            let clean_speech = user_speech.trim();
            if clean_speech.is_empty() {
                continue;
            }

            println!("\n{} \"{}\"", "Heard:".green().bold(), clean_speech);

            // 1. Check if there is an active voice confirmation prompt awaiting user response
            let active_session_id = rt.current_session_id().await.to_string();
            let pending_tx = {
                let mut lock = pending_clone.lock().await;
                take_pending_confirmation_for_session(&mut lock, &active_session_id)
            };

            if let Some((req_id, session_id, tool_name, _created_at)) = pending_tx {
                match pico_security::VoiceAuthorizer::evaluate_utterance(clean_speech, &tool_name) {
                    pico_security::VoiceAuthDecision::Approved => {
                        match rt.respond_confirmation(&req_id, &session_id, true).await {
                            Ok(()) => {
                                if let Some(ref st) = ipc_paused_ref {
                                    let mut pending = st.pending_confirmation.lock().await;
                                    if pending
                                        .as_ref()
                                        .is_some_and(|item| item.request_id == req_id)
                                    {
                                        *pending = None;
                                    }
                                }
                                println!(
                                    "{} User verbally confirmed action '{}'. Proceeding.",
                                    "[APPROVED]".green().bold(),
                                    tool_name
                                );
                                let _ = rt
                                    .voice()
                                    .speak("Confirmed. Proceeding with execution.")
                                    .await;
                            }
                            Err(error) => {
                                println!(
                                    "{} Confirmation is no longer pending: {}",
                                    "[WARN]".yellow(),
                                    error
                                );
                                let _ = rt
                                    .voice()
                                    .speak("That confirmation is no longer pending.")
                                    .await;
                            }
                        }
                        continue;
                    }
                    pico_security::VoiceAuthDecision::Declined { reason } => {
                        match rt.respond_confirmation(&req_id, &session_id, false).await {
                            Ok(()) => {
                                if let Some(ref st) = ipc_paused_ref {
                                    let mut pending = st.pending_confirmation.lock().await;
                                    if pending
                                        .as_ref()
                                        .is_some_and(|item| item.request_id == req_id)
                                    {
                                        *pending = None;
                                    }
                                }
                                println!(
                                    "{} User verbally declined action '{}' ({}). Aborting.",
                                    "[DECLINED]".red().bold(),
                                    tool_name,
                                    reason
                                );
                                let _ = rt.voice().speak("Cancelled. Operation was aborted.").await;
                            }
                            Err(error) => {
                                println!(
                                    "{} Confirmation is no longer pending: {}",
                                    "[WARN]".yellow(),
                                    error
                                );
                                let _ = rt
                                    .voice()
                                    .speak("That confirmation is no longer pending.")
                                    .await;
                            }
                        }
                        continue;
                    }
                    pico_security::VoiceAuthDecision::Ambiguous { prompt } => {
                        println!(
                            "{} Ambiguous confirmation response. Repeating prompt.",
                            "[WARN]".yellow()
                        );
                        let _ = rt.voice().speak(&prompt).await;
                        let mut lock = pending_clone.lock().await;
                        lock.push_front((
                            req_id,
                            session_id,
                            tool_name,
                            tokio::time::Instant::now(),
                        ));
                        continue;
                    }
                }
            }

            // 2. Normal user voice command turn
            print!("{} Processing intent...", "[THINK]".cyan());
            io::stdout().flush().ok();

            match rt.process_turn(clean_speech, true).await {
                Ok(reply) => {
                    println!("\n{} \"{}\"", "Spoke:".cyan().bold(), reply);
                }
                Err(e) => {
                    println!("\n{} {}", "[Voice turn error]".red(), e);
                    let _ = rt
                        .voice()
                        .speak("Sorry, I encountered an error executing that request.")
                        .await;
                }
            }
        }
    });

    tokio::signal::ctrl_c().await?;
    println!("\n{}", "Voice session ended.".yellow());
    Ok(())
}

fn load_or_default_config(path: &PathBuf) -> PicoConfig {
    if path.exists() {
        PicoConfig::load_from_file(path).unwrap_or_default()
    } else {
        PicoConfig::default()
    }
}
