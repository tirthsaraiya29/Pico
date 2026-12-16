use pico_core::error::{PicoError, Result};
use pico_settings::{
    OnboardingStep, PicoSettings, SettingsSection, SettingsStore, ToolPolicyChoice, VerbosityLevel,
    WakeActivationMode,
};
use pico_ui::{HaloAnchor, HaloVisibilityMode, ThemeMode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

/// Live subsystem diagnostic report rendered in Settings Diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticsSnapshot {
    pub os: String,
    pub arch: String,
    pub display_server: String,
    pub audio_backend: String,
    pub daemon_online: bool,
    pub schema_version: u32,
}

/// Bridges `pico-desktop` native Settings UI and IPC/web `update(key, value)` calls
/// to atomic `SettingsStore` persistence and live validation.
pub struct SettingsBridge {
    store: SettingsStore,
    pub settings: PicoSettings,
}

impl SettingsBridge {
    pub fn load_default() -> Result<Self> {
        Self::load_from_path(default_settings_path())
    }

    pub fn load_from_path(path: impl Into<PathBuf>) -> Result<Self> {
        let store = SettingsStore::new(path.into());
        let (settings, _recovered) = store.load_or_recover()?;
        Ok(Self { store, settings })
    }

    pub fn in_memory_default() -> Self {
        Self {
            store: SettingsStore::new(std::env::temp_dir().join("pico_desktop_settings.toml")),
            settings: PicoSettings::default(),
        }
    }

    pub fn save(&self) -> Result<()> {
        self.settings.validate()?;
        self.store.save_atomic(&self.settings)
    }

