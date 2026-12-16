use pico_core::error::Result;
use pico_settings::{
    OnboardingStep, PicoSettings, SettingsSection, SettingsStore, WakeActivationMode,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Live subsystem diagnostic report rendered in Settings §15 (Diagnostics).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticsSnapshot {
    pub os: String,
    pub arch: String,
    pub display_server: String,
    pub audio_backend: String,
    pub daemon_online: bool,
    pub schema_version: u32,
}

/// Bridges `pico-desktop` native UI & `ui/app.js` actions to `SettingsStore` and IPC.
pub struct SettingsBridge {
    store: SettingsStore,
    pub settings: PicoSettings,
}

#[allow(dead_code)]
impl SettingsBridge {
    pub fn load_default() -> Result<Self> {
        let path = default_settings_path();
        let store = SettingsStore::new(path);
        let (settings, _) = store.load_or_recover()?;
        Ok(Self { store, settings })
    }

    pub fn in_memory_default() -> Self {
        Self {
            store: SettingsStore::new(default_settings_path()),
            settings: PicoSettings::default(),
        }
    }

    pub fn save(&self) -> Result<()> {
        self.store.save_atomic(&self.settings)
    }

    pub fn set_privacy_mode(&mut self, strict_mic_off: bool) -> Result<()> {
        self.settings.privacy.strict_mic_off_master = strict_mic_off;
        if strict_mic_off {
            self.settings.voice_wake.activation_mode = WakeActivationMode::StrictMicOff;
        } else {
            self.settings.voice_wake.activation_mode = WakeActivationMode::SoftwareWakeExplicit;
        }
        self.save()
    }

    pub fn advance_onboarding(&mut self, next: OnboardingStep) -> Result<()> {
        self.settings.onboarding.current_step = next;
        if next == OnboardingStep::Completed {
            self.settings.onboarding.completed = true;
        }
        self.save()
    }

    pub fn skip_onboarding(&mut self) -> Result<()> {
        self.settings.onboarding.skipped = true;
        self.settings.onboarding.completed = true;
        self.settings.onboarding.current_step = OnboardingStep::Completed;
        self.save()
    }

    pub fn reset_section(&mut self, section: SettingsSection) -> Result<()> {
        self.settings.reset_section(section);
        self.save()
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

    #[test]
    fn settings_bridge_handles_onboarding_privacy_and_diagnostics() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let store = SettingsStore::new(&path);
        let (settings, _) = store.load_or_recover().unwrap();
        let mut bridge = SettingsBridge { store, settings };

        assert!(!bridge.settings.onboarding.completed);
        bridge
            .advance_onboarding(OnboardingStep::Completed)
            .unwrap();
        assert!(bridge.settings.onboarding.completed);

        bridge.set_privacy_mode(false).unwrap();
        assert_eq!(
            bridge.settings.voice_wake.activation_mode,
            WakeActivationMode::SoftwareWakeExplicit
        );
        bridge.set_privacy_mode(true).unwrap();
        assert_eq!(
            bridge.settings.voice_wake.activation_mode,
            WakeActivationMode::StrictMicOff
        );

        let diag = bridge.diagnostics(false);
        assert_eq!(diag.schema_version, pico_settings::SETTINGS_SCHEMA_VERSION);
    }
}
