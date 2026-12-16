use crate::canvas::{Canvas, FontEngine, Rect};
use crate::palette::{contrast_ratio, Rgb};
use crate::settings_bridge::SettingsBridge;
use pico_settings::SettingsSection;
use pico_ui::HaloPalette;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Bool,
    Select(&'static [&'static str]),
    Text,
    NumberStep {
        min: i64,
        max: i64,
        step: i64,
        scale_div: i64,
    },
    MonitorSelect,
    Action(&'static str),
}

#[derive(Debug, Clone, Copy)]
pub struct SettingFieldDef {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: FieldKind,
}

#[derive(Debug, Clone)]
pub enum SettingsClickAction {
    FocusSearch,
    SelectSection(SettingsSection),
    PrevSection,
    NextSection,
    ScrollUp,
    ScrollDown,
    ResetCurrentSection,
    SelectRow(usize),
    ToggleOrCycle(usize),
    StepNumber(usize, i8),
    BeginTextEdit(usize),
    CommitTextEdit,
    CancelTextEdit,
    TriggerAction(&'static str),
}

pub struct SettingsUiHit {
    pub rect: Rect,
    pub action: SettingsClickAction,
}

pub struct SettingsViewState {
    pub active_section: SettingsSection,
    pub search_query: String,
    pub scroll_offset: usize,
    pub selected_row: usize,
    pub editing_key: Option<&'static str>,
    pub editing_buf: String,
    pub last_action_note: Option<String>,
}

impl Default for SettingsViewState {
    fn default() -> Self {
        Self {
            active_section: SettingsSection::General,
            search_query: String::new(),
            scroll_offset: 0,
            selected_row: 0,
            editing_key: None,
            editing_buf: String::new(),
            last_action_note: None,
        }
    }
}

impl SettingsViewState {
    pub fn filtered_sections(&self) -> Vec<SettingsSection> {
        let q = self.search_query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return SettingsSection::ALL.to_vec();
        }
        SettingsSection::ALL
            .iter()
            .copied()
            .filter(|sec| {
                sec.title().to_ascii_lowercase().contains(&q)
                    || sec
                        .keywords()
                        .iter()
                        .any(|kw| kw.to_ascii_lowercase().contains(&q))
                    || fields_for_section(*sec).iter().any(|f| {
                        f.label.to_ascii_lowercase().contains(&q)
                            || f.key.to_ascii_lowercase().contains(&q)
                    })
            })
            .collect()
    }

    pub fn ensure_valid_selection(&mut self) {
        let sections = self.filtered_sections();
        if !sections.is_empty() && !sections.contains(&self.active_section) {
            self.active_section = sections[0];
            self.scroll_offset = 0;
            self.selected_row = 0;
            self.cancel_edit();
        }
        let field_count = fields_for_section(self.active_section).len();
        if field_count == 0 {
            self.selected_row = 0;
            self.scroll_offset = 0;
        } else {
            if self.selected_row >= field_count {
                self.selected_row = field_count - 1;
            }
            if self.scroll_offset >= field_count {
                self.scroll_offset = 0;
            }
        }
    }

    pub fn cancel_edit(&mut self) {
        self.editing_key = None;
        self.editing_buf.clear();
    }

    pub fn select_section(&mut self, section: SettingsSection) {
        self.active_section = section;
        self.scroll_offset = 0;
        self.selected_row = 0;
        self.cancel_edit();
    }

    pub fn step_section(&mut self, delta: isize) {
        let list = self.filtered_sections();
        if list.is_empty() {
            return;
        }
        let pos = list
            .iter()
            .position(|s| *s == self.active_section)
            .unwrap_or(0) as isize;
        let next = (pos + delta).rem_euclid(list.len() as isize) as usize;
        self.select_section(list[next]);
    }

    pub fn move_row(&mut self, delta: isize) {
        let len = fields_for_section(self.active_section).len();
        if len == 0 {
            return;
        }
        let next = (self.selected_row as isize + delta).clamp(0, len as isize - 1) as usize;
        self.selected_row = next;
        const VISIBLE_ROWS: usize = 5;
        if self.selected_row < self.scroll_offset {
            self.scroll_offset = self.selected_row;
        } else if self.selected_row >= self.scroll_offset + VISIBLE_ROWS {
            self.scroll_offset = self.selected_row + 1 - VISIBLE_ROWS;
        }
    }
}