    /// Reads the current typed value for any dot-delimited setting key across all 17 sections.
    pub fn get(&self, key: &str) -> Option<Value> {
        match key {
            // Onboarding
            "onboarding.completed" => Some(Value::Bool(self.settings.onboarding.completed)),
            "onboarding.skipped" => Some(Value::Bool(self.settings.onboarding.skipped)),
            // 1. General
            "general.launch_at_login" => Some(Value::Bool(self.settings.general.launch_at_login)),
            "general.global_shortcut" => {
                Some(Value::String(self.settings.general.global_shortcut.clone()))
            }
            "general.locale" => Some(Value::String(self.settings.general.locale.clone())),
            "general.verbosity" => Some(Value::String(
                verbosity_to_str(self.settings.general.verbosity).to_string(),
            )),
            // 2. Appearance
            "appearance.theme" => Some(Value::String(
                theme_to_str(self.settings.appearance.theme).to_string(),
            )),
            "appearance.reduced_motion" => {
                Some(Value::Bool(self.settings.appearance.reduced_motion))
            }
            "appearance.ui_scale" => serde_json::to_value(self.settings.appearance.ui_scale).ok(),
            // 3. Halo
            "halo.visibility_mode" => Some(Value::String(
                halo_visibility_to_str(self.settings.halo.visibility_mode).to_string(),
            )),
            "halo.target_monitor_index" => self
                .settings
                .halo
                .target_monitor_index
                .map(|i| Value::from(i as u64))
                .or(Some(Value::Null)),
            "halo.anchor" => Some(Value::String(
                halo_anchor_to_str(self.settings.halo.anchor).to_string(),
            )),
            "halo.compact_scale" => serde_json::to_value(self.settings.halo.compact_scale).ok(),
            "halo.click_to_barge_in" => Some(Value::Bool(self.settings.halo.click_to_barge_in)),
            "halo.reduced_motion" => Some(Value::Bool(self.settings.halo.reduced_motion)),
            // 4. Voice & Wake Phrase
            "voice_wake.activation_mode" => Some(Value::String(
                wake_mode_to_str(self.settings.voice_wake.activation_mode).to_string(),
            )),
            "voice_wake.wake_phrase" => {
                Some(Value::String(self.settings.voice_wake.wake_phrase.clone()))
            }
            "voice_wake.sensitivity_threshold" => {
                serde_json::to_value(self.settings.voice_wake.sensitivity_threshold).ok()
            }
            "voice_wake.speaker_verification_enabled" => Some(Value::Bool(
                self.settings.voice_wake.speaker_verification_enabled,
            )),
            "voice_wake.speaker_verification_threshold" => {
                serde_json::to_value(self.settings.voice_wake.speaker_verification_threshold).ok()
            }
            // 5. Microphones
            "microphones.selected_device" => Some(
                self.settings
                    .microphones
                    .selected_device
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            ),
            "microphones.automatic_gain_control" => Some(Value::Bool(
                self.settings.microphones.automatic_gain_control,
            )),
            "microphones.noise_suppression" => {
                Some(Value::Bool(self.settings.microphones.noise_suppression))
            }
            "microphones.acoustic_echo_cancellation" => Some(Value::Bool(
                self.settings.microphones.acoustic_echo_cancellation,
            )),
            "microphones.calibration_gain_db" => {
                serde_json::to_value(self.settings.microphones.calibration_gain_db).ok()
            }
            // 6. Speakers & Bluetooth
            "speakers_bluetooth.selected_output_device" => Some(
                self.settings
                    .speakers_bluetooth
                    .selected_output_device
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            ),
            "speakers_bluetooth.lock_bluetooth_a2dp_stereo" => Some(Value::Bool(
                self.settings.speakers_bluetooth.lock_bluetooth_a2dp_stereo,
            )),
            "speakers_bluetooth.output_volume_percent" => Some(Value::from(
                self.settings.speakers_bluetooth.output_volume_percent,
            )),
            // 7. Speech Recognition
            "speech_recognition.engine" => Some(Value::String(
                self.settings.speech_recognition.engine.clone(),
            )),
            "speech_recognition.endpoint_silence_ms" => Some(Value::from(
                self.settings.speech_recognition.endpoint_silence_ms,
            )),
            "speech_recognition.punctuation_and_casing" => Some(Value::Bool(
                self.settings.speech_recognition.punctuation_and_casing,
            )),
            "speech_recognition.multilingual_enabled" => Some(Value::Bool(
                self.settings.speech_recognition.multilingual_enabled,
            )),
            "speech_recognition.custom_vocabulary" => {
                serde_json::to_value(&self.settings.speech_recognition.custom_vocabulary).ok()
            }
            // 8. Speech Synthesis
            "speech_synthesis.engine" => {
                Some(Value::String(self.settings.speech_synthesis.engine.clone()))
            }
            "speech_synthesis.voice_id" => Some(
                self.settings
                    .speech_synthesis
                    .voice_id
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            ),
            "speech_synthesis.speaking_rate" => {
                serde_json::to_value(self.settings.speech_synthesis.speaking_rate).ok()
            }
            "speech_synthesis.pitch_scale" => {
                serde_json::to_value(self.settings.speech_synthesis.pitch_scale).ok()
            }
            "speech_synthesis.streaming_enabled" => Some(Value::Bool(
                self.settings.speech_synthesis.streaming_enabled,
            )),
            "speech_synthesis.barge_in_enabled" => {
                Some(Value::Bool(self.settings.speech_synthesis.barge_in_enabled))
            }
            // 9. Decision Models
            "decision_models.provider_id" => Some(Value::String(
                self.settings.decision_models.provider_id.clone(),
            )),
            "decision_models.model_id" => Some(Value::String(
                self.settings.decision_models.model_id.clone(),
            )),
            "decision_models.endpoint_url" => Some(Value::String(
                self.settings.decision_models.endpoint_url.clone(),
            )),
            "decision_models.confidence_threshold" => {
                serde_json::to_value(self.settings.decision_models.confidence_threshold).ok()
            }
            "decision_models.timeout_ms" => {
                Some(Value::from(self.settings.decision_models.timeout_ms))
            }
            "decision_models.idle_unload_secs" => {
                Some(Value::from(self.settings.decision_models.idle_unload_secs))
            }
            // 10. Advanced Models
            "advanced_models.enabled" => Some(Value::Bool(self.settings.advanced_models.enabled)),
            "advanced_models.provider_id" => Some(Value::String(
                self.settings.advanced_models.provider_id.clone(),
            )),
            "advanced_models.model_id" => Some(Value::String(
                self.settings.advanced_models.model_id.clone(),
            )),
            "advanced_models.auto_escalate_multi_step" => Some(Value::Bool(
                self.settings.advanced_models.auto_escalate_multi_step,
            )),
            "advanced_models.max_context_tokens" => Some(Value::from(
                self.settings.advanced_models.max_context_tokens,
            )),
            "advanced_models.max_output_tokens" => {
                Some(Value::from(self.settings.advanced_models.max_output_tokens))
            }
            // 11. Tool Permissions
            "tool_permissions.default_policy" => Some(Value::String(
                tool_policy_to_str(self.settings.tool_permissions.default_policy).to_string(),
            )),
            "tool_permissions.confirm_destructive_actions" => Some(Value::Bool(
                self.settings.tool_permissions.confirm_destructive_actions,
            )),
            "tool_permissions.allowlisted_paths" => {
                serde_json::to_value(&self.settings.tool_permissions.allowlisted_paths).ok()
            }
            // 12. Application Integrations
            "application_integrations.browser_integration_enabled" => Some(Value::Bool(
                self.settings
                    .application_integrations
                    .browser_integration_enabled,
            )),
            "application_integrations.accessibility_bridge_enabled" => Some(Value::Bool(
                self.settings
                    .application_integrations
                    .accessibility_bridge_enabled,
            )),
            "application_integrations.app_adapters_enabled" => Some(Value::Bool(
                self.settings.application_integrations.app_adapters_enabled,
            )),
            // 13. Privacy
            "privacy.strict_mic_off_master" => {
                Some(Value::Bool(self.settings.privacy.strict_mic_off_master))
            }
            "privacy.emergency_mute_shortcut" => Some(Value::String(
                self.settings.privacy.emergency_mute_shortcut.clone(),
            )),
            "privacy.zero_audio_recording" => {
                Some(Value::Bool(self.settings.privacy.zero_audio_recording))
            }
            "privacy.redact_decision_traces" => {
                Some(Value::Bool(self.settings.privacy.redact_decision_traces))
            }
            // 14. Performance
            "performance.lazy_model_loading" => {
                Some(Value::Bool(self.settings.performance.lazy_model_loading))
            }
            "performance.model_idle_unload_secs" => Some(Value::from(
                self.settings.performance.model_idle_unload_secs,
            )),
            "performance.background_cpu_limit_percent" => Some(Value::from(
                self.settings.performance.background_cpu_limit_percent,
            )),
            "performance.decision_cache_max_entries" => Some(Value::from(
                self.settings.performance.decision_cache_max_entries,
            )),
            "performance.decision_cache_ttl_secs" => Some(Value::from(
                self.settings.performance.decision_cache_ttl_secs,
            )),
            // 16. Updates
            "updates.channel" => Some(Value::String(self.settings.updates.channel.clone())),
            "updates.auto_check" => Some(Value::Bool(self.settings.updates.auto_check)),
            _ => None,
        }
    }

