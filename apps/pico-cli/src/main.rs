use clap::{Parser, Subcommand};
use pico_core::config::PicoConfig;
use pico_core::events::PicoEvent;
use pico_core::ipc::{
    default_ipc_endpoint, default_ipc_token_path, read_ipc_token, send_ipc_request_sync,
    IpcRequest, IpcResponse,
};
use pico_orchestrator::PicoRuntime;
use pico_voice::WakeWordSpotter;
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::{error, info, warn};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[derive(Parser)]
#[command(
    name = "pico",
    author = "Tirth Saraiya",
    version = "0.1.0",
    about = "Local-first wake-word & assistant daemon for Pico"
)]
struct Cli {
    /// Path to configuration file
    #[arg(short, long, value_name = "FILE")]
    config: Option<PathBuf>,

    /// Run in foreground and stream real-time logs to the console
    #[arg(long)]
    log: bool,

    /// Internal flag for detached background daemon worker
    #[arg(long = "_worker", hide = true)]
    worker: bool,

    /// Download and verify the local wake-word model (used by installers)
    #[arg(long = "setup-wakeword", hide = true)]
    setup_wakeword: bool,

    /// Print structured JSON subsystem diagnostics
    #[arg(long, hide = true)]
    doctor: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Stop the running background Pico wake-word daemon
    Stop,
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

fn state_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("Pico");
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(state) = std::env::var("XDG_STATE_HOME") {
            return PathBuf::from(state).join("pico");
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".local/state/pico");
        }
    }
    std::env::temp_dir().join("pico")
}

fn pid_file_path() -> PathBuf {
    state_dir().join("pico.pid")
}

fn log_file_path() -> PathBuf {
    state_dir().join("pico.log")
}

fn default_config_path() -> PathBuf {
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(cfg) = std::env::var("XDG_CONFIG_HOME") {
            let p = PathBuf::from(cfg).join("pico/pico.toml");
            if p.is_file() {
                return p;
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let p = PathBuf::from(home).join(".config/pico/pico.toml");
            if p.is_file() {
                return p;
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join("configs/pico.toml");
            if p.is_file() {
                return p;
            }
        }
    }
    PathBuf::from("configs/pico.toml")
}

fn load_or_default_config(path: &Path) -> PicoConfig {
    if path.exists() {
        match PicoConfig::load_from_file(path) {
            Ok(cfg) => cfg,
            Err(err) => {
                warn!(path = %path.display(), error = %err, "Failed to parse config; falling back to defaults");
                eprintln!(
                    "Warning: failed to load config '{}': {}. Using defaults.",
                    path.display(),
                    err
                );
                PicoConfig::default()
            }
        }
    } else {
        PicoConfig::default()
    }
}

fn is_daemon_reachable() -> bool {
    let endpoint = default_ipc_endpoint();
    let token_path = default_ipc_token_path();
    let tok = read_ipc_token(&token_path);
    matches!(
        send_ipc_request_sync(&endpoint, tok.as_deref(), IpcRequest::Ping),
        Ok(IpcResponse::Pong { .. })
    )
}

fn read_pid() -> Option<u32> {
    fs::read_to_string(pid_file_path())
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
}

fn write_pid(pid: u32) {
    let path = pid_file_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, pid.to_string());
}

fn remove_pid() {
    let _ = fs::remove_file(pid_file_path());
}

fn spawn_background_daemon(config_path: &Path) -> std::result::Result<(), String> {
    if is_daemon_reachable() {
        return Ok(());
    }

    let exe = std::env::current_exe().map_err(|e| format!("Cannot resolve pico binary: {e}"))?;
    let log_path = log_file_path();
    if let Some(parent) = log_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let log_out = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| format!("Cannot open log file {}: {e}", log_path.display()))?;
    let log_err = log_out
        .try_clone()
        .map_err(|e| format!("Cannot clone log handle: {e}"))?;

    let mut cmd = Command::new(&exe);
    cmd.arg("--_worker")
        .arg("--config")
        .arg(config_path)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_out))
        .stderr(Stdio::from(log_err));

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                if libc_setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW | DETACHED_PROCESS
        cmd.creation_flags(0x08000000 | 0x00000008);
    }

    let child = cmd
        .spawn()
        .map_err(|e| format!("Failed starting pico daemon: {e}"))?;
    write_pid(child.id());

    for _ in 0..40 {
        if is_daemon_reachable() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err(format!(
        "Pico daemon did not become reachable within 2s; check log file {}",
        log_path.display()
    ))
}

#[cfg(unix)]
unsafe fn libc_setsid() -> i32 {
    extern "C" {
        fn setsid() -> i32;
    }
    setsid()
}