pub fn fields_for_section(section: SettingsSection) -> &'static [SettingFieldDef] {
    match section {
        SettingsSection::General => &[
            SettingFieldDef {
                key: "general.launch_at_login",
                label: "Launch Pico at login",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "general.global_shortcut",
                label: "Global shortcut",
                kind: FieldKind::Text,
            },
            SettingFieldDef {
                key: "general.locale",
                label: "Locale",
                kind: FieldKind::Text,
            },
            SettingFieldDef {
                key: "general.verbosity",
                label: "Verbosity",
                kind: FieldKind::Select(&["concise", "balanced", "detailed"]),
            },
        ],
        SettingsSection::Appearance => &[
            SettingFieldDef {
                key: "appearance.theme",
                label: "Theme",
                kind: FieldKind::Select(&["system", "dark", "light", "high_contrast"]),
            },
            SettingFieldDef {
                key: "appearance.reduced_motion",
                label: "Reduced motion",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "appearance.ui_scale",
                label: "UI scale",
                kind: FieldKind::NumberStep {
                    min: 75,
                    max: 200,
                    step: 5,
                    scale_div: 100,
                },
            },
        ],
        SettingsSection::Halo => &[
            SettingFieldDef {
                key: "halo.visibility_mode",
                label: "Visibility mode",
                kind: FieldKind::Select(&["auto_hide_idle", "always_minimal"]),
            },
            SettingFieldDef {
                key: "halo.target_monitor_index",
                label: "Monitor target",
                kind: FieldKind::MonitorSelect,
            },
            SettingFieldDef {
                key: "halo.anchor",
                label: "Anchor",
                kind: FieldKind::Select(&[
                    "top_center",
                    "bottom_center",
                    "top_right",
                    "bottom_right",
                    "top_left",
                    "bottom_left",
                ]),
            },
            SettingFieldDef {
                key: "halo.compact_scale",
                label: "Compact scale",
                kind: FieldKind::NumberStep {
                    min: 50,
                    max: 200,
                    step: 10,
                    scale_div: 100,
                },
            },
            SettingFieldDef {
                key: "halo.click_to_barge_in",
                label: "Click Halo to barge-in",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "halo.reduced_motion",
                label: "Halo reduced motion",
                kind: FieldKind::Bool,
            },
        ],
        SettingsSection::VoiceAndWakePhrase => &[
            SettingFieldDef {
                key: "voice_wake.activation_mode",
                label: "Wake mode",
                kind: FieldKind::Select(&[
                    "strict_mic_off",
                    "hardware_wake",
                    "software_wake_explicit",
                ]),
            },
            SettingFieldDef {
                key: "voice_wake.wake_phrase",
                label: "Wake phrase",
                kind: FieldKind::Text,
            },
            SettingFieldDef {
                key: "voice_wake.sensitivity_threshold",
                label: "Wake sensitivity",
                kind: FieldKind::NumberStep {
                    min: 0,
                    max: 100,
                    step: 5,
                    scale_div: 100,
                },
            },
            SettingFieldDef {
                key: "voice_wake.speaker_verification_enabled",
                label: "Speaker verification",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "voice_wake.speaker_verification_threshold",
                label: "Speaker threshold",
                kind: FieldKind::NumberStep {
                    min: 0,
                    max: 100,
                    step: 5,
                    scale_div: 100,
                },
            },
        ],
        SettingsSection::Microphones => &[
            SettingFieldDef {
                key: "microphones.selected_device",
                label: "Input device",
                kind: FieldKind::Text,
            },
            SettingFieldDef {
                key: "microphones.automatic_gain_control",
                label: "Auto gain control",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "microphones.noise_suppression",
                label: "Noise suppression",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "microphones.acoustic_echo_cancellation",
                label: "Echo cancellation",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "microphones.calibration_gain_db",
                label: "Calibration gain (dB)",
                kind: FieldKind::NumberStep {
                    min: -24,
                    max: 24,
                    step: 1,
                    scale_div: 1,
                },
            },
        ],
        SettingsSection::SpeakersAndBluetooth => &[
            SettingFieldDef {
                key: "speakers_bluetooth.selected_output_device",
                label: "Output device",
                kind: FieldKind::Text,
            },
            SettingFieldDef {
                key: "speakers_bluetooth.lock_bluetooth_a2dp_stereo",
                label: "Lock Bluetooth A2DP stereo",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "speakers_bluetooth.output_volume_percent",
                label: "Output volume (%)",
                kind: FieldKind::NumberStep {
                    min: 0,
                    max: 100,
                    step: 5,
                    scale_div: 1,
                },
            },
        ],
        SettingsSection::SpeechRecognition => &[
            SettingFieldDef {
                key: "speech_recognition.engine",
                label: "STT engine",
                kind: FieldKind::Select(&["auto", "parakeet", "moonshine", "whisper", "mock"]),
            },
            SettingFieldDef {
                key: "speech_recognition.endpoint_silence_ms",
                label: "Endpoint silence (ms)",
                kind: FieldKind::NumberStep {
                    min: 100,
                    max: 5000,
                    step: 100,
                    scale_div: 1,
                },
            },
            SettingFieldDef {
                key: "speech_recognition.punctuation_and_casing",
                label: "Punctuation & casing",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "speech_recognition.multilingual_enabled",
                label: "Multilingual ASR",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "speech_recognition.custom_vocabulary",
                label: "Custom vocabulary",
                kind: FieldKind::Text,
            },
        ],
        SettingsSection::SpeechSynthesis => &[
            SettingFieldDef {
                key: "speech_synthesis.engine",
                label: "TTS engine",
                kind: FieldKind::Select(&["auto", "piper", "winrt", "espeak", "mock"]),
            },
            SettingFieldDef {
                key: "speech_synthesis.voice_id",
                label: "Voice ID",
                kind: FieldKind::Text,
            },
            SettingFieldDef {
                key: "speech_synthesis.speaking_rate",
                label: "Speaking rate",
                kind: FieldKind::NumberStep {
                    min: 50,
                    max: 200,
                    step: 5,
                    scale_div: 100,
                },
            },
            SettingFieldDef {
                key: "speech_synthesis.pitch_scale",
                label: "Pitch scale",
                kind: FieldKind::NumberStep {
                    min: 50,
                    max: 200,
                    step: 5,
                    scale_div: 100,
                },
            },
            SettingFieldDef {
                key: "speech_synthesis.streaming_enabled",
                label: "Streaming synthesis",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "speech_synthesis.barge_in_enabled",
                label: "Barge-in interrupt",
                kind: FieldKind::Bool,
            },
        ],
        SettingsSection::DecisionModels => &[
            SettingFieldDef {
                key: "decision_models.provider_id",
                label: "Provider ID",
                kind: FieldKind::Text,
            },
            SettingFieldDef {
                key: "decision_models.model_id",
                label: "Model ID",
                kind: FieldKind::Text,
            },
            SettingFieldDef {
                key: "decision_models.endpoint_url",
                label: "Endpoint URL",
                kind: FieldKind::Text,
            },
            SettingFieldDef {
                key: "decision_models.confidence_threshold",
                label: "Confidence threshold",
                kind: FieldKind::NumberStep {
                    min: 10,
                    max: 100,
                    step: 5,
                    scale_div: 100,
                },
            },
            SettingFieldDef {
                key: "decision_models.timeout_ms",
                label: "Timeout (ms)",
                kind: FieldKind::NumberStep {
                    min: 500,
                    max: 30000,
                    step: 250,
                    scale_div: 1,
                },
            },
            SettingFieldDef {
                key: "decision_models.idle_unload_secs",
                label: "Idle unload (s)",
                kind: FieldKind::NumberStep {
                    min: 10,
                    max: 3600,
                    step: 30,
                    scale_div: 1,
                },
            },
        ],
        SettingsSection::AdvancedModels => &[
            SettingFieldDef {
                key: "advanced_models.enabled",
                label: "Advanced escalation",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "advanced_models.provider_id",
                label: "Provider ID",
                kind: FieldKind::Text,
            },
            SettingFieldDef {
                key: "advanced_models.model_id",
                label: "Model ID",
                kind: FieldKind::Text,
            },
            SettingFieldDef {
                key: "advanced_models.auto_escalate_multi_step",
                label: "Auto-escalate multi-step",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "advanced_models.max_context_tokens",
                label: "Context token budget",
                kind: FieldKind::NumberStep {
                    min: 1024,
                    max: 131072,
                    step: 1024,
                    scale_div: 1,
                },
            },
            SettingFieldDef {
                key: "advanced_models.max_output_tokens",
                label: "Output token limit",
                kind: FieldKind::NumberStep {
                    min: 256,
                    max: 16384,
                    step: 256,
                    scale_div: 1,
                },
            },
        ],
        SettingsSection::ToolPermissions => &[
            SettingFieldDef {
                key: "tool_permissions.default_policy",
                label: "Default tool policy",
                kind: FieldKind::Select(&["allow", "ask", "deny"]),
            },
            SettingFieldDef {
                key: "tool_permissions.confirm_destructive_actions",
                label: "Confirm destructive tools",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "tool_permissions.allowlisted_paths",
                label: "Allowlisted paths",
                kind: FieldKind::Text,
            },
        ],
        SettingsSection::ApplicationIntegrations => &[
            SettingFieldDef {
                key: "application_integrations.browser_integration_enabled",
                label: "Browser integration",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "application_integrations.accessibility_bridge_enabled",
                label: "Accessibility (UIA / AT-SPI)",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "application_integrations.app_adapters_enabled",
                label: "App command adapters",
                kind: FieldKind::Bool,
            },
        ],
        SettingsSection::Privacy => &[
            SettingFieldDef {
                key: "privacy.strict_mic_off_master",
                label: "Strict MicOff master",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "privacy.emergency_mute_shortcut",
                label: "Emergency mute key",
                kind: FieldKind::Text,
            },
            SettingFieldDef {
                key: "privacy.zero_audio_recording",
                label: "Zero audio recording",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "privacy.redact_decision_traces",
                label: "Redact trace payloads",
                kind: FieldKind::Bool,
            },
        ],
        SettingsSection::Performance => &[
            SettingFieldDef {
                key: "performance.lazy_model_loading",
                label: "Lazy model loading",
                kind: FieldKind::Bool,
            },
            SettingFieldDef {
                key: "performance.model_idle_unload_secs",
                label: "Model idle unload (s)",
                kind: FieldKind::NumberStep {
                    min: 10,
                    max: 3600,
                    step: 30,
                    scale_div: 1,
                },
            },
            SettingFieldDef {
                key: "performance.background_cpu_limit_percent",
                label: "Background CPU cap (%)",
                kind: FieldKind::NumberStep {
                    min: 10,
                    max: 100,
                    step: 5,
                    scale_div: 1,
                },
            },
            SettingFieldDef {
                key: "performance.decision_cache_max_entries",
                label: "Cache max entries",
                kind: FieldKind::NumberStep {
                    min: 32,
                    max: 2048,
                    step: 32,
                    scale_div: 1,
                },
            },
            SettingFieldDef {
                key: "performance.decision_cache_ttl_secs",
                label: "Decision cache TTL (s)",
                kind: FieldKind::NumberStep {
                    min: 5,
                    max: 600,
                    step: 5,
                    scale_div: 1,
                },
            },
        ],
        SettingsSection::Diagnostics => &[
            SettingFieldDef {
                key: "diagnostics.health_check",
                label: "Subsystem health check",
                kind: FieldKind::Action("Run check"),
            },
            SettingFieldDef {
                key: "diagnostics.export_bundle",
                label: "Redacted diagnostics bundle",
                kind: FieldKind::Action("Export JSON"),
            },
        ],
        SettingsSection::Updates => &[
            SettingFieldDef {
                key: "updates.channel",
                label: "Release channel",
                kind: FieldKind::Select(&["stable", "beta"]),
            },
            SettingFieldDef {
                key: "updates.auto_check",
                label: "Auto-check updates",
                kind: FieldKind::Bool,
            },
        ],
        SettingsSection::About => &[
            SettingFieldDef {
                key: "about.export_settings",
                label: "Configuration backup",
                kind: FieldKind::Action("Export JSON"),
            },
            SettingFieldDef {
                key: "about.complete_onboarding",
                label: "Onboarding status",
                kind: FieldKind::Action("Mark Complete"),
            },
            SettingFieldDef {
                key: "about.skip_onboarding",
                label: "Skip onboarding",
                kind: FieldKind::Action("Skip Setup"),
            },
            SettingFieldDef {
                key: "about.reset_all",
                label: "Restore all defaults",
                kind: FieldKind::Action("Reset All"),
            },
        ],
    }
}