    /// Validates, mutates, and atomically persists any dot-delimited setting key.
    /// Rolls back in-memory state if validation or persistence fails.
    pub fn update(&mut self, key: &str, value: Value) -> Result<()> {
        let previous = self.settings.clone();
        if let Err(err) = self.apply_key_value(key, value) {
            self.settings = previous;
            return Err(err);
        }
        if let Err(err) = self.save() {
            self.settings = previous;
            return Err(err);
        }
        Ok(())
    }

    fn apply_key_value(&mut self, key: &str, value: Value) -> Result<()> {
        match key {
            "onboarding.completed" => {
                self.settings.onboarding.completed = expect_bool(&value, key)?
            }
            "onboarding.skipped" => self.settings.onboarding.skipped = expect_bool(&value, key)?,
            // 1. General
            "general.launch_at_login" => {
                self.settings.general.launch_at_login = expect_bool(&value, key)?;
            }
            "general.global_shortcut" => {
                self.settings.general.global_shortcut = expect_non_empty_string(&value, key)?;
            }
            "general.locale" => {
                self.settings.general.locale = expect_non_empty_string(&value, key)?;
            }
            "general.verbosity" => {
                self.settings.general.verbosity = parse_verbosity(&expect_string(&value, key)?)?;
            }
            // 2. Appearance
            "appearance.theme" => {
                self.settings.appearance.theme = parse_theme(&expect_string(&value, key)?)?;
            }
            "appearance.reduced_motion" => {
                let reduced = expect_bool(&value, key)?;
                self.settings.appearance.reduced_motion = reduced;
                self.settings.halo.reduced_motion = reduced;
            }
            "appearance.ui_scale" => {
                self.settings.appearance.ui_scale = expect_f32(&value, key)?;
            }
            // 3. Halo
            "halo.visibility_mode" => {
                self.settings.halo.visibility_mode =
                    parse_halo_visibility(&expect_string(&value, key)?)?;
            }
            "halo.target_monitor_index" => {
                self.settings.halo.target_monitor_index = parse_optional_usize(&value, key)?;
            }
            "halo.anchor" => {
                self.settings.halo.anchor = parse_halo_anchor(&expect_string(&value, key)?)?;
            }
            "halo.compact_scale" => {
                self.settings.halo.compact_scale = expect_f32(&value, key)?;
            }
            "halo.click_to_barge_in" => {
                self.settings.halo.click_to_barge_in = expect_bool(&value, key)?;
            }
            "halo.reduced_motion" => {
                let reduced = expect_bool(&value, key)?;
                self.settings.halo.reduced_motion = reduced;
                self.settings.appearance.reduced_motion = reduced;
            }
            // 4. Voice & Wake Phrase
            "voice_wake.activation_mode" => {
                let mode = parse_wake_mode(&expect_string(&value, key)?)?;
                self.settings.voice_wake.activation_mode = mode;
                self.settings.privacy.strict_mic_off_master =
                    mode == WakeActivationMode::StrictMicOff;
            }
            "voice_wake.wake_phrase" => {
                self.settings.voice_wake.wake_phrase = expect_non_empty_string(&value, key)?;
            }
            "voice_wake.sensitivity_threshold" => {
                self.settings.voice_wake.sensitivity_threshold = expect_f32(&value, key)?;
            }
            "voice_wake.speaker_verification_enabled" => {
                self.settings.voice_wake.speaker_verification_enabled = expect_bool(&value, key)?;
            }
            "voice_wake.speaker_verification_threshold" => {
                self.settings.voice_wake.speaker_verification_threshold = expect_f32(&value, key)?;
            }
            // 5. Microphones
            "microphones.selected_device" => {
                self.settings.microphones.selected_device = parse_optional_string(&value, key)?;
            }
            "microphones.automatic_gain_control" => {
                self.settings.microphones.automatic_gain_control = expect_bool(&value, key)?;
            }
            "microphones.noise_suppression" => {
                self.settings.microphones.noise_suppression = expect_bool(&value, key)?;
            }
            "microphones.acoustic_echo_cancellation" => {
                self.settings.microphones.acoustic_echo_cancellation = expect_bool(&value, key)?;
            }
            "microphones.calibration_gain_db" => {
                let gain = expect_f32(&value, key)?;
                if !(-24.0..=24.0).contains(&gain) {
                    return Err(PicoError::Config(format!(
                        "{key} must be between -24.0 and 24.0 dB"
                    )));
                }
                self.settings.microphones.calibration_gain_db = gain;
            }
            // 6. Speakers & Bluetooth
            "speakers_bluetooth.selected_output_device" => {
                self.settings.speakers_bluetooth.selected_output_device =
                    parse_optional_string(&value, key)?;
            }
            "speakers_bluetooth.lock_bluetooth_a2dp_stereo" => {
                self.settings.speakers_bluetooth.lock_bluetooth_a2dp_stereo =
                    expect_bool(&value, key)?;
            }
            "speakers_bluetooth.output_volume_percent" => {
                self.settings.speakers_bluetooth.output_volume_percent = expect_u8(&value, key)?;
            }
            // 7. Speech Recognition
            "speech_recognition.engine" => {
                self.settings.speech_recognition.engine = expect_non_empty_string(&value, key)?;
            }
            "speech_recognition.endpoint_silence_ms" => {
                self.settings.speech_recognition.endpoint_silence_ms = expect_u64(&value, key)?;
            }
            "speech_recognition.punctuation_and_casing" => {
                self.settings.speech_recognition.punctuation_and_casing = expect_bool(&value, key)?;
            }
            "speech_recognition.multilingual_enabled" => {
                self.settings.speech_recognition.multilingual_enabled = expect_bool(&value, key)?;
            }
            "speech_recognition.custom_vocabulary" => {
                self.settings.speech_recognition.custom_vocabulary =
                    parse_string_list(&value, key)?;
            }
            // 8. Speech Synthesis
            "speech_synthesis.engine" => {
                self.settings.speech_synthesis.engine = expect_non_empty_string(&value, key)?;
            }
            "speech_synthesis.voice_id" => {
                self.settings.speech_synthesis.voice_id = parse_optional_string(&value, key)?;
            }
            "speech_synthesis.speaking_rate" => {
                self.settings.speech_synthesis.speaking_rate = expect_f32(&value, key)?;
            }
            "speech_synthesis.pitch_scale" => {
                let pitch = expect_f32(&value, key)?;
                if !(0.5..=2.0).contains(&pitch) {
                    return Err(PicoError::Config(format!(
                        "{key} must be between 0.5 and 2.0"
                    )));
                }
                self.settings.speech_synthesis.pitch_scale = pitch;
            }
            "speech_synthesis.streaming_enabled" => {
                self.settings.speech_synthesis.streaming_enabled = expect_bool(&value, key)?;
            }
            "speech_synthesis.barge_in_enabled" => {
                self.settings.speech_synthesis.barge_in_enabled = expect_bool(&value, key)?;
            }
            // 9. Decision Models
            "decision_models.provider_id" => {
                self.settings.decision_models.provider_id = expect_non_empty_string(&value, key)?;
            }
            "decision_models.model_id" => {
                self.settings.decision_models.model_id = expect_non_empty_string(&value, key)?;
            }
            "decision_models.endpoint_url" => {
                self.settings.decision_models.endpoint_url = expect_non_empty_string(&value, key)?;
            }
            "decision_models.confidence_threshold" => {
                self.settings.decision_models.confidence_threshold = expect_f32(&value, key)?;
            }
            "decision_models.timeout_ms" => {
                let ms = expect_u64(&value, key)?;
                if !(250..=120_000).contains(&ms) {
                    return Err(PicoError::Config(format!(
                        "{key} must be between 250 and 120000 ms"
                    )));
                }
                self.settings.decision_models.timeout_ms = ms;
            }
            "decision_models.idle_unload_secs" => {
                self.settings.decision_models.idle_unload_secs = expect_u64(&value, key)?;
            }
            // 10. Advanced Models
            "advanced_models.enabled" => {
                self.settings.advanced_models.enabled = expect_bool(&value, key)?;
            }
            "advanced_models.provider_id" => {
                self.settings.advanced_models.provider_id = expect_non_empty_string(&value, key)?;
            }
            "advanced_models.model_id" => {
                self.settings.advanced_models.model_id = expect_non_empty_string(&value, key)?;
            }
            "advanced_models.auto_escalate_multi_step" => {
                self.settings.advanced_models.auto_escalate_multi_step = expect_bool(&value, key)?;
            }
            "advanced_models.max_context_tokens" => {
                let tokens = expect_usize(&value, key)?;
                if tokens < 256 {
                    return Err(PicoError::Config(format!("{key} must be >= 256")));
                }
                self.settings.advanced_models.max_context_tokens = tokens;
            }
            "advanced_models.max_output_tokens" => {
                let tokens = expect_usize(&value, key)?;
                if tokens < 64 {
                    return Err(PicoError::Config(format!("{key} must be >= 64")));
                }
                self.settings.advanced_models.max_output_tokens = tokens;
            }
            // 11. Tool Permissions
            "tool_permissions.default_policy" => {
                self.settings.tool_permissions.default_policy =
                    parse_tool_policy(&expect_string(&value, key)?)?;
            }
            "tool_permissions.confirm_destructive_actions" => {
                self.settings.tool_permissions.confirm_destructive_actions =
                    expect_bool(&value, key)?;
            }
            "tool_permissions.allowlisted_paths" => {
                self.settings.tool_permissions.allowlisted_paths = parse_string_list(&value, key)?;
            }
            // 12. Application Integrations
            "application_integrations.browser_integration_enabled" => {
                self.settings
                    .application_integrations
                    .browser_integration_enabled = expect_bool(&value, key)?;
            }
            "application_integrations.accessibility_bridge_enabled" => {
                self.settings
                    .application_integrations
                    .accessibility_bridge_enabled = expect_bool(&value, key)?;
            }
            "application_integrations.app_adapters_enabled" => {
                self.settings.application_integrations.app_adapters_enabled =
                    expect_bool(&value, key)?;
            }
            // 13. Privacy
            "privacy.strict_mic_off_master" => {
                let strict = expect_bool(&value, key)?;
                self.settings.privacy.strict_mic_off_master = strict;
                if strict {
                    self.settings.voice_wake.activation_mode = WakeActivationMode::StrictMicOff;
                }
            }
            "privacy.emergency_mute_shortcut" => {
                self.settings.privacy.emergency_mute_shortcut =
                    expect_non_empty_string(&value, key)?;
            }
            "privacy.zero_audio_recording" => {
                self.settings.privacy.zero_audio_recording = expect_bool(&value, key)?;
            }
            "privacy.redact_decision_traces" => {
                self.settings.privacy.redact_decision_traces = expect_bool(&value, key)?;
            }
            // 14. Performance
            "performance.lazy_model_loading" => {
                self.settings.performance.lazy_model_loading = expect_bool(&value, key)?;
            }
            "performance.model_idle_unload_secs" => {
                self.settings.performance.model_idle_unload_secs = expect_u64(&value, key)?;
            }
            "performance.background_cpu_limit_percent" => {
                let pct = expect_u8(&value, key)?;
                if !(10..=100).contains(&pct) {
                    return Err(PicoError::Config(format!(
                        "{key} must be between 10 and 100"
                    )));
                }
                self.settings.performance.background_cpu_limit_percent = pct;
            }
            "performance.decision_cache_max_entries" => {
                let entries = expect_usize(&value, key)?;
                if entries == 0 {
                    return Err(PicoError::Config(format!("{key} must be >= 1")));
                }
                self.settings.performance.decision_cache_max_entries = entries;
            }
            "performance.decision_cache_ttl_secs" => {
                self.settings.performance.decision_cache_ttl_secs = expect_u64(&value, key)?;
            }
            // 16. Updates
            "updates.channel" => {
                let ch = expect_string(&value, key)?;
                match ch.as_str() {
                    "stable" | "beta" => self.settings.updates.channel = ch,
                    _ => {
                        return Err(PicoError::Config(format!(
                            "Invalid updates.channel '{ch}', expected stable|beta"
                        )));
                    }
                }
            }
            "updates.auto_check" => {
                self.settings.updates.auto_check = expect_bool(&value, key)?;
            }
            _ => {
                return Err(PicoError::Config(format!("Unknown setting key '{key}'")));
            }
        }
        Ok(())
    }

