use crate::devices::AudioDeviceInfo;
use pico_core::error::{PicoError, Result};
use serde::{Deserialize, Serialize};
#[cfg(target_os = "linux")]
use std::process::Command;

/// Native audio server / backend detected on the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioBackendKind {
    Wasapi,
    PipeWire,
    PulseAudio,
    Alsa,
    Headless,
}

/// Detects the active audio backend on Windows or Linux.
pub fn detect_audio_backend() -> AudioBackendKind {
    #[cfg(target_os = "windows")]
    {
        AudioBackendKind::Wasapi
    }
    #[cfg(target_os = "linux")]
    {
        let has_pipewire = Command::new("wpctl")
            .arg("status")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
            || Command::new("pw-cli")
                .arg("info")
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
        if has_pipewire {
            return AudioBackendKind::PipeWire;
        }
        let has_pulse = Command::new("pactl")
            .arg("info")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if has_pulse {
            return AudioBackendKind::PulseAudio;
        }
        if std::path::Path::new("/dev/snd").exists() {
            AudioBackendKind::Alsa
        } else {
            AudioBackendKind::Headless
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        AudioBackendKind::Headless
    }
}

/// Policy controlling Bluetooth A2DP stereo preservation when selecting input/output devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BluetoothProfilePolicy {
    /// Never open a Bluetooth HFP/HSP microphone if a Bluetooth A2DP stereo output is active;
    /// route input to an independent wired/built-in mic instead.
    PreserveA2dpStereo,
    /// Allow Bluetooth hands-free mic even if it downgrades output to HFP/HSP.
    AllowHandsFree,
}

/// Resolved independent input and output audio routing plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioRoutingPlan {
    pub backend: AudioBackendKind,
    pub input_device: Option<String>,
    pub output_device: Option<String>,
    pub input_sample_rate: u32,
    pub output_sample_rate: u32,
    pub a2dp_preserved: bool,
}

pub fn is_bluetooth_device_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("bluetooth")
        || lower.contains("bluez")
        || lower.contains("a2dp")
        || lower.contains("hands-free")
        || lower.contains("hfp")
        || lower.contains("hsp")
        || lower.contains("airpods")
        || lower.contains("headset")
}

pub fn is_hfp_hsp_mic_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("hands-free")
        || lower.contains("hfp")
        || lower.contains("hsp")
        || lower.contains("headset")
        || lower.contains("bluez_input")
}

/// Computes an independent input/output routing plan that preserves Bluetooth A2DP stereo.
pub fn plan_decoupled_audio_routing(
    inputs: &[AudioDeviceInfo],
    outputs: &[AudioDeviceInfo],
    policy: BluetoothProfilePolicy,
) -> Result<AudioRoutingPlan> {
    let backend = detect_audio_backend();
    let chosen_output = outputs
        .iter()
        .find(|d| d.is_default)
        .or_else(|| outputs.first());

    let output_is_bt = chosen_output
        .map(|d| is_bluetooth_device_name(&d.name))
        .unwrap_or(false);

    let chosen_input = if output_is_bt && policy == BluetoothProfilePolicy::PreserveA2dpStereo {
        // Prefer a non-Bluetooth/non-HFP input device so the Bluetooth sink stays in A2DP stereo.
        inputs
            .iter()
            .find(|d| d.is_default && !is_hfp_hsp_mic_name(&d.name) && !is_bluetooth_device_name(&d.name))
            .or_else(|| {
                inputs
                    .iter()
                    .find(|d| !is_hfp_hsp_mic_name(&d.name) && !is_bluetooth_device_name(&d.name))
            })
            .ok_or_else(|| {
                PicoError::Audio(
                    "Bluetooth A2DP protection: refusing to open HFP/HSP headset mic because no independent non-Bluetooth microphone is available".into(),
                )
            })?
            .clone()
            .into()
    } else {
        inputs
            .iter()
            .find(|d| d.is_default)
            .or_else(|| inputs.first())
            .cloned()
    };

    Ok(AudioRoutingPlan {
        backend,
        input_device: chosen_input.as_ref().map(|d| d.name.clone()),
        output_device: chosen_output.map(|d| d.name.clone()),
        input_sample_rate: chosen_input
            .as_ref()
            .map(|d| d.default_sample_rate)
            .unwrap_or(16_000),
        output_sample_rate: chosen_output
            .map(|d| d.default_sample_rate)
            .unwrap_or(48_000),
        a2dp_preserved: !output_is_bt
            || chosen_input
                .as_ref()
                .map(|d| !is_hfp_hsp_mic_name(&d.name))
                .unwrap_or(true),
    })
}

fn apply_preferred_device(devices: &mut [AudioDeviceInfo], preferred: Option<&str>) {
    let Some(target) = preferred.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let needle = target.to_lowercase();
    if let Some(idx) = devices
        .iter()
        .position(|d| d.name.to_lowercase().contains(&needle))
    {
        for (i, d) in devices.iter_mut().enumerate() {
            d.is_default = i == idx;
        }
    }
}