pub fn format_field_value(bridge: &SettingsBridge, field: &SettingFieldDef) -> String {
    let val = bridge.get(field.key);
    match field.kind {
        FieldKind::Bool => match val.and_then(|v| v.as_bool()) {
            Some(true) => "ON".to_string(),
            _ => "OFF".to_string(),
        },
        FieldKind::MonitorSelect => match val.and_then(|v| v.as_u64()) {
            Some(idx) => format!("Display {}", idx),
            None => "All displays".to_string(),
        },
        FieldKind::NumberStep { scale_div, .. } => match val {
            Some(Value::Number(n)) => {
                if scale_div > 1 {
                    format!("{:.2}", n.as_f64().unwrap_or(1.0))
                } else {
                    format!("{}", n)
                }
            }
            _ => "-".to_string(),
        },
        FieldKind::Select(_) => val
            .and_then(|v| v.as_str().map(ToString::to_string))
            .unwrap_or_else(|| "-".to_string()),
        FieldKind::Text => match val {
            Some(Value::String(s)) if !s.is_empty() => s,
            Some(Value::Array(arr)) => arr
                .iter()
                .filter_map(|v| v.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            _ => "(default)".to_string(),
        },
        FieldKind::Action(lbl) => lbl.to_string(),
    }
}

/// Applies one discrete activation (toggle/cycle/monitor cycle) to a field index.
pub fn activate_field(
    bridge: &mut SettingsBridge,
    section: SettingsSection,
    row_idx: usize,
    monitor_count: usize,
) -> Result<(), String> {
    let fields = fields_for_section(section);
    let Some(field) = fields.get(row_idx) else {
        return Ok(());
    };
    match field.kind {
        FieldKind::Bool => {
            let cur = bridge
                .get(field.key)
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            bridge
                .update(field.key, Value::Bool(!cur))
                .map_err(|e| e.to_string())
        }
        FieldKind::Select(options) => {
            let cur = bridge
                .get(field.key)
                .and_then(|v| v.as_str().map(ToString::to_string))
                .unwrap_or_default();
            let pos = options.iter().position(|o| *o == cur).unwrap_or(0);
            let next = options[(pos + 1) % options.len()];
            bridge
                .update(field.key, Value::String(next.to_string()))
                .map_err(|e| e.to_string())
        }
        FieldKind::MonitorSelect => {
            let max_displays = monitor_count.max(1);
            let next = match bridge.get(field.key).and_then(|v| v.as_u64()) {
                None => json!(0),
                Some(idx) if (idx as usize) + 1 < max_displays => json!(idx + 1),
                Some(_) => Value::Null,
            };
            bridge.update(field.key, next).map_err(|e| e.to_string())
        }
        FieldKind::NumberStep { .. } | FieldKind::Text | FieldKind::Action(_) => Ok(()),
    }
}

pub fn step_numeric_field(
    bridge: &mut SettingsBridge,
    section: SettingsSection,
    row_idx: usize,
    direction: i8,
) -> Result<(), String> {
    let fields = fields_for_section(section);
    let Some(field) = fields.get(row_idx) else {
        return Ok(());
    };
    let FieldKind::NumberStep {
        min,
        max,
        step,
        scale_div,
    } = field.kind
    else {
        return Ok(());
    };
    let current_scaled = bridge
        .get(field.key)
        .and_then(|v| v.as_f64())
        .map(|f| (f * scale_div as f64).round() as i64)
        .unwrap_or(min);
    let delta = if direction >= 0 { step } else { -step };
    let next_scaled = (current_scaled + delta).clamp(min, max);
    let val = if scale_div > 1 {
        let rounded = (next_scaled as f64 / scale_div as f64 * 100.0).round() / 100.0;
        json!(rounded)
    } else if min < 0 {
        json!(next_scaled as f64)
    } else {
        json!(next_scaled as u64)
    };
    bridge.update(field.key, val).map_err(|e| e.to_string())
}

pub fn commit_text_field(bridge: &mut SettingsBridge, key: &str, raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    let val = match key {
        "speech_recognition.custom_vocabulary" | "tool_permissions.allowlisted_paths" => {
            let items: Vec<String> = trimmed
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect();
            json!(items)
        }
        "microphones.selected_device"
        | "speakers_bluetooth.selected_output_device"
        | "speech_synthesis.voice_id" => {
            if trimmed.is_empty() {
                Value::Null
            } else {
                Value::String(trimmed.to_string())
            }
        }
        _ => Value::String(trimmed.to_string()),
    };
    bridge.update(key, val).map_err(|e| e.to_string())
}

pub fn seed_edit_buffer(bridge: &SettingsBridge, key: &str) -> String {
    match bridge.get(key) {
        Some(Value::String(s)) => s,
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}

struct ThemeColors {
    card: Rgb,
    card_alt: Rgb,
    border: Rgb,
    fg: Rgb,
    muted: Rgb,
    accent: Rgb,
    accent_fg: Rgb,
    warn: Rgb,
}

fn rgba_to_rgb(c: [u8; 4]) -> Rgb {
    Rgb::new(c[0], c[1], c[2])
}

fn theme_colors(palette: &HaloPalette) -> ThemeColors {
    let card = rgba_to_rgb(palette.surface);
    let fg = rgba_to_rgb(palette.foreground);
    let muted = rgba_to_rgb(palette.muted_text);
    let border = rgba_to_rgb(palette.border);
    let accent = rgba_to_rgb(palette.accent_listen);
    let dark_surface = contrast_ratio(card, Rgb::new(11, 13, 18)) < 2.0;
    let card_alt = if dark_surface {
        Rgb::new(
            card.r.saturating_add(12),
            card.g.saturating_add(14),
            card.b.saturating_add(18),
        )
    } else {
        Rgb::new(
            card.r.saturating_sub(14),
            card.g.saturating_sub(14),
            card.b.saturating_sub(12),
        )
    };
    let dark_txt = Rgb::new(14, 18, 22);
    let light_txt = Rgb::new(248, 250, 252);
    let accent_fg = if contrast_ratio(accent, dark_txt) >= contrast_ratio(accent, light_txt) {
        dark_txt
    } else {
        light_txt
    };
    ThemeColors {
        card,
        card_alt,
        border,
        fg,
        muted,
        accent,
        accent_fg,
        warn: rgba_to_rgb(palette.accent_muted),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_settings_tab(
    cv: &mut Canvas<'_>,
    fonts: &FontEngine,
    log_w: i32,
    bridge: &SettingsBridge,
    view: &mut SettingsViewState,
    search_focused: bool,
    daemon_online: bool,
    hits: &mut Vec<SettingsUiHit>,
) {
    view.ensure_valid_selection();
    let palette = HaloPalette::for_theme(bridge.settings.appearance.theme);
    let colors = theme_colors(&palette);

    // 1. Search bar (y: 78..104)
    let search_rect = Rect::new(10, 78, log_w - 86, 26);
    cv.fill_rounded_rect(search_rect, 7.0, colors.card, 1.0);
    cv.stroke_rounded_rect(
        search_rect,
        7.0,
        if search_focused {
            colors.accent
        } else {
            colors.border
        },
        if search_focused { 1.4 } else { 1.0 },
    );
    let search_label = if view.search_query.is_empty() {
        "Search 17 settings sections..."
    } else {
        view.search_query.as_str()
    };
    cv.draw_text_clipped(
        fonts,
        search_label,
        search_rect.x + 8,
        search_rect.y + 6,
        search_rect.w - 16,
        11.5,
        false,
        if view.search_query.is_empty() {
            colors.muted
        } else {
            colors.fg
        },
    );
    hits.push(SettingsUiHit {
        rect: search_rect,
        action: SettingsClickAction::FocusSearch,
    });

    // Reset current section button (or Read-only indicator for Diagnostics/About)
    let reset_rect = Rect::new(log_w - 72, 78, 62, 26);
    if view.active_section.is_resettable() {
        cv.fill_rounded_rect(reset_rect, 7.0, colors.card_alt, 1.0);
        cv.stroke_rounded_rect(reset_rect, 7.0, colors.border, 1.0);
        cv.draw_text_clipped(
            fonts,
            "Reset",
            reset_rect.x + 14,
            reset_rect.y + 6,
            40,
            11.0,
            true,
            colors.fg,
        );
        hits.push(SettingsUiHit {
            rect: reset_rect,
            action: SettingsClickAction::ResetCurrentSection,
        });
    } else {
        cv.fill_rounded_rect(reset_rect, 7.0, colors.card, 1.0);
        cv.draw_text_clipped(
            fonts,
            "ReadOnly",
            reset_rect.x + 7,
            reset_rect.y + 7,
            50,
            10.0,
            false,
            colors.muted,
        );
    }

    // 2. Section switcher bar (y: 110..138) + compact clickable 17-section strip (y: 142..166)
    let filtered = view.filtered_sections();
    let prev_btn = Rect::new(10, 110, 26, 26);
    let next_btn = Rect::new(log_w - 36, 110, 26, 26);
    cv.fill_rounded_rect(prev_btn, 6.0, colors.card_alt, 1.0);
    cv.draw_text_clipped(
        fonts,
        "<",
        prev_btn.x + 9,
        prev_btn.y + 6,
        12,
        12.0,
        true,
        colors.fg,
    );
    hits.push(SettingsUiHit {
        rect: prev_btn,
        action: SettingsClickAction::PrevSection,
    });

    cv.fill_rounded_rect(next_btn, 6.0, colors.card_alt, 1.0);
    cv.draw_text_clipped(
        fonts,
        ">",
        next_btn.x + 9,
        next_btn.y + 6,
        12,
        12.0,
        true,
        colors.fg,
    );
    hits.push(SettingsUiHit {
        rect: next_btn,
        action: SettingsClickAction::NextSection,
    });

    let header_rect = Rect::new(40, 110, log_w - 80, 26);
    cv.fill_rounded_rect(header_rect, 6.0, colors.card, 1.0);
    let sec_pos = SettingsSection::ALL
        .iter()
        .position(|s| *s == view.active_section)
        .map(|i| i + 1)
        .unwrap_or(1);
    let sec_title = format!("{}/17 {}", sec_pos, view.active_section.title());
    cv.draw_text_clipped(
        fonts,
        &sec_title,
        header_rect.x + 10,
        header_rect.y + 6,
        header_rect.w - 20,
        11.5,
        true,
        colors.fg,
    );

    // Quick numbered jump pills (1..17 across filtered sections, wrapping cleanly up to 9 visible pills)
    let pill_w = 18;
    let gap = 2;
    let start_idx = filtered
        .iter()
        .position(|s| *s == view.active_section)
        .unwrap_or(0)
        .saturating_sub(8)
        .min(filtered.len().saturating_sub(17));
    for (slot, sec) in filtered.iter().skip(start_idx).take(17).enumerate() {
        let px = 10 + (slot as i32) * (pill_w + gap);
        let pr = Rect::new(px, 142, pill_w, 20);
        let is_act = *sec == view.active_section;
        cv.fill_rounded_rect(
            pr,
            5.0,
            if is_act {
                colors.accent
            } else {
                colors.card_alt
            },
            1.0,
        );
        let num = SettingsSection::ALL
            .iter()
            .position(|all_s| *all_s == *sec)
            .map(|i| i + 1)
            .unwrap_or(slot + 1);
        cv.draw_text_clipped(
            fonts,
            &num.to_string(),
            pr.x + if num >= 10 { 3 } else { 6 },
            pr.y + 4,
            14,
            9.5,
            is_act,
            if is_act { colors.accent_fg } else { colors.fg },
        );
        hits.push(SettingsUiHit {
            rect: pr,
            action: SettingsClickAction::SelectSection(*sec),
        });
    }

    // 3. Scrollable field list (y: 168..470)
    let fields = fields_for_section(view.active_section);
    if filtered.is_empty() {
        let empty_r = Rect::new(10, 174, log_w - 20, 44);
        cv.fill_rounded_rect(empty_r, 8.0, colors.card, 1.0);
        cv.draw_text_clipped(
            fonts,
            "No matching settings sections found",
            empty_r.x + 12,
            empty_r.y + 15,
            empty_r.w - 24,
            11.5,
            false,
            colors.muted,
        );
        return;
    }

    const VISIBLE_ROWS: usize = 5;
    let row_h = 54;
    for slot in 0..VISIBLE_ROWS {
        let idx = view.scroll_offset + slot;
        if idx >= fields.len() {
            break;
        }
        let field = &fields[idx];
        let ry = 170 + (slot as i32) * (row_h + 6);
        let row_rect = Rect::new(10, ry, log_w - 20, row_h);
        let is_selected = idx == view.selected_row;
        let is_editing = view.editing_key == Some(field.key);
        cv.fill_rounded_rect(row_rect, 8.0, colors.card, 1.0);
        cv.stroke_rounded_rect(
            row_rect,
            8.0,
            if is_selected || is_editing {
                colors.accent
            } else {
                colors.border
            },
            if is_selected || is_editing { 1.4 } else { 1.0 },
        );

        cv.draw_text_clipped(
            fonts,
            field.label,
            row_rect.x + 10,
            row_rect.y + 8,
            195,
            11.5,
            true,
            colors.fg,
        );
        cv.draw_text_clipped(
            fonts,
            field.key,
            row_rect.x + 10,
            row_rect.y + 28,
            195,
            9.5,
            false,
            colors.muted,
        );
        hits.push(SettingsUiHit {
            rect: Rect::new(row_rect.x, row_rect.y, 198, row_rect.h),
            action: SettingsClickAction::SelectRow(idx),
        });

        let ctrl_x = row_rect.x + row_rect.w - 134;
        let ctrl_y = row_rect.y + 12;
        match field.kind {
            FieldKind::Bool => {
                let on = bridge
                    .get(field.key)
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let btn = Rect::new(ctrl_x + 48, ctrl_y, 76, 28);
                cv.fill_rounded_rect(
                    btn,
                    7.0,
                    if on { colors.accent } else { colors.card_alt },
                    1.0,
                );
                cv.draw_text_clipped(
                    fonts,
                    if on { "ON" } else { "OFF" },
                    btn.x + 26,
                    btn.y + 7,
                    30,
                    11.0,
                    true,
                    if on { colors.accent_fg } else { colors.fg },
                );
                hits.push(SettingsUiHit {
                    rect: btn,
                    action: SettingsClickAction::ToggleOrCycle(idx),
                });
            }
            FieldKind::Select(_) | FieldKind::MonitorSelect => {
                let btn = Rect::new(ctrl_x, ctrl_y, 124, 28);
                let txt = format_field_value(bridge, field);
                cv.fill_rounded_rect(btn, 7.0, colors.card_alt, 1.0);
                cv.stroke_rounded_rect(btn, 7.0, colors.border, 1.0);
                cv.draw_text_clipped(
                    fonts,
                    &txt,
                    btn.x + 8,
                    btn.y + 7,
                    btn.w - 16,
                    10.5,
                    false,
                    colors.fg,
                );
                hits.push(SettingsUiHit {
                    rect: btn,
                    action: SettingsClickAction::ToggleOrCycle(idx),
                });
            }
            FieldKind::NumberStep { .. } => {
                let minus = Rect::new(ctrl_x, ctrl_y, 26, 28);
                let val_r = Rect::new(ctrl_x + 29, ctrl_y, 66, 28);
                let plus = Rect::new(ctrl_x + 98, ctrl_y, 26, 28);
                cv.fill_rounded_rect(minus, 6.0, colors.card_alt, 1.0);
                cv.draw_text_clipped(
                    fonts,
                    "-",
                    minus.x + 10,
                    minus.y + 6,
                    10,
                    12.0,
                    true,
                    colors.fg,
                );
                cv.fill_rounded_rect(val_r, 6.0, colors.card_alt, 1.0);
                let txt = format_field_value(bridge, field);
                cv.draw_text_clipped(
                    fonts,
                    &txt,
                    val_r.x + 6,
                    val_r.y + 7,
                    val_r.w - 12,
                    10.5,
                    true,
                    colors.fg,
                );
                cv.fill_rounded_rect(plus, 6.0, colors.card_alt, 1.0);
                cv.draw_text_clipped(
                    fonts,
                    "+",
                    plus.x + 8,
                    plus.y + 6,
                    10,
                    12.0,
                    true,
                    colors.fg,
                );
                hits.push(SettingsUiHit {
                    rect: minus,
                    action: SettingsClickAction::StepNumber(idx, -1),
                });
                hits.push(SettingsUiHit {
                    rect: plus,
                    action: SettingsClickAction::StepNumber(idx, 1),
                });
            }
            FieldKind::Text => {
                if is_editing {
                    let input_r = Rect::new(ctrl_x - 16, ctrl_y, 96, 28);
                    let save_r = Rect::new(ctrl_x + 83, ctrl_y, 42, 28);
                    cv.fill_rounded_rect(input_r, 6.0, colors.card_alt, 1.0);
                    cv.stroke_rounded_rect(input_r, 6.0, colors.accent, 1.2);
                    cv.draw_text_clipped(
                        fonts,
                        if view.editing_buf.is_empty() {
                            "(empty)"
                        } else {
                            view.editing_buf.as_str()
                        },
                        input_r.x + 6,
                        input_r.y + 7,
                        input_r.w - 12,
                        10.5,
                        false,
                        colors.fg,
                    );
                    cv.fill_rounded_rect(save_r, 6.0, colors.accent, 1.0);
                    cv.draw_text_clipped(
                        fonts,
                        "Save",
                        save_r.x + 8,
                        save_r.y + 7,
                        30,
                        10.5,
                        true,
                        colors.accent_fg,
                    );
                    hits.push(SettingsUiHit {
                        rect: save_r,
                        action: SettingsClickAction::CommitTextEdit,
                    });
                } else {
                    let btn = Rect::new(ctrl_x, ctrl_y, 124, 28);
                    let txt = format_field_value(bridge, field);
                    cv.fill_rounded_rect(btn, 7.0, colors.card_alt, 1.0);
                    cv.stroke_rounded_rect(btn, 7.0, colors.border, 1.0);
                    cv.draw_text_clipped(
                        fonts,
                        &txt,
                        btn.x + 8,
                        btn.y + 7,
                        btn.w - 16,
                        10.5,
                        false,
                        colors.fg,
                    );
                    hits.push(SettingsUiHit {
                        rect: btn,
                        action: SettingsClickAction::BeginTextEdit(idx),
                    });
                }
            }
            FieldKind::Action(lbl) => {
                let btn = Rect::new(ctrl_x + 14, ctrl_y, 110, 28);
                let is_danger = field.key == "about.reset_all";
                cv.fill_rounded_rect(
                    btn,
                    7.0,
                    if is_danger {
                        colors.warn
                    } else {
                        colors.accent
                    },
                    1.0,
                );
                cv.draw_text_clipped(
                    fonts,
                    lbl,
                    btn.x + 12,
                    btn.y + 7,
                    btn.w - 20,
                    10.5,
                    true,
                    colors.accent_fg,
                );
                hits.push(SettingsUiHit {
                    rect: btn,
                    action: SettingsClickAction::TriggerAction(field.key),
                });
            }
        }
    }

    // 4. Footer status / pagination (y: 472..498)
    let footer = Rect::new(10, 472, log_w - 20, 24);
    cv.fill_rounded_rect(footer, 6.0, colors.card, 1.0);
    let info_txt = if let Some(ref note) = view.last_action_note {
        note.clone()
    } else if view.active_section == SettingsSection::Diagnostics {
        let diag = bridge.diagnostics(daemon_online);
        format!(
            "{}/{} {} | {} | Daemon: {}",
            diag.os,
            diag.arch,
            diag.display_server,
            diag.audio_backend,
            if diag.daemon_online { "ON" } else { "OFF" }
        )
    } else if view.active_section == SettingsSection::About {
        format!(
            "Pico v{} | Schema v{} | Arrows/Tab/Enter edit",
            env!("CARGO_PKG_VERSION"),
            bridge.settings.schema_version
        )
    } else if fields.len() > VISIBLE_ROWS {
        format!(
            "Rows {}-{} of {} | Up/Down/Enter/Left-Right",
            view.scroll_offset + 1,
            (view.scroll_offset + VISIBLE_ROWS).min(fields.len()),
            fields.len()
        )
    } else {
        "Keyboard: Arrows navigate, Enter/Space edit, Esc cancel".to_string()
    };
    cv.draw_text_clipped(
        fonts,
        &info_txt,
        footer.x + 8,
        footer.y + 6,
        footer.w - 64,
        10.0,
        false,
        colors.muted,
    );

    if fields.len() > VISIBLE_ROWS {
        let up_r = Rect::new(footer.x + footer.w - 52, footer.y + 2, 22, 20);
        let dn_r = Rect::new(footer.x + footer.w - 26, footer.y + 2, 22, 20);
        cv.fill_rounded_rect(up_r, 4.0, colors.card_alt, 1.0);
        cv.draw_text_clipped(
            fonts,
            "^",
            up_r.x + 7,
            up_r.y + 4,
            10,
            10.0,
            true,
            colors.fg,
        );
        cv.fill_rounded_rect(dn_r, 4.0, colors.card_alt, 1.0);
        cv.draw_text_clipped(
            fonts,
            "v",
            dn_r.x + 7,
            dn_r.y + 4,
            10,
            10.0,
            true,
            colors.fg,
        );
        hits.push(SettingsUiHit {
            rect: up_r,
            action: SettingsClickAction::ScrollUp,
        });
        hits.push(SettingsUiHit {
            rect: dn_r,
            action: SettingsClickAction::ScrollDown,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pico_ui::ThemeMode;

    #[test]
    fn every_settings_section_has_real_controls_and_persists_live_updates() {
        let dir = std::env::temp_dir().join(format!(
            "pico_settings_view_test_{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let path = dir.join("settings.toml");
        let mut bridge = SettingsBridge::load_from_path(&path).unwrap();

        for sec in SettingsSection::ALL {
            let fields = fields_for_section(sec);
            assert!(!fields.is_empty(), "section {:?} must expose controls", sec);
            for (idx, field) in fields.iter().enumerate() {
                match field.kind {
                    FieldKind::Bool | FieldKind::Select(_) | FieldKind::MonitorSelect => {
                        let before = bridge.get(field.key);
                        activate_field(&mut bridge, sec, idx, 2).unwrap();
                        let after = bridge.get(field.key);
                        assert_ne!(before, after, "control {} did not mutate", field.key);
                    }
                    FieldKind::NumberStep { .. } => {
                        step_numeric_field(&mut bridge, sec, idx, 1).unwrap();
                    }
                    FieldKind::Text => {
                        let sample = match field.key {
                            "voice_wake.wake_phrase" => "Pico",
                            _ => "test-value",
                        };
                        commit_text_field(&mut bridge, field.key, sample).unwrap();
                    }
                    FieldKind::Action(_) => {}
                }
            }
        }

        let reloaded = SettingsBridge::load_from_path(&path).unwrap();
        assert_eq!(reloaded.settings.general.locale, "test-value");
        assert_eq!(
            reloaded.settings.updates.channel,
            bridge.settings.updates.channel
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn theme_colors_preserve_wcag_aa_contrast_across_all_themes() {
        for theme in [
            ThemeMode::Dark,
            ThemeMode::Light,
            ThemeMode::HighContrast,
            ThemeMode::System,
        ] {
            let palette = HaloPalette::for_theme(theme);
            let c = theme_colors(&palette);
            assert!(
                contrast_ratio(c.fg, c.card) >= 4.5,
                "theme {:?} primary text contrast too low",
                theme
            );
            assert!(
                contrast_ratio(c.muted, c.card) >= 4.5,
                "theme {:?} muted text contrast too low",
                theme
            );
            assert!(
                contrast_ratio(c.accent_fg, c.accent) >= 4.5,
                "theme {:?} accent button text contrast too low",
                theme
            );
        }
    }
}