    pub fn advance_onboarding(&mut self, next: OnboardingStep) -> Result<()> {
        self.settings.onboarding.current_step = next;
        if next == OnboardingStep::Completed {
            self.settings.onboarding.completed = true;
            self.settings.onboarding.skipped = false;
        }
        self.save()
    }

    pub fn skip_onboarding(&mut self) -> Result<()> {
        self.settings.onboarding.skipped = true;
        self.settings.onboarding.completed = true;
        self.save()
    }

    pub fn reset_section(&mut self, section: SettingsSection) -> Result<()> {
        let previous = self.settings.clone();
        if let Err(err) = self.settings.reset_section(section) {
            self.settings = previous;
            return Err(err);
        }
        if let Err(err) = self.save() {
            self.settings = previous;
            return Err(err);
        }
        Ok(())
    }

    pub fn reset_all_to_defaults(&mut self) -> Result<()> {
        let previous = self.settings.clone();
        self.settings = PicoSettings::default();
        if let Err(err) = self.save() {
            self.settings = previous;
            return Err(err);
        }
        Ok(())
    }

    pub fn export_settings_json(&self) -> Result<String> {
        self.store.export_json(&self.settings)
    }

    pub fn export_redacted_diagnostics_json(&self, daemon_online: bool) -> Result<String> {
        let snap = self.diagnostics(daemon_online);
        serde_json::to_string_pretty(&serde_json::json!({
            "diagnostics": snap,
            "strict_mic_off_master": self.settings.privacy.strict_mic_off_master,
            "zero_audio_recording": self.settings.privacy.zero_audio_recording,
            "redact_decision_traces": self.settings.privacy.redact_decision_traces,
            "stt_engine": self.settings.speech_recognition.engine,
            "tts_engine": self.settings.speech_synthesis.engine,
            "lazy_model_loading": self.settings.performance.lazy_model_loading,
            "lock_bluetooth_a2dp_stereo": self.settings.speakers_bluetooth.lock_bluetooth_a2dp_stereo,
        }))
        .map_err(|e| PicoError::Serialization(e.to_string()))
    }