/// Enumerates live host audio devices and computes a decoupled routing plan honoring Bluetooth
/// A2DP stereo preservation and optional user device preferences.
pub fn plan_live_audio_routing(
    preferred_input: Option<&str>,
    preferred_output: Option<&str>,
    policy: BluetoothProfilePolicy,
) -> Result<AudioRoutingPlan> {
    let mut inputs = crate::devices::AudioDeviceManager::list_input_devices()?;
    let mut outputs = crate::devices::AudioDeviceManager::list_output_devices()?;
    apply_preferred_device(&mut outputs, preferred_output);
    apply_preferred_device(&mut inputs, preferred_input);
    plan_decoupled_audio_routing(&inputs, &outputs, policy)
}

/// Tracks clock-drift ratio between capture/playback endpoints and computes bounded rate trim.
#[derive(Debug, Clone)]
pub struct ClockDriftCompensator {
    nominal_rate: u32,
    ema_ratio: f64,
}

impl ClockDriftCompensator {
    pub fn new(nominal_rate: u32) -> Self {
        Self {
            nominal_rate: nominal_rate.max(8000),
            ema_ratio: 1.0,
        }
    }

    pub fn observe(&mut self, expected_frames: usize, actual_frames: usize) -> f64 {
        if expected_frames == 0 || actual_frames == 0 {
            return self.ema_ratio;
        }
        let ratio = (actual_frames as f64 / expected_frames as f64).clamp(0.98, 1.02);
        self.ema_ratio = self.ema_ratio * 0.9 + ratio * 0.1;
        self.ema_ratio
    }

    pub fn effective_rate(&self) -> u32 {
        ((self.nominal_rate as f64) * self.ema_ratio).round() as u32
    }
}

/// Bounded hotplug recovery tracker with exponential backoff.
#[derive(Debug, Clone)]
pub struct HotplugRecoveryTracker {
    consecutive_failures: u32,
    max_attempts: u32,
    base_backoff_ms: u64,
}

impl HotplugRecoveryTracker {
    pub fn new(max_attempts: u32, base_backoff_ms: u64) -> Self {
        Self {
            consecutive_failures: 0,
            max_attempts: max_attempts.max(1),
            base_backoff_ms: base_backoff_ms.max(10),
        }
    }

    pub fn next_backoff_ms(&mut self) -> Option<u64> {
        if self.consecutive_failures >= self.max_attempts {
            return None;
        }
        let shift = self.consecutive_failures.min(6);
        self.consecutive_failures += 1;
        Some(self.base_backoff_ms.saturating_mul(1u64 << shift))
    }

    pub fn mark_recovered(&mut self) {
        self.consecutive_failures = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(name: &str, is_input: bool, is_default: bool, rate: u32) -> AudioDeviceInfo {
        AudioDeviceInfo {
            name: name.into(),
            is_input,
            is_default,
            default_sample_rate: rate,
            channels: if is_input { 1 } else { 2 },
            sample_format: "F32".into(),
        }
    }

    #[test]
    fn bluetooth_a2dp_output_never_selects_hfp_headset_mic() {
        let outputs = vec![dev("Sony WH-1000XM5 (Bluetooth A2DP)", false, true, 48_000)];
        let inputs = vec![
            dev("Sony WH-1000XM5 Hands-Free (HFP)", true, true, 16_000),
            dev("Built-in Array Microphone", true, false, 48_000),
        ];

        let plan = plan_decoupled_audio_routing(
            &inputs,
            &outputs,
            BluetoothProfilePolicy::PreserveA2dpStereo,
        )
        .unwrap();

        assert_eq!(
            plan.input_device.as_deref(),
            Some("Built-in Array Microphone")
        );
        assert!(plan.a2dp_preserved);

        // If no independent mic exists, fail closed instead of downgrading A2DP.
        let bt_only_inputs = vec![dev("Sony WH-1000XM5 Hands-Free (HFP)", true, true, 16_000)];
        assert!(plan_decoupled_audio_routing(
            &bt_only_inputs,
            &outputs,
            BluetoothProfilePolicy::PreserveA2dpStereo,
        )
        .is_err());
    }

    #[test]
    fn clock_drift_and_hotplug_backoff_are_bounded() {
        let mut comp = ClockDriftCompensator::new(48_000);
        comp.observe(1000, 1005);
        assert!(comp.effective_rate() >= 48_000);

        let mut hp = HotplugRecoveryTracker::new(3, 50);
        assert_eq!(hp.next_backoff_ms(), Some(50));
        assert_eq!(hp.next_backoff_ms(), Some(100));
        assert_eq!(hp.next_backoff_ms(), Some(200));
        assert_eq!(hp.next_backoff_ms(), None);
        hp.mark_recovered();
        assert_eq!(hp.next_backoff_ms(), Some(50));
    }
}
