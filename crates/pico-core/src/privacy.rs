use crate::error::{PicoError, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;

/// Maximum number of recent state transitions retained for diagnostics.
const MAX_TRANSITION_HISTORY: usize = 64;

/// Strict product and privacy state for Pico's audio and assistant lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum PrivacyState {
    /// Microphone capture is completely disabled and wake engines are disarmed.
    MicOff = 0,
    /// Hardware-assisted low-power wake detection is armed.
    HardwareWakeArmed = 1,
    /// Explicitly enabled local software wake-word detection is armed.
    SoftwareWakeArmed = 2,
    /// Active speech capture window is open for user command transcription.
    Listening = 3,
    /// Captured utterance is being routed or executed; active mic capture paused.
    Processing = 4,
    /// Assistant is playing synthesized speech (barge-in may return to Listening).
    Speaking = 5,
    /// Privacy emergency mute override; preempts all states and blocks capture.
    EmergencyMuted = 6,
    /// Recoverable subsystem fault state; capture is halted until reset to MicOff.
    Error = 7,
}

impl PrivacyState {
    /// Returns true if the microphone audio stream is permitted to capture audio frames.
    pub const fn allows_audio_capture(self) -> bool {
        matches!(
            self,
            Self::HardwareWakeArmed | Self::SoftwareWakeArmed | Self::Listening | Self::Speaking
        )
    }

    /// Returns true if a wake-word detector is currently armed.
    pub const fn is_wake_armed(self) -> bool {
        matches!(self, Self::HardwareWakeArmed | Self::SoftwareWakeArmed)
    }

    /// Returns true if the microphone is strictly off or emergency muted.
    pub const fn is_muted(self) -> bool {
        matches!(self, Self::MicOff | Self::EmergencyMuted)
    }

    /// Returns the canonical lowercase identifier for UI and IPC reporting.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MicOff => "mic_off",
            Self::HardwareWakeArmed => "hardware_wake_armed",
            Self::SoftwareWakeArmed => "software_wake_armed",
            Self::Listening => "listening",
            Self::Processing => "processing",
            Self::Speaking => "speaking",
            Self::EmergencyMuted => "emergency_muted",
            Self::Error => "error",
        }
    }

    const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::MicOff),
            1 => Some(Self::HardwareWakeArmed),
            2 => Some(Self::SoftwareWakeArmed),
            3 => Some(Self::Listening),
            4 => Some(Self::Processing),
            5 => Some(Self::Speaking),
            6 => Some(Self::EmergencyMuted),
            7 => Some(Self::Error),
            _ => None,
        }
    }
}

impl std::fmt::Display for PrivacyState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Reason attached to a privacy state transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrivacyTransitionReason {
    UserCommand,
    WakePhraseDetected,
    HardwareWakeInterrupt,
    PushToTalkPressed,
    SpeechEndpointDetected,
    ResponseReady,
    SpeechCompleted,
    BargeIn,
    EmergencyMuteOverride(String),
    ExplicitUnmute,
    SystemError(String),
    ErrorRecovered,
}

/// Recorded state transition for auditability without storing audio or transcripts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivacyTransitionRecord {
    pub from: PrivacyState,
    pub to: PrivacyState,
    pub reason: PrivacyTransitionReason,
    pub timestamp_ms: i64,
}

#[derive(Debug)]
struct PrivacyStateInner {
    state: PrivacyState,
    emergency_mute_reason: Option<String>,
    last_error: Option<String>,
    history: VecDeque<PrivacyTransitionRecord>,
}

/// Thread-safe, atomic privacy and product state machine.
///
/// Guarantees that:
/// - `EmergencyMuted` preempts any active state immediately.
/// - `EmergencyMuted` can only exit to `MicOff` via [`PrivacyStateMachine::clear_emergency_mute`].
/// - Errors cannot bypass `EmergencyMuted`.
/// - Fast-path readers can query [`PrivacyStateMachine::current_state`] without locking.
#[derive(Debug)]
pub struct PrivacyStateMachine {
    atomic_state: AtomicU8,
    inner: Mutex<PrivacyStateInner>,
}