    pub fn diagnostics(&self, daemon_online: bool) -> DiagnosticsSnapshot {
        let display_server = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            "Wayland"
        } else if std::env::var_os("DISPLAY").is_some() {
            "X11"
        } else if cfg!(target_os = "windows") {
            "Win32"
        } else {
            "Headless"
        };
        DiagnosticsSnapshot {
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            display_server: display_server.to_string(),
            audio_backend: if cfg!(target_os = "windows") {
                "WASAPI"
            } else {
                "PipeWire/ALSA"
            }
            .to_string(),
            daemon_online,
            schema_version: self.settings.schema_version,
        }
    }
}

fn expect_bool(v: &Value, key: &str) -> Result<bool> {
    v.as_bool()
        .ok_or_else(|| PicoError::Config(format!("Expected boolean for '{key}'")))
}

fn expect_string(v: &Value, key: &str) -> Result<String> {
    v.as_str()
        .map(ToString::to_string)
        .ok_or_else(|| PicoError::Config(format!("Expected string for '{key}'")))
}

fn expect_non_empty_string(v: &Value, key: &str) -> Result<String> {
    let s = expect_string(v, key)?;
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Err(PicoError::Config(format!("'{key}' must not be empty")));
    }
    Ok(trimmed.to_string())
}

fn parse_optional_string(v: &Value, key: &str) -> Result<Option<String>> {
    match v {
        Value::Null => Ok(None),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        _ => Err(PicoError::Config(format!(
            "Expected string or null for '{key}'"
        ))),
    }
}

