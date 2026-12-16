use pico_core::error::{PicoError, Result};
use pico_ui::{HaloConfig, ThemeMode};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const SETTINGS_SCHEMA_VERSION: u32 = 2;

/// Identifiers for all 17 required Settings sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsSection {
    General,
    Appearance,
    Halo,
    VoiceAndWakePhrase,
    Microphones,
    SpeakersAndBluetooth,
    SpeechRecognition,
    SpeechSynthesis,
    DecisionModels,
    AdvancedModels,
    ToolPermissions,
    ApplicationIntegrations,
    Privacy,
    Performance,
    Diagnostics,
    Updates,
    About,
}

impl SettingsSection {
    /// Returns true if this section stores resettable user settings.
    pub const fn is_resettable(self) -> bool {
        !matches!(self, Self::Diagnostics | Self::About)
    }

    pub const ALL: [Self; 17] = [
        Self::General,
        Self::Appearance,
        Self::Halo,
        Self::VoiceAndWakePhrase,
        Self::Microphones,
        Self::SpeakersAndBluetooth,
        Self::SpeechRecognition,
        Self::SpeechSynthesis,
        Self::DecisionModels,
        Self::AdvancedModels,
        Self::ToolPermissions,
        Self::ApplicationIntegrations,
        Self::Privacy,
        Self::Performance,
        Self::Diagnostics,
        Self::Updates,
        Self::About,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Halo => "Halo",
            Self::VoiceAndWakePhrase => "Voice and wake phrase",
            Self::Microphones => "Microphones",
            Self::SpeakersAndBluetooth => "Speakers and Bluetooth",
            Self::SpeechRecognition => "Speech recognition",
            Self::SpeechSynthesis => "Speech synthesis",
            Self::DecisionModels => "Decision models",
            Self::AdvancedModels => "Advanced models",
            Self::ToolPermissions => "Tool permissions",
            Self::ApplicationIntegrations => "Application integrations",
            Self::Privacy => "Privacy",
            Self::Performance => "Performance",
            Self::Diagnostics => "Diagnostics",
            Self::Updates => "Updates",
            Self::About => "About",
        }
    }

    pub const fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::General => &[
                "startup",
                "autostart",
                "shortcut",
                "hotkey",
                "locale",
                "language",
                "verbosity",
            ],
            Self::Appearance => &[
                "theme",
                "dark",
                "light",
                "high contrast",
                "reduced motion",
                "dpi",
                "scale",
            ],
            Self::Halo => &["halo", "overlay", "monitor", "anchor", "idle", "barge-in"],
            Self::VoiceAndWakePhrase => &[
                "wake",
                "pico",
                "sensitivity",
                "enrollment",
                "speaker verification",
                "mic off",
            ],
            Self::Microphones => &[
                "mic",
                "input",
                "agc",
                "gain",
                "noise",
                "aec",
                "echo",
                "calibration",
            ],
            Self::SpeakersAndBluetooth => &[
                "speaker",
                "output",
                "bluetooth",
                "a2dp",
                "hfp",
                "volume",
                "echo test",
            ],
            Self::SpeechRecognition => &[
                "stt",
                "whisper",
                "parakeet",
                "moonshine",
                "punctuation",
                "dictionary",
                "multilingual",
            ],
            Self::SpeechSynthesis => &[
                "tts",
                "piper",
                "voice",
                "rate",
                "pitch",
                "streaming",
                "barge-in",
                "pronunciation",
            ],
            Self::DecisionModels => &[
                "decision",
                "model",
                "local",
                "gguf",
                "confidence",
                "timeout",
                "unload",
            ],
            Self::AdvancedModels => &["escalation", "reasoning", "context", "token", "budget"],
            Self::ToolPermissions => &[
                "tool",
                "permission",
                "allow",
                "deny",
                "confirmation",
                "receipt",
            ],
            Self::ApplicationIntegrations => &["browser", "uia", "at-spi", "portal", "adapter"],
            Self::Privacy => &[
                "privacy",
                "mic off",
                "mute",
                "redaction",
                "zero recording",
                "clear",
            ],
            Self::Performance => &["lazy", "unload", "cpu", "ram", "cache", "ttl"],
            Self::Diagnostics => &[
                "health", "audio", "display", "wayland", "x11", "logs", "export",
            ],
            Self::Updates => &["update", "channel", "migration", "rollback", "backup"],
            Self::About => &[
                "about", "pico", "version", "license", "import", "export", "reset",
            ],
        }
    }
}