impl Default for PrivacyStateMachine {
    fn default() -> Self {
        Self::new(PrivacyState::MicOff)
    }
}

impl PrivacyStateMachine {
    /// Creates a new state machine in the specified initial state.
    ///
    /// If initialized as `EmergencyMuted`, a default override reason is recorded.
    pub fn new(initial: PrivacyState) -> Self {
        let emergency_mute_reason = if initial == PrivacyState::EmergencyMuted {
            Some("initialized_muted".to_string())
        } else {
            None
        };
        Self {
            atomic_state: AtomicU8::new(initial as u8),
            inner: Mutex::new(PrivacyStateInner {
                state: initial,
                emergency_mute_reason,
                last_error: None,
                history: VecDeque::with_capacity(MAX_TRANSITION_HISTORY),
            }),
        }
    }

    /// Lock-free read of the current privacy state.
    pub fn current_state(&self) -> PrivacyState {
        PrivacyState::from_u8(self.atomic_state.load(Ordering::Acquire))
            .unwrap_or(PrivacyState::Error)
    }

    /// Lock-free check of whether microphone audio capture is currently permitted.
    pub fn allows_audio_capture(&self) -> bool {
        self.current_state().allows_audio_capture()
    }

    /// Returns the active emergency mute reason, if currently in `EmergencyMuted`.
    pub fn emergency_mute_reason(&self) -> Option<String> {
        let guard = self.inner.lock().expect("privacy state mutex poisoned");
        guard.emergency_mute_reason.clone()
    }

    /// Returns the last recorded error message, if currently in `Error`.
    pub fn last_error(&self) -> Option<String> {
        let guard = self.inner.lock().expect("privacy state mutex poisoned");
        guard.last_error.clone()
    }

    /// Returns a snapshot of recent state transitions.
    pub fn recent_transitions(&self) -> Vec<PrivacyTransitionRecord> {
        let guard = self.inner.lock().expect("privacy state mutex poisoned");
        guard.history.iter().cloned().collect()
    }

    /// Validates whether a direct transition from `from` to `to` is permitted.
    pub const fn is_valid_transition(from: PrivacyState, to: PrivacyState) -> bool {
        if matches!(to, PrivacyState::EmergencyMuted) {
            return true;
        }
        match from {
            PrivacyState::MicOff => matches!(
                to,
                PrivacyState::MicOff
                    | PrivacyState::HardwareWakeArmed
                    | PrivacyState::SoftwareWakeArmed
                    | PrivacyState::Listening
                    | PrivacyState::Error
            ),
            PrivacyState::HardwareWakeArmed | PrivacyState::SoftwareWakeArmed => matches!(
                to,
                PrivacyState::MicOff
                    | PrivacyState::HardwareWakeArmed
                    | PrivacyState::SoftwareWakeArmed
                    | PrivacyState::Listening
                    | PrivacyState::Error
            ),
            PrivacyState::Listening => matches!(
                to,
                PrivacyState::MicOff
                    | PrivacyState::HardwareWakeArmed
                    | PrivacyState::SoftwareWakeArmed
                    | PrivacyState::Processing
                    | PrivacyState::Error
            ),
            PrivacyState::Processing => matches!(
                to,
                PrivacyState::MicOff
                    | PrivacyState::HardwareWakeArmed
                    | PrivacyState::SoftwareWakeArmed
                    | PrivacyState::Listening
                    | PrivacyState::Speaking
                    | PrivacyState::Error
            ),
            PrivacyState::Speaking => matches!(
                to,
                PrivacyState::MicOff
                    | PrivacyState::HardwareWakeArmed
                    | PrivacyState::SoftwareWakeArmed
                    | PrivacyState::Listening
                    | PrivacyState::Error
            ),
            PrivacyState::EmergencyMuted => false,
            PrivacyState::Error => matches!(to, PrivacyState::MicOff | PrivacyState::Error),
        }
    }