fn parse_optional_usize(v: &Value, key: &str) -> Result<Option<usize>> {
    match v {
        Value::Null => Ok(None),
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                Ok(Some(u as usize))
            } else if let Some(i) = n.as_i64() {
                if i < 0 {
                    Ok(None)
                } else {
                    Ok(Some(i as usize))
                }
            } else {
                Err(PicoError::Config(format!(
                    "Expected integer or null for '{key}'"
                )))
            }
        }
        _ => Err(PicoError::Config(format!(
            "Expected integer or null for '{key}'"
        ))),
    }
}

fn expect_f32(v: &Value, key: &str) -> Result<f32> {
    v.as_f64()
        .map(|f| f as f32)
        .ok_or_else(|| PicoError::Config(format!("Expected number for '{key}'")))
}

fn expect_u64(v: &Value, key: &str) -> Result<u64> {
    v.as_u64()
        .ok_or_else(|| PicoError::Config(format!("Expected non-negative integer for '{key}'")))
}

fn expect_u8(v: &Value, key: &str) -> Result<u8> {
    let raw = expect_u64(v, key)?;
    u8::try_from(raw).map_err(|_| PicoError::Config(format!("Value out of u8 range for '{key}'")))
}

fn expect_usize(v: &Value, key: &str) -> Result<usize> {
    let raw = expect_u64(v, key)?;
    usize::try_from(raw)
        .map_err(|_| PicoError::Config(format!("Value out of usize range for '{key}'")))
}

fn parse_string_list(v: &Value, key: &str) -> Result<Vec<String>> {
    match v {
        Value::Array(arr) => arr
            .iter()
            .map(|item| {
                item.as_str()
                    .map(|s| s.trim().to_string())
                    .ok_or_else(|| PicoError::Config(format!("Expected string element in '{key}'")))
            })
            .collect(),
        Value::String(s) => Ok(s
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(ToString::to_string)
            .collect()),
        _ => Err(PicoError::Config(format!(
            "Expected string array or comma list for '{key}'"
        ))),
    }
}

fn verbosity_to_str(v: VerbosityLevel) -> &'static str {
    match v {
        VerbosityLevel::Concise => "concise",
        VerbosityLevel::Balanced => "balanced",
        VerbosityLevel::Detailed => "detailed",
    }
}

fn parse_verbosity(s: &str) -> Result<VerbosityLevel> {
    match s {
        "concise" | "Concise" => Ok(VerbosityLevel::Concise),
        "balanced" | "Balanced" => Ok(VerbosityLevel::Balanced),
        "detailed" | "Detailed" => Ok(VerbosityLevel::Detailed),
        _ => Err(PicoError::Config(format!(
            "Invalid general.verbosity '{s}'"
        ))),
    }
}

fn theme_to_str(t: ThemeMode) -> &'static str {
    match t {
        ThemeMode::System => "system",
        ThemeMode::Dark => "dark",
        ThemeMode::Light => "light",
        ThemeMode::HighContrast => "high_contrast",
    }
}

fn parse_theme(s: &str) -> Result<ThemeMode> {
    match s {
        "system" | "System" => Ok(ThemeMode::System),
        "dark" | "Dark" => Ok(ThemeMode::Dark),
        "light" | "Light" => Ok(ThemeMode::Light),
        "high_contrast" | "HighContrast" => Ok(ThemeMode::HighContrast),
        _ => Err(PicoError::Config(format!("Invalid appearance.theme '{s}'"))),
    }
}

fn halo_visibility_to_str(v: HaloVisibilityMode) -> &'static str {
    match v {
        HaloVisibilityMode::AutoHideIdle => "auto_hide_idle",
        HaloVisibilityMode::AlwaysMinimal => "always_minimal",
    }
}

fn parse_halo_visibility(s: &str) -> Result<HaloVisibilityMode> {
    match s {
        "auto_hide_idle" | "AutoHideIdle" => Ok(HaloVisibilityMode::AutoHideIdle),
        "always_minimal" | "AlwaysMinimal" => Ok(HaloVisibilityMode::AlwaysMinimal),
        _ => Err(PicoError::Config(format!(
            "Invalid halo.visibility_mode '{s}'"
        ))),
    }
}