/// First-run onboarding step progression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingStep {
    PrivacyMode,
    AudioDevices,
    WakeTest,
    DecisionModel,
    Completed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardingState {
    pub completed: bool,
    pub skipped: bool,
    pub current_step: OnboardingStep,
}

impl Default for OnboardingState {
    fn default() -> Self {
        Self {
            completed: false,
            skipped: false,
            current_step: OnboardingStep::PrivacyMode,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerbosityLevel {
    Concise,
    #[default]
    Balanced,
    Detailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneralSettings {
    pub launch_at_login: bool,
    pub global_shortcut: String,
    pub locale: String,
    pub verbosity: VerbosityLevel,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            launch_at_login: false,
            global_shortcut: "Ctrl+Shift+Space".into(),
            locale: "en-US".into(),
            verbosity: VerbosityLevel::Balanced,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppearanceSettings {
    pub theme: ThemeMode,
    pub reduced_motion: bool,
    pub ui_scale: f32,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            reduced_motion: false,
            ui_scale: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeActivationMode {
    #[default]
    StrictMicOff,
    HardwareWake,
    SoftwareWakeExplicit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceWakeSettings {
    pub activation_mode: WakeActivationMode,
    pub wake_phrase: String,
    pub sensitivity_threshold: f32,
    pub speaker_verification_enabled: bool,
    pub speaker_verification_threshold: f32,
}

impl Default for VoiceWakeSettings {
    fn default() -> Self {
        Self {
            activation_mode: WakeActivationMode::StrictMicOff,
            wake_phrase: "Pico".into(),
            sensitivity_threshold: 0.25,
            speaker_verification_enabled: false,
            speaker_verification_threshold: 0.82,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MicrophoneSettings {
    pub selected_device: Option<String>,
    pub automatic_gain_control: bool,
    pub noise_suppression: bool,
    pub acoustic_echo_cancellation: bool,
    pub calibration_gain_db: f32,
}

impl Default for MicrophoneSettings {
    fn default() -> Self {
        Self {
            selected_device: None,
            automatic_gain_control: true,
            noise_suppression: true,
            acoustic_echo_cancellation: true,
            calibration_gain_db: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeakerBluetoothSettings {
    pub selected_output_device: Option<String>,
    pub lock_bluetooth_a2dp_stereo: bool,
    pub output_volume_percent: u8,
}

impl Default for SpeakerBluetoothSettings {
    fn default() -> Self {
        Self {
            selected_output_device: None,
            lock_bluetooth_a2dp_stereo: true,
            output_volume_percent: 80,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechRecognitionSettings {
    pub engine: String,
    pub endpoint_silence_ms: u64,
    pub punctuation_and_casing: bool,
    pub multilingual_enabled: bool,
    pub custom_vocabulary: Vec<String>,
}

impl Default for SpeechRecognitionSettings {
    fn default() -> Self {
        Self {
            engine: "auto".into(),
            endpoint_silence_ms: 450,
            punctuation_and_casing: true,
            multilingual_enabled: false,
            custom_vocabulary: vec!["Pico".into()],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeechSynthesisSettings {
    pub engine: String,
    pub voice_id: Option<String>,
    pub speaking_rate: f32,
    pub pitch_scale: f32,
    pub streaming_enabled: bool,
    pub barge_in_enabled: bool,
    pub pronunciation_dictionary: HashMap<String, String>,
}

impl Default for SpeechSynthesisSettings {
    fn default() -> Self {
        Self {
            engine: "auto".into(),
            voice_id: None,
            speaking_rate: 1.0,
            pitch_scale: 1.0,
            streaming_enabled: true,
            barge_in_enabled: true,
            pronunciation_dictionary: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionModelSettings {
    pub provider_id: String,
    pub model_id: String,
    pub endpoint_url: String,
    pub confidence_threshold: f32,
    pub timeout_ms: u64,
    pub idle_unload_secs: u64,
}

impl Default for DecisionModelSettings {
    fn default() -> Self {
        Self {
            provider_id: "local-ranker".into(),
            model_id: "pico-decision-v2".into(),
            endpoint_url: "http://127.0.0.1:8080".into(),
            confidence_threshold: 0.65,
            timeout_ms: 3000,
            idle_unload_secs: 120,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdvancedModelSettings {
    pub enabled: bool,
    pub provider_id: String,
    pub model_id: String,
    pub auto_escalate_multi_step: bool,
    pub max_context_tokens: usize,
    pub max_output_tokens: usize,
}

impl Default for AdvancedModelSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            provider_id: "none".into(),
            model_id: String::new(),
            auto_escalate_multi_step: false,
            max_context_tokens: 8192,
            max_output_tokens: 1024,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolPolicyChoice {
    Allow,
    Ask,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPermissionSettings {
    pub default_policy: ToolPolicyChoice,
    pub confirm_destructive_actions: bool,
    pub per_tool_policies: HashMap<String, ToolPolicyChoice>,
    pub allowlisted_paths: Vec<String>,
}

impl Default for ToolPermissionSettings {
    fn default() -> Self {
        Self {
            default_policy: ToolPolicyChoice::Ask,
            confirm_destructive_actions: true,
            per_tool_policies: HashMap::new(),
            allowlisted_paths: vec![".".into()],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppIntegrationSettings {
    pub browser_integration_enabled: bool,
    pub accessibility_bridge_enabled: bool,
    pub app_adapters_enabled: bool,
}

impl Default for AppIntegrationSettings {
    fn default() -> Self {
        Self {
            browser_integration_enabled: true,
            accessibility_bridge_enabled: true,
            app_adapters_enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivacySettings {
    pub strict_mic_off_master: bool,
    pub emergency_mute_shortcut: String,
    pub zero_audio_recording: bool,
    pub redact_decision_traces: bool,
}

impl Default for PrivacySettings {
    fn default() -> Self {
        Self {
            strict_mic_off_master: true,
            emergency_mute_shortcut: "Ctrl+Shift+M".into(),
            zero_audio_recording: true,
            redact_decision_traces: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerformanceSettings {
    pub lazy_model_loading: bool,
    pub model_idle_unload_secs: u64,
    pub background_cpu_limit_percent: u8,
    pub decision_cache_max_entries: usize,
    pub decision_cache_ttl_secs: u64,
}

impl Default for PerformanceSettings {
    fn default() -> Self {
        Self {
            lazy_model_loading: true,
            model_idle_unload_secs: 120,
            background_cpu_limit_percent: 25,
            decision_cache_max_entries: 128,
            decision_cache_ttl_secs: 60,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateSettings {
    pub channel: String,
    pub auto_check: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            channel: "stable".into(),
            auto_check: true,
        }
    }
}

/// Complete, strongly typed Pico 2.0 Settings covering onboarding and all 17 sections.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PicoSettings {
    pub schema_version: u32,
    pub onboarding: OnboardingState,
    pub general: GeneralSettings,
    pub appearance: AppearanceSettings,
    pub halo: HaloConfig,
    pub voice_wake: VoiceWakeSettings,
    pub microphones: MicrophoneSettings,
    pub speakers_bluetooth: SpeakerBluetoothSettings,
    pub speech_recognition: SpeechRecognitionSettings,
    pub speech_synthesis: SpeechSynthesisSettings,
    pub decision_models: DecisionModelSettings,
    pub advanced_models: AdvancedModelSettings,
    pub tool_permissions: ToolPermissionSettings,
    pub application_integrations: AppIntegrationSettings,
    pub privacy: PrivacySettings,
    pub performance: PerformanceSettings,
    pub updates: UpdateSettings,
}

impl Default for PicoSettings {
    fn default() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            onboarding: OnboardingState::default(),
            general: GeneralSettings::default(),
            appearance: AppearanceSettings::default(),
            halo: HaloConfig::default(),
            voice_wake: VoiceWakeSettings::default(),
            microphones: MicrophoneSettings::default(),
            speakers_bluetooth: SpeakerBluetoothSettings::default(),
            speech_recognition: SpeechRecognitionSettings::default(),
            speech_synthesis: SpeechSynthesisSettings::default(),
            decision_models: DecisionModelSettings::default(),
            advanced_models: AdvancedModelSettings::default(),
            tool_permissions: ToolPermissionSettings::default(),
            application_integrations: AppIntegrationSettings::default(),
            privacy: PrivacySettings::default(),
            performance: PerformanceSettings::default(),
            updates: UpdateSettings::default(),
        }
    }
}

impl PicoSettings {
    pub fn validate(&self) -> Result<()> {
        if self.voice_wake.wake_phrase.trim() != "Pico" {
            return Err(PicoError::Config(
                "Wake phrase must be 'Pico' (single-utterance)".into(),
            ));
        }
        if !(0.5..=2.5).contains(&self.appearance.ui_scale) {
            return Err(PicoError::Config(
                "appearance.ui_scale must be in [0.5, 2.5]".into(),
            ));
        }
        if !(0.05..=0.99).contains(&self.voice_wake.sensitivity_threshold) {
            return Err(PicoError::Config(
                "voice_wake.sensitivity_threshold must be in [0.05, 0.99]".into(),
            ));
        }
        if !(0.5..=2.0).contains(&self.speech_synthesis.speaking_rate) {
            return Err(PicoError::Config(
                "speech_synthesis.speaking_rate must be in [0.5, 2.0]".into(),
            ));
        }
        if !(0.1..=1.0).contains(&self.decision_models.confidence_threshold) {
            return Err(PicoError::Config(
                "decision_models.confidence_threshold must be in [0.1, 1.0]".into(),
            ));
        }
        if self.speakers_bluetooth.output_volume_percent > 100 {
            return Err(PicoError::Config(
                "speakers_bluetooth.output_volume_percent must be <= 100".into(),
            ));
        }
        Ok(())
    }

    pub fn reset_section(&mut self, section: SettingsSection) -> Result<()> {
        if !section.is_resettable() {
            return Err(PicoError::Config(format!(
                "Section '{}' is informational and cannot be reset",
                section.title()
            )));
        }
        match section {
            SettingsSection::General => self.general = GeneralSettings::default(),
            SettingsSection::Appearance => self.appearance = AppearanceSettings::default(),
            SettingsSection::Halo => self.halo = HaloConfig::default(),
            SettingsSection::VoiceAndWakePhrase => self.voice_wake = VoiceWakeSettings::default(),
            SettingsSection::Microphones => self.microphones = MicrophoneSettings::default(),
            SettingsSection::SpeakersAndBluetooth => {
                self.speakers_bluetooth = SpeakerBluetoothSettings::default()
            }
            SettingsSection::SpeechRecognition => {
                self.speech_recognition = SpeechRecognitionSettings::default()
            }
            SettingsSection::SpeechSynthesis => {
                self.speech_synthesis = SpeechSynthesisSettings::default()
            }
            SettingsSection::DecisionModels => {
                self.decision_models = DecisionModelSettings::default()
            }
            SettingsSection::AdvancedModels => {
                self.advanced_models = AdvancedModelSettings::default()
            }
            SettingsSection::ToolPermissions => {
                self.tool_permissions = ToolPermissionSettings::default()
            }
            SettingsSection::ApplicationIntegrations => {
                self.application_integrations = AppIntegrationSettings::default()
            }
            SettingsSection::Privacy => self.privacy = PrivacySettings::default(),
            SettingsSection::Performance => self.performance = PerformanceSettings::default(),
            SettingsSection::Updates => self.updates = UpdateSettings::default(),
            SettingsSection::Diagnostics | SettingsSection::About => {
                unreachable!("non-resettable sections checked above")
            }
        }
        Ok(())
    }

    pub fn search_sections(query: &str) -> Vec<SettingsSection> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return SettingsSection::ALL.to_vec();
        }
        SettingsSection::ALL
            .iter()
            .copied()
            .filter(|s| {
                s.title().to_lowercase().contains(&q) || s.keywords().iter().any(|k| k.contains(&q))
            })
            .collect()
    }
}

/// Atomic TOML/JSON settings store with corruption recovery and import/export.
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
        }
    }

    /// Loads settings, backing up and recovering defaults if the file is corrupt.
    pub fn load_or_recover(&self) -> Result<(PicoSettings, bool)> {
        if !self.path.exists() {
            return Ok((PicoSettings::default(), false));
        }
        let raw_bytes = std::fs::read(&self.path)
            .map_err(|e| PicoError::Config(format!("Failed to read settings: {}", e)))?;
        match std::str::from_utf8(&raw_bytes)
            .ok()
            .and_then(|raw| toml::from_str::<PicoSettings>(raw).ok())
        {
            Some(parsed) if parsed.validate().is_ok() => Ok((parsed, false)),
            _ => {
                let backup = self.path.with_extension("toml.corrupt");
                let _ = std::fs::copy(&self.path, &backup);
                let defaults = PicoSettings::default();
                self.save_atomic(&defaults)?;
                Ok((defaults, true))
            }
        }
    }

    /// Atomically persists validated settings via temp file + rename.
    pub fn save_atomic(&self, settings: &PicoSettings) -> Result<()> {
        settings.validate()?;
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| PicoError::Config(format!("Create settings dir failed: {}", e)))?;
        }
        let serialized = toml::to_string_pretty(settings)
            .map_err(|e| PicoError::Serialization(format!("Serialize settings failed: {}", e)))?;
        let tmp = self.path.with_extension("toml.tmp");
        std::fs::write(&tmp, serialized)
            .map_err(|e| PicoError::Config(format!("Write temp settings failed: {}", e)))?;
        std::fs::rename(&tmp, &self.path)
            .map_err(|e| PicoError::Config(format!("Atomic rename settings failed: {}", e)))?;
        Ok(())
    }

    pub fn export_json(&self, settings: &PicoSettings) -> Result<String> {
        settings.validate()?;
        Ok(serde_json::to_string_pretty(settings)?)
    }

    pub fn import_json(&self, json_str: &str) -> Result<PicoSettings> {
        let parsed: PicoSettings = serde_json::from_str(json_str)?;
        parsed.validate()?;
        self.save_atomic(&parsed)?;
        Ok(parsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_resettable_sections_fail_explicitly_instead_of_noop() {
        let mut settings = PicoSettings::default();
        assert!(SettingsSection::General.is_resettable());
        assert!(!SettingsSection::Diagnostics.is_resettable());
        assert!(!SettingsSection::About.is_resettable());

        assert!(settings
            .reset_section(SettingsSection::Diagnostics)
            .is_err());
        assert!(settings.reset_section(SettingsSection::About).is_err());

        settings.general.locale = "fr-FR".to_string();
        settings.reset_section(SettingsSection::General).unwrap();
        assert_eq!(settings.general.locale, GeneralSettings::default().locale);
    }

    #[test]
    fn settings_cover_all_17_sections_and_search_works() {
        assert_eq!(SettingsSection::ALL.len(), 17);
        let hits = PicoSettings::search_sections("a2dp");
        assert_eq!(hits, vec![SettingsSection::SpeakersAndBluetooth]);
        let privacy_hits = PicoSettings::search_sections("redaction");
        assert_eq!(privacy_hits, vec![SettingsSection::Privacy]);
    }

    #[test]
    fn atomic_save_corruption_recovery_and_import_export() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let store = SettingsStore::new(&path);

        let mut cfg = PicoSettings::default();
        cfg.onboarding.completed = true;
        cfg.onboarding.current_step = OnboardingStep::Completed;
        cfg.speakers_bluetooth.output_volume_percent = 65;
        store.save_atomic(&cfg).unwrap();

        let (loaded, recovered) = store.load_or_recover().unwrap();
        assert!(!recovered);
        assert_eq!(loaded.speakers_bluetooth.output_volume_percent, 65);

        // Corrupt file triggers backup and clean recovery
        std::fs::write(&path, "not valid toml = [[[").unwrap();
        let (recovered_cfg, was_corrupt) = store.load_or_recover().unwrap();
        assert!(was_corrupt);
        assert_eq!(recovered_cfg, PicoSettings::default());
        assert!(path.with_extension("toml.corrupt").exists());

        // Export -> import roundtrip
        let json = store.export_json(&cfg).unwrap();
        let imported = store.import_json(&json).unwrap();
        assert_eq!(imported, cfg);
    }
}