    /// Attempts a validated state transition.
    ///
    /// To exit `EmergencyMuted`, callers must invoke [`PrivacyStateMachine::clear_emergency_mute`].
    pub fn transition_to(
        &self,
        target: PrivacyState,
        reason: PrivacyTransitionReason,
    ) -> Result<PrivacyTransitionRecord> {
        if target == PrivacyState::EmergencyMuted {
            let text = match reason {
                PrivacyTransitionReason::EmergencyMuteOverride(ref msg) => msg.clone(),
                _ => "emergency_mute_override".to_string(),
            };
            return Ok(self.emergency_mute(text));
        }

        let mut guard = self.inner.lock().expect("privacy state mutex poisoned");
        let from = guard.state;
        if from == PrivacyState::EmergencyMuted {
            return Err(PicoError::Security(
                "Cannot transition out of EmergencyMuted without explicit clear_emergency_mute()"
                    .into(),
            ));
        }
        if !Self::is_valid_transition(from, target) {
            return Err(PicoError::Security(format!(
                "Invalid privacy state transition: {} -> {}",
                from, target
            )));
        }

        if target != PrivacyState::Error {
            guard.last_error = None;
        } else if let PrivacyTransitionReason::SystemError(ref err) = reason {
            guard.last_error = Some(err.clone());
        }

        let record = Self::apply_locked(&mut guard, &self.atomic_state, target, reason);
        Ok(record)
    }

    /// Immediately preempts any state and enters `EmergencyMuted`.
    pub fn emergency_mute(&self, reason: impl Into<String>) -> PrivacyTransitionRecord {
        let reason_str = reason.into();
        let mut guard = self.inner.lock().expect("privacy state mutex poisoned");
        guard.emergency_mute_reason = Some(reason_str.clone());
        Self::apply_locked(
            &mut guard,
            &self.atomic_state,
            PrivacyState::EmergencyMuted,
            PrivacyTransitionReason::EmergencyMuteOverride(reason_str),
        )
    }

    /// Explicitly clears `EmergencyMuted` and transitions strictly to `MicOff`.
    pub fn clear_emergency_mute(&self) -> Result<PrivacyTransitionRecord> {
        let mut guard = self.inner.lock().expect("privacy state mutex poisoned");
        if guard.state != PrivacyState::EmergencyMuted {
            return Err(PicoError::Config(format!(
                "Cannot clear emergency mute while in state '{}'",
                guard.state
            )));
        }
        guard.emergency_mute_reason = None;
        Ok(Self::apply_locked(
            &mut guard,
            &self.atomic_state,
            PrivacyState::MicOff,
            PrivacyTransitionReason::ExplicitUnmute,
        ))
    }

    /// Transitions to `Error` unless `EmergencyMuted` is active (privacy override is preserved).
    pub fn enter_error(&self, message: impl Into<String>) -> PrivacyTransitionRecord {
        let msg = message.into();
        let mut guard = self.inner.lock().expect("privacy state mutex poisoned");
        if guard.state == PrivacyState::EmergencyMuted {
            return PrivacyTransitionRecord {
                from: PrivacyState::EmergencyMuted,
                to: PrivacyState::EmergencyMuted,
                reason: PrivacyTransitionReason::SystemError(msg),
                timestamp_ms: Utc::now().timestamp_millis(),
            };
        }
        guard.last_error = Some(msg.clone());
        Self::apply_locked(
            &mut guard,
            &self.atomic_state,
            PrivacyState::Error,
            PrivacyTransitionReason::SystemError(msg),
        )
    }

    fn apply_locked(
        guard: &mut PrivacyStateInner,
        atomic_state: &AtomicU8,
        to: PrivacyState,
        reason: PrivacyTransitionReason,
    ) -> PrivacyTransitionRecord {
        let from = guard.state;
        guard.state = to;
        atomic_state.store(to as u8, Ordering::Release);
        let record = PrivacyTransitionRecord {
            from,
            to,
            reason,
            timestamp_ms: Utc::now().timestamp_millis(),
        };
        if guard.history.len() >= MAX_TRANSITION_HISTORY {
            guard.history.pop_front();
        }
        guard.history.push_back(record.clone());
        record
    }
}