fn halo_anchor_to_str(a: HaloAnchor) -> &'static str {
    match a {
        HaloAnchor::TopCenter => "top_center",
        HaloAnchor::BottomCenter => "bottom_center",
        HaloAnchor::TopRight => "top_right",
        HaloAnchor::BottomRight => "bottom_right",
        HaloAnchor::TopLeft => "top_left",
        HaloAnchor::BottomLeft => "bottom_left",
    }
}

fn parse_halo_anchor(s: &str) -> Result<HaloAnchor> {
    match s {
        "top_center" | "TopCenter" => Ok(HaloAnchor::TopCenter),
        "bottom_center" | "BottomCenter" => Ok(HaloAnchor::BottomCenter),
        "top_right" | "TopRight" => Ok(HaloAnchor::TopRight),
        "bottom_right" | "BottomRight" => Ok(HaloAnchor::BottomRight),
        "top_left" | "TopLeft" => Ok(HaloAnchor::TopLeft),
        "bottom_left" | "BottomLeft" => Ok(HaloAnchor::BottomLeft),
        _ => Err(PicoError::Config(format!("Invalid halo.anchor '{s}'"))),
    }
}

fn wake_mode_to_str(m: WakeActivationMode) -> &'static str {
    match m {
        WakeActivationMode::StrictMicOff => "strict_mic_off",
        WakeActivationMode::HardwareWake => "hardware_wake",
        WakeActivationMode::SoftwareWakeExplicit => "software_wake_explicit",
    }
}

fn parse_wake_mode(s: &str) -> Result<WakeActivationMode> {
    match s {
        "strict_mic_off" | "StrictMicOff" => Ok(WakeActivationMode::StrictMicOff),
        "hardware_wake" | "HardwareWake" => Ok(WakeActivationMode::HardwareWake),
        "software_wake_explicit" | "SoftwareWakeExplicit" => {
            Ok(WakeActivationMode::SoftwareWakeExplicit)
        }
        _ => Err(PicoError::Config(format!(
            "Invalid voice_wake.activation_mode '{s}'"
        ))),
    }
}

fn tool_policy_to_str(p: ToolPolicyChoice) -> &'static str {
    match p {
        ToolPolicyChoice::Allow => "allow",
        ToolPolicyChoice::Ask => "ask",
        ToolPolicyChoice::Deny => "deny",
    }
}

fn parse_tool_policy(s: &str) -> Result<ToolPolicyChoice> {
    match s {
        "allow" | "Allow" => Ok(ToolPolicyChoice::Allow),
        "ask" | "Ask" => Ok(ToolPolicyChoice::Ask),
        "deny" | "Deny" => Ok(ToolPolicyChoice::Deny),
        _ => Err(PicoError::Config(format!(
            "Invalid tool_permissions.default_policy '{s}'"
        ))),
    }
}