fn stop_daemon() -> std::result::Result<(), String> {
    #[cfg(unix)]
    {
        let _ = Command::new("systemctl")
            .args(["--user", "stop", "pico-assistant.service"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let pid = read_pid();
    if let Some(p) = pid {
        #[cfg(unix)]
        {
            let _ = Command::new("kill")
                .args(["-TERM", &p.to_string()])
                .status();
            for _ in 0..30 {
                let alive = Command::new("kill")
                    .args(["-0", &p.to_string()])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                if !alive {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        #[cfg(windows)]
        {
            let _ = Command::new("taskkill")
                .args(["/PID", &p.to_string(), "/F"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        remove_pid();
    }
    #[cfg(unix)]
    {
        // Clean up any stray worker or legacy pico-cli holding the mic/IPC socket.
        let _ = Command::new("pkill")
            .args(["-TERM", "-f", "pico --_worker|pico-cli"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let config_path = cli.config.unwrap_or_else(default_config_path);

    if matches!(cli.command, Some(Commands::Stop)) {
        stop_daemon()?;
        return Ok(());
    }

    if cli.setup_wakeword {
        let config = load_or_default_config(&config_path);
        WakeWordSpotter::load(&config.voice.wake_word)?;
        return Ok(());
    }

    if cli.doctor {
        let config = load_or_default_config(&config_path);
        let inputs = pico_audio::AudioDeviceManager::list_input_devices().unwrap_or_default();
        let outputs = pico_audio::AudioDeviceManager::list_output_devices().unwrap_or_default();
        let report = serde_json::json!({
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "daemon_reachable": is_daemon_reachable(),
            "input_devices": inputs.len(),
            "output_devices": outputs.len(),
            "wake_word_enabled": config.voice.wake_word.enabled,
            "stt_engine": config.voice.stt_engine,
            "tts_engine": config.voice.tts_engine,
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    // Default `pico` invocation (no --log and no --_worker): detach silently and return.
    if !cli.log && !cli.worker {
        if let Err(err) = spawn_background_daemon(&config_path) {
            eprintln!("{err}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().with_target(false))
        .init();

    write_pid(std::process::id());
    let res = run_daemon(&config_path).await;
    remove_pid();
    res
}

async fn run_daemon(config_path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let config = load_or_default_config(config_path);
    let runtime = Arc::new(PicoRuntime::new(config)?);
    let pending_confirm: SharedPendingConfirmation = Arc::new(Mutex::new(VecDeque::new()));
    let ipc_handle = pico_orchestrator::start_ipc_server(runtime.clone(), None, None).await?;

    info!(endpoint = %ipc_handle.endpoint(), "Pico wake-word daemon started");

    let (speech_tx, mut speech_rx) = tokio::sync::mpsc::channel::<String>(16);
    if runtime.voice().wake_word_enabled() {
        runtime.voice().privacy().set_software_wake_opt_in(true);
        if let Err(e) = runtime.voice().privacy().arm_software_wake() {
            warn!(error = %e, "Failed to arm software wake state");
        }
    } else if !runtime.config().voice.push_to_talk {
        if let Err(e) = runtime.voice().privacy().trigger_hotkey_listen() {
            warn!(error = %e, "Failed to enter listening privacy state");
        }
    }
    let _capture = match runtime.voice().start_listening(speech_tx) {
        Ok(cap) => {
            if runtime.voice().wake_word_enabled() && runtime.voice().wake_word_ready() {
                info!(phrase = %runtime.voice().wake_word_phrase(), "Listening for wake phrase");
            } else {
                info!("Voice listener active");
            }
            Some(cap)
        }
        Err(e) => {
            warn!(error = %e, "Microphone unavailable; running in IPC-only mode");
            None
        }
    };
    let voice_confirmation_enabled = _capture.is_some();

    let mut event_rx = runtime.subscribe_events();
    let ipc_shared = Arc::clone(ipc_handle.shared_state());
    let pending_event_queue = pending_confirm.clone();
    tokio::spawn(async move {
        while let Ok(evt) = event_rx.recv().await {
            match evt {
                PicoEvent::WakeWordDetected {
                    phrase, sequence, ..
                } => {
                    info!(phrase = %phrase, sequence, "Wake phrase detected");
                }
                PicoEvent::WakeWordStatus {
                    ready,
                    phrase,
                    error,
                    ..
                } => {
                    if ready {
                        info!(phrase = %phrase, "Wake phrase ready");
                    } else if let Some(err) = error {
                        warn!(phrase = %phrase, error = %err, "Wake phrase unavailable");
                    }
                }
                PicoEvent::VoiceActivityStarted { .. } => {
                    info!("Voice activity started");
                }
                PicoEvent::TranscriptionFinalized {
                    text, latency_ms, ..
                } => {
                    info!(text = %text, latency_ms, "Transcription finalized");
                }
                PicoEvent::ToolExecutionFinished { result, .. } => {
                    {
                        let mut pending = pending_event_queue.lock().await;
                        pending.retain(|(request_id, _, _, _)| request_id != &result.call_id);
                    }
                    let mut pending = ipc_shared.pending_confirmation.lock().await;
                    if pending
                        .as_ref()
                        .is_some_and(|item| item.request_id == result.call_id)
                    {
                        *pending = None;
                    }
                    info!(
                        tool = %result.name,
                        success = result.success,
                        duration_ms = result.execution_duration_ms,
                        "Tool executed"
                    );
                }
                PicoEvent::ToolPermissionPrompt {
                    call_id,
                    session_id,
                    tool,
                    arguments,
                    reason,
                    ..
                } => {
                    info!(tool = %tool, reason = %reason, "Confirmation requested");
                    {
                        let mut lock = ipc_shared.pending_confirmation.lock().await;
                        *lock = Some(pico_core::PendingConfirmationView {
                            request_id: call_id.clone(),
                            session_id: session_id.map(|sid| sid.to_string()),
                            tool_name: tool.clone(),
                            arguments_preview: arguments.to_string(),
                        });
                    }
                    if voice_confirmation_enabled {
                        if let Some(sid) = session_id {
                            let mut queue = pending_event_queue.lock().await;
                            queue.retain(|(_, _, _, created_at)| {
                                created_at.elapsed() < std::time::Duration::from_secs(15)
                            });
                            if queue.len() < 64 {
                                queue.push_back((
                                    call_id,
                                    sid.to_string(),
                                    tool,
                                    tokio::time::Instant::now(),
                                ));
                            }
                        }
                    }
                }
                PicoEvent::Error {
                    component, message, ..
                } => {
                    warn!(component = %component, message = %message, "Runtime error");
                }
                _ => {}
            }
        }
    });

    let rt = runtime.clone();
    let pending_clone = pending_confirm.clone();
    let ipc_paused_ref = Some(Arc::clone(ipc_handle.shared_state()));
    tokio::spawn(async move {
        while let Some(speech) = speech_rx.recv().await {
            if let Some(ref st) = ipc_paused_ref {
                if st.voice_paused.load(std::sync::atomic::Ordering::Relaxed) {
                    continue;
                }
            }

            let clean_speech = speech.trim().to_string();
            if clean_speech.is_empty() {
                continue;
            }

            let active_sid = rt.current_session_id().await.to_string();
            let pending_item = {
                let mut lock = pending_clone.lock().await;
                take_pending_confirmation_for_session(&mut lock, &active_sid)
            };

            if let Some((req_id, session_id, tool_name, _)) = pending_item {
                match pico_security::VoiceAuthorizer::evaluate_utterance(&clean_speech, &tool_name)
                {
                    pico_security::VoiceAuthDecision::Approved => {
                        if rt
                            .respond_confirmation(&req_id, &session_id, true)
                            .await
                            .is_ok()
                        {
                            if let Some(ref st) = ipc_paused_ref {
                                let mut pending = st.pending_confirmation.lock().await;
                                if pending
                                    .as_ref()
                                    .is_some_and(|item| item.request_id == req_id)
                                {
                                    *pending = None;
                                }
                            }
                            info!(tool = %tool_name, "Confirmed action via voice");
                        }
                        continue;
                    }
                    pico_security::VoiceAuthDecision::Declined { reason } => {
                        if rt
                            .respond_confirmation(&req_id, &session_id, false)
                            .await
                            .is_ok()
                        {
                            if let Some(ref st) = ipc_paused_ref {
                                let mut pending = st.pending_confirmation.lock().await;
                                if pending
                                    .as_ref()
                                    .is_some_and(|item| item.request_id == req_id)
                                {
                                    *pending = None;
                                }
                            }
                            info!(tool = %tool_name, reason = %reason, "Declined action via voice");
                            let _ = rt.voice().speak("Cancelled.").await;
                        }
                        continue;
                    }
                    pico_security::VoiceAuthDecision::Ambiguous { prompt } => {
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

            match rt.process_turn(&clean_speech, true).await {
                Ok(reply) => {
                    info!(reply = %reply, "Turn completed");
                }
                Err(e) => {
                    error!(error = %e, "Voice turn error");
                    let _ = rt
                        .voice()
                        .speak("Sorry, I encountered an error executing that request.")
                        .await;
                }
            }
        }
    });

    wait_for_shutdown_signal().await;
    info!("Stopping Pico wake-word daemon");
    drop(_capture);
    drop(ipc_handle);
    runtime.shutdown().await;
    Ok(())
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(ref mut s) = sigterm {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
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
