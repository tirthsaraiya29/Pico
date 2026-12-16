use pico_core::error::{PicoError, Result};
use pico_core::privacy::{
    PrivacyState, PrivacyStateMachine, PrivacyTransitionReason, PrivacyTransitionRecord,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tracing::{info, warn};

/// Hardware keyword-spotting capability reported by the host OS/audio driver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareWakeCapability {
    pub supported: bool,
    pub backend: String,
    pub reason: String,
}

impl HardwareWakeCapability {
    /// Probes whether native OS hardware-assisted keyword wake is available.
    pub fn detect() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self {
                supported: false,
                backend: "windows-kws-driver".into(),
                reason: "Hardware Keyword Spotter requires signed OEM Audio DSP APO".into(),
            }
        }
        #[cfg(target_os = "linux")]
        {
            Self {
                supported: false,
                backend: "linux-dsp-wake".into(),
                reason: "Linux user-space PipeWire/ALSA does not expose a standard hardware KWS offload API".into(),
            }
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            Self {
                supported: false,
                backend: "unsupported".into(),
                reason: "Unsupported OS for hardware wake".into(),
            }
        }
    }
}

/// Accurate, real-time indicator snapshot for UI/tray/Halo rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivacyIndicatorSnapshot {
    pub state: PrivacyState,
    pub mic_capture_permitted: bool,
    pub wake_armed: bool,
    pub emergency_muted: bool,
    pub capture_epoch: u64,
    pub emergency_reason: Option<String>,
}

/// Lease proving that an open audio capture handle is authorized at `epoch`.
///
/// If the user triggers `MicOff` or `EmergencyMuted`, `is_still_valid()` turns `false`
/// immediately without locking, forcing the audio callback/thread to drop the stream.
#[derive(Debug, Clone)]
pub struct CaptureLease {
    epoch: u64,
    supervisor_epoch: Arc<AtomicU64>,
    state_machine: Arc<PrivacyStateMachine>,
}

impl CaptureLease {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn is_still_valid(&self) -> bool {
        self.supervisor_epoch.load(Ordering::Acquire) == self.epoch
            && self.state_machine.allows_audio_capture()
    }
}

/// Enforces strict microphone privacy across wake engines, hotkeys, and audio capture.
#[derive(Debug)]
pub struct PrivacySupervisor {
    machine: Arc<PrivacyStateMachine>,
    capture_epoch: Arc<AtomicU64>,
    software_wake_opted_in: AtomicBool,
}

impl Default for PrivacySupervisor {
    fn default() -> Self {
        Self::new(PrivacyState::MicOff, false)
    }
}

impl PrivacySupervisor {
    pub fn new(initial_state: PrivacyState, software_wake_opted_in: bool) -> Self {
        Self {
            machine: Arc::new(PrivacyStateMachine::new(initial_state)),
            capture_epoch: Arc::new(AtomicU64::new(1)),
            software_wake_opted_in: AtomicBool::new(software_wake_opted_in),
        }
    }

    pub fn current_state(&self) -> PrivacyState {
        self.machine.current_state()
    }

    pub fn is_capture_permitted(&self) -> bool {
        self.machine.allows_audio_capture()
    }

    pub fn state_machine(&self) -> &Arc<PrivacyStateMachine> {
        &self.machine
    }

    pub fn set_software_wake_opt_in(&self, enabled: bool) {
        self.software_wake_opted_in
            .store(enabled, Ordering::Release);
        if !enabled && self.current_state() == PrivacyState::SoftwareWakeArmed {
            let _ = self.enforce_mic_off();
        }
    }

    /// Strict MicOff enforcement: revokes all active capture leases and closes mic capture.
    pub fn enforce_mic_off(&self) -> Result<PrivacyTransitionRecord> {
        self.capture_epoch.fetch_add(1, Ordering::AcqRel);
        let rec = self
            .machine
            .transition_to(PrivacyState::MicOff, PrivacyTransitionReason::UserCommand)?;
        info!("PrivacySupervisor enforced MicOff; capture leases revoked");
        Ok(rec)
    }

    /// Arms software wake mode only if explicitly opted in by the user.
    pub fn arm_software_wake(&self) -> Result<PrivacyTransitionRecord> {
        if !self.software_wake_opted_in.load(Ordering::Acquire) {
            return Err(PicoError::Security(
                "Software wake mode requires explicit user opt-in".into(),
            ));
        }
        self.machine.transition_to(
            PrivacyState::SoftwareWakeArmed,
            PrivacyTransitionReason::UserCommand,
        )
    }

    /// Arms hardware wake mode only if genuinely supported by the host hardware.
    pub fn arm_hardware_wake(
        &self,
        cap: &HardwareWakeCapability,
    ) -> Result<PrivacyTransitionRecord> {
        if !cap.supported {
            return Err(PicoError::Platform(format!(
                "Hardware wake unavailable ({}): {}",
                cap.backend, cap.reason
            )));
        }
        self.machine.transition_to(
            PrivacyState::HardwareWakeArmed,
            PrivacyTransitionReason::UserCommand,
        )
    }