fn default_settings_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("Pico").join("settings.toml");
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("pico").join("settings.toml");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join(".config")
            .join("pico")
            .join("settings.toml");
    }
    PathBuf::from("data/settings.toml")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn settings_bridge_handles_onboarding_privacy_and_diagnostics() {
        let mut bridge = SettingsBridge::in_memory_default();
        bridge
            .update("privacy.strict_mic_off_master", Value::Bool(true))
            .unwrap();
        assert_eq!(
            bridge.settings.voice_wake.activation_mode,
            WakeActivationMode::StrictMicOff
        );
        bridge
            .advance_onboarding(OnboardingStep::AudioDevices)
            .unwrap();
        assert!(!bridge.settings.onboarding.completed);
        bridge.skip_onboarding().unwrap();
        assert!(bridge.settings.onboarding.completed);
        let diag = bridge.diagnostics(false);
        assert_eq!(diag.schema_version, pico_settings::SETTINGS_SCHEMA_VERSION);
        let _ = std::fs::remove_file(std::env::temp_dir().join("pico_desktop_settings.toml"));
    }

    #[test]
    fn settings_bridge_round_trips_all_17_sections_to_toml_on_disk() {
        let dir = std::env::temp_dir().join(format!(
            "pico_settings_bridge_17_{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let path = dir.join("settings.toml");
        let mut bridge = SettingsBridge::load_from_path(&path).unwrap();

        let updates: Vec<(&str, Value)> = vec![
            // 1. General
            ("general.launch_at_login", json!(true)),
            ("general.global_shortcut", json!("Ctrl+Shift+P")),
            ("general.locale", json!("en-GB")),
            ("general.verbosity", json!("detailed")),
            // 2. Appearance
            ("appearance.theme", json!("high_contrast")),
            ("appearance.reduced_motion", json!(true)),
            ("appearance.ui_scale", json!(1.25)),
            // 3. Halo
            ("halo.visibility_mode", json!("always_minimal")),
            ("halo.target_monitor_index", json!(1)),
            ("halo.anchor", json!("bottom_right")),
            ("halo.compact_scale", json!(1.2)),
            ("halo.click_to_barge_in", json!(false)),
            // 4. Voice & Wake
            ("voice_wake.activation_mode", json!("hardware_wake")),
            ("voice_wake.wake_phrase", json!("Pico")),
            ("voice_wake.sensitivity_threshold", json!(0.72)),
            ("voice_wake.speaker_verification_enabled", json!(true)),
            ("voice_wake.speaker_verification_threshold", json!(0.8)),
            // 5. Microphones
            ("microphones.selected_device", json!("Studio USB Mic")),
            ("microphones.automatic_gain_control", json!(false)),
            ("microphones.noise_suppression", json!(false)),
            ("microphones.acoustic_echo_cancellation", json!(false)),
            ("microphones.calibration_gain_db", json!(3.5)),
            // 6. Speakers & Bluetooth
            (
                "speakers_bluetooth.selected_output_device",
                json!("WH-1000XM5"),
            ),
            ("speakers_bluetooth.lock_bluetooth_a2dp_stereo", json!(true)),
            ("speakers_bluetooth.output_volume_percent", json!(65)),
            // 7. Speech Recognition
            ("speech_recognition.engine", json!("parakeet")),
            ("speech_recognition.endpoint_silence_ms", json!(900)),
            ("speech_recognition.punctuation_and_casing", json!(false)),
            ("speech_recognition.multilingual_enabled", json!(true)),
            (
                "speech_recognition.custom_vocabulary",
                json!(["Pico", "Rust", "Wayland"]),
            ),
            // 8. Speech Synthesis
            ("speech_synthesis.engine", json!("piper")),
            ("speech_synthesis.voice_id", json!("en_US-lessac-medium")),
            ("speech_synthesis.speaking_rate", json!(1.15)),
            ("speech_synthesis.pitch_scale", json!(1.05)),
            ("speech_synthesis.streaming_enabled", json!(false)),
            ("speech_synthesis.barge_in_enabled", json!(false)),
            // 9. Decision Models
            ("decision_models.provider_id", json!("ollama")),
            ("decision_models.model_id", json!("qwen2.5:3b")),
            (
                "decision_models.endpoint_url",
                json!("http://127.0.0.1:11434"),
            ),
            ("decision_models.confidence_threshold", json!(0.82)),
            ("decision_models.timeout_ms", json!(4500)),
            ("decision_models.idle_unload_secs", json!(180)),
            // 10. Advanced Models
            ("advanced_models.enabled", json!(true)),
            ("advanced_models.provider_id", json!("anthropic")),
            ("advanced_models.model_id", json!("claude-sonnet")),
            ("advanced_models.auto_escalate_multi_step", json!(true)),
            ("advanced_models.max_context_tokens", json!(32768)),
            ("advanced_models.max_output_tokens", json!(4096)),
            // 11. Tool Permissions
            ("tool_permissions.default_policy", json!("allow")),
            ("tool_permissions.confirm_destructive_actions", json!(false)),
            (
                "tool_permissions.allowlisted_paths",
                json!(["/tmp/pico_sandbox"]),
            ),
            // 12. Application Integrations
            (
                "application_integrations.browser_integration_enabled",
                json!(false),
            ),
            (
                "application_integrations.accessibility_bridge_enabled",
                json!(true),
            ),
            (
                "application_integrations.app_adapters_enabled",
                json!(false),
            ),
            // 13. Privacy
            ("privacy.emergency_mute_shortcut", json!("Ctrl+Alt+M")),
            ("privacy.zero_audio_recording", json!(true)),
            ("privacy.redact_decision_traces", json!(true)),
            // 14. Performance
            ("performance.lazy_model_loading", json!(true)),
            ("performance.model_idle_unload_secs", json!(240)),
            ("performance.background_cpu_limit_percent", json!(50)),
            ("performance.decision_cache_max_entries", json!(256)),
            ("performance.decision_cache_ttl_secs", json!(45)),
            // 16. Updates
            ("updates.channel", json!("beta")),
            ("updates.auto_check", json!(false)),
        ];

        for (key, val) in &updates {
            bridge
                .update(key, val.clone())
                .unwrap_or_else(|e| panic!("failed update for {key}: {e}"));
        }

        // Reload fresh bridge from disk TOML and verify every single persisted value.
        let reloaded = SettingsBridge::load_from_path(&path).unwrap();
        for (key, expected) in &updates {
            let actual = reloaded
                .get(key)
                .unwrap_or_else(|| panic!("missing get() for {key}"));
            match (actual.as_f64(), expected.as_f64()) {
                (Some(a), Some(e)) => assert!(
                    (a - e).abs() < 1e-4,
                    "TOML round-trip mismatch for {key}: {a} vs {e}"
                ),
                _ => assert_eq!(actual, *expected, "TOML round-trip mismatch for {key}"),
            }
        }

        // 15. Diagnostics & 17. About: non-resettable and export real payloads.
        assert!(bridge.reset_section(SettingsSection::Diagnostics).is_err());
        assert!(bridge.reset_section(SettingsSection::About).is_err());
        let diag_json = reloaded.export_redacted_diagnostics_json(true).unwrap();
        assert!(diag_json.contains("\"daemon_online\": true"));
        let exported = reloaded.export_settings_json().unwrap();
        assert!(exported.contains("\"schema_version\""));

        // Invalid value rolls back without corrupting in-memory or disk state.
        assert!(bridge.update("appearance.ui_scale", json!(99.0)).is_err());
        assert_eq!(bridge.get("appearance.ui_scale"), Some(json!(1.25)));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