    /// Physical or keyboard push-to-talk activation (works from MicOff or wake-armed states).
    pub fn trigger_hotkey_listen(&self) -> Result<PrivacyTransitionRecord> {
        self.machine.transition_to(
            PrivacyState::Listening,
            PrivacyTransitionReason::PushToTalkPressed,
        )
    }

    pub fn on_wake_detected(&self) -> Result<PrivacyTransitionRecord> {
        if !self.current_state().is_wake_armed() {
            return Err(PicoError::Security(
                "Wake detection ignored because wake mode is not armed".into(),
            ));
        }
        self.machine.transition_to(
            PrivacyState::Listening,
            PrivacyTransitionReason::WakePhraseDetected,
        )
    }

    pub fn begin_processing(&self) -> Result<PrivacyTransitionRecord> {
        self.machine.transition_to(
            PrivacyState::Processing,
            PrivacyTransitionReason::SpeechEndpointDetected,
        )
    }

    pub fn begin_speaking(&self) -> Result<PrivacyTransitionRecord> {
        self.machine.transition_to(
            PrivacyState::Speaking,
            PrivacyTransitionReason::ResponseReady,
        )
    }

    pub fn trigger_barge_in(&self) -> Result<PrivacyTransitionRecord> {
        self.machine
            .transition_to(PrivacyState::Listening, PrivacyTransitionReason::BargeIn)
    }

    /// Instant emergency mute override preempting all states and revoking capture leases.
    pub fn emergency_mute(&self, reason: impl Into<String>) -> PrivacyTransitionRecord {
        let r = reason.into();
        self.capture_epoch.fetch_add(1, Ordering::AcqRel);
        let rec = self.machine.emergency_mute(r.clone());
        warn!(reason = %r, "Emergency privacy mute activated; all capture leases revoked");
        rec
    }

    /// Explicitly clears emergency mute into strict `MicOff` (never auto-arms mic).
    pub fn clear_emergency_mute(&self) -> Result<PrivacyTransitionRecord> {
        self.machine.clear_emergency_mute()
    }

    /// Issues an audio capture lease only when the current state permits microphone capture.
    pub fn acquire_capture_lease(&self) -> Result<CaptureLease> {
        let state = self.machine.current_state();
        if !state.allows_audio_capture() {
            return Err(PicoError::Security(format!(
                "Microphone capture blocked by privacy state '{}'",
                state
            )));
        }
        let epoch = self.capture_epoch.load(Ordering::Acquire);
        Ok(CaptureLease {
            epoch,
            supervisor_epoch: self.capture_epoch.clone(),
            state_machine: self.machine.clone(),
        })
    }

    pub fn indicator_snapshot(&self) -> PrivacyIndicatorSnapshot {
        let state = self.machine.current_state();
        PrivacyIndicatorSnapshot {
            state,
            mic_capture_permitted: state.allows_audio_capture(),
            wake_armed: state.is_wake_armed(),
            emergency_muted: state == PrivacyState::EmergencyMuted,
            capture_epoch: self.capture_epoch.load(Ordering::Acquire),
            emergency_reason: self.machine.emergency_mute_reason(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mic_off_blocks_capture_and_software_wake_requires_explicit_opt_in() {
        let sup = PrivacySupervisor::new(PrivacyState::MicOff, false);
        assert!(sup.acquire_capture_lease().is_err());
        assert!(sup.arm_software_wake().is_err());

        sup.set_software_wake_opt_in(true);
        sup.arm_software_wake().unwrap();
        let lease = sup.acquire_capture_lease().unwrap();
        assert!(lease.is_still_valid());

        // Enforcing MicOff immediately invalidates existing capture lease.
        sup.enforce_mic_off().unwrap();
        assert!(!lease.is_still_valid());
        assert!(sup.acquire_capture_lease().is_err());
    }

    #[test]
    fn emergency_mute_preempts_speaking_and_hotkey_cannot_bypass_it() {
        let sup = PrivacySupervisor::new(PrivacyState::MicOff, true);
        sup.trigger_hotkey_listen().unwrap();
        let lease = sup.acquire_capture_lease().unwrap();
        assert!(lease.is_still_valid());

        sup.emergency_mute("voice command mute microphone");
        assert!(!lease.is_still_valid());
        assert!(sup.trigger_hotkey_listen().is_err());

        // Clearing emergency mute lands strictly in MicOff, not Listening.
        sup.clear_emergency_mute().unwrap();
        assert_eq!(sup.current_state(), PrivacyState::MicOff);
        assert!(sup.acquire_capture_lease().is_err());
    }

    #[test]
    fn hardware_wake_fails_honestly_when_unsupported() {
        let sup = PrivacySupervisor::default();
        let cap = HardwareWakeCapability::detect();
        if !cap.supported {
            assert!(sup.arm_hardware_wake(&cap).is_err());
        }
    }
}
