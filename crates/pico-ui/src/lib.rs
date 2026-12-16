use pico_core::privacy::PrivacyState;
use serde::{Deserialize, Serialize};

/// Visual theme mode for Halo and native Pico desktop surfaces.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    System,
    #[default]
    Dark,
    Light,
    HighContrast,
}

/// Screen-edge or corner anchor for the unobtrusive Halo overlay.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HaloAnchor {
    #[default]
    TopCenter,
    BottomCenter,
    TopRight,
    BottomRight,
    TopLeft,
    BottomLeft,
}

/// Visibility behavior when Pico is idle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HaloVisibilityMode {
    #[default]
    AutoHideIdle,
    AlwaysMinimal,
}

/// Distinct visual states of the redesigned Halo overlay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HaloState {
    Idle,
    Listening { audio_level: f32 },
    Thinking,
    Speaking { barge_in_enabled: bool },
    Muted { reason: String },
    Error { message: String },
}

impl HaloState {
    pub fn from_privacy(
        state: PrivacyState,
        audio_level: f32,
        barge_in_enabled: bool,
        reason_or_error: Option<&str>,
    ) -> Self {
        match state {
            PrivacyState::MicOff
            | PrivacyState::HardwareWakeArmed
            | PrivacyState::SoftwareWakeArmed => Self::Idle,
            PrivacyState::Listening => Self::Listening {
                audio_level: audio_level.clamp(0.0, 1.0),
            },
            PrivacyState::Processing => Self::Thinking,
            PrivacyState::Speaking => Self::Speaking { barge_in_enabled },
            PrivacyState::EmergencyMuted => Self::Muted {
                reason: reason_or_error.unwrap_or("Microphone muted").to_string(),
            },
            PrivacyState::Error => Self::Error {
                message: reason_or_error
                    .unwrap_or("Audio or runtime error")
                    .to_string(),
            },
        }
    }

    pub fn accessible_label(&self) -> String {
        match self {
            Self::Idle => "Pico is idle".into(),
            Self::Listening { .. } => "Pico is listening".into(),
            Self::Thinking => "Pico is processing your request".into(),
            Self::Speaking { barge_in_enabled } => {
                if *barge_in_enabled {
                    "Pico is speaking. Press Space or click to interrupt.".into()
                } else {
                    "Pico is speaking.".into()
                }
            }
            Self::Muted { reason } => format!("Pico microphone muted: {}", reason),
            Self::Error { message } => format!("Pico error: {}", message),
        }
    }

    pub fn status_badge(&self) -> &'static str {
        match self {
            Self::Idle => "IDLE",
            Self::Listening { .. } => "LISTENING",
            Self::Thinking => "THINKING",
            Self::Speaking { .. } => "SPEAKING",
            Self::Muted { .. } => "MUTED",
            Self::Error { .. } => "ERROR",
        }
    }
}

/// Halo configuration persisted via `pico-settings`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HaloConfig {
    pub visibility_mode: HaloVisibilityMode,
    pub target_monitor_index: Option<usize>,
    pub anchor: HaloAnchor,
    pub compact_scale: f32,
    pub click_to_barge_in: bool,
    pub reduced_motion: bool,
}

impl Default for HaloConfig {
    fn default() -> Self {
        Self {
            visibility_mode: HaloVisibilityMode::AutoHideIdle,
            target_monitor_index: None,
            anchor: HaloAnchor::TopCenter,
            compact_scale: 1.0,
            click_to_barge_in: true,
            reduced_motion: false,
        }
    }
}

/// Restrained RGBA palette tokens verified for readable contrast in Dark, Light, and HighContrast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HaloPalette {
    pub surface: [u8; 4],
    pub border: [u8; 4],
    pub foreground: [u8; 4],
    pub muted_text: [u8; 4],
    pub accent_listen: [u8; 4],
    pub accent_speak: [u8; 4],
    pub accent_muted: [u8; 4],
    pub accent_error: [u8; 4],
}

impl HaloPalette {
    pub const fn for_theme(theme: ThemeMode) -> Self {
        match theme {
            ThemeMode::Dark | ThemeMode::System => Self {
                surface: [18, 22, 20, 242],
                border: [54, 66, 59, 255],
                foreground: [242, 245, 243, 255],
                muted_text: [168, 178, 172, 255],
                accent_listen: [152, 219, 108, 255],
                accent_speak: [110, 198, 186, 255],
                accent_muted: [224, 158, 72, 255],
                accent_error: [232, 96, 96, 255],
            },
            ThemeMode::Light => Self {
                surface: [248, 250, 249, 245],
                border: [186, 196, 190, 255],
                foreground: [20, 25, 22, 255],
                muted_text: [76, 86, 80, 255],
                accent_listen: [34, 128, 62, 255],
                accent_speak: [22, 114, 128, 255],
                accent_muted: [168, 92, 10, 255],
                accent_error: [186, 36, 36, 255],
            },
            ThemeMode::HighContrast => Self {
                surface: [0, 0, 0, 255],
                border: [255, 255, 255, 255],
                foreground: [255, 255, 255, 255],
                muted_text: [230, 230, 230, 255],
                accent_listen: [102, 255, 102, 255],
                accent_speak: [102, 224, 255, 255],
                accent_muted: [255, 204, 0, 255],
                accent_error: [255, 92, 92, 255],
            },
        }
    }
}

/// Focus-safe Halo overlay controller.
///
/// Guarantees `steal_keyboard_focus() == false` across every state transition.
#[derive(Debug, Clone)]
pub struct HaloController {
    pub config: HaloConfig,
    pub theme: ThemeMode,
    pub state: HaloState,
    pub dismissed: bool,
}

impl Default for HaloController {
    fn default() -> Self {
        Self {
            config: HaloConfig::default(),
            theme: ThemeMode::Dark,
            state: HaloState::Idle,
            dismissed: false,
        }
    }
}

impl HaloController {
    pub fn new(config: HaloConfig, theme: ThemeMode) -> Self {
        Self {
            config,
            theme,
            state: HaloState::Idle,
            dismissed: false,
        }
    }

    /// Halo overlays must never steal keyboard focus when appearing or transitioning.
    pub const fn steal_keyboard_focus(&self) -> bool {
        false
    }

    pub fn update_from_privacy(
        &mut self,
        privacy: PrivacyState,
        audio_level: f32,
        reason_or_error: Option<&str>,
    ) {
        let next = HaloState::from_privacy(
            privacy,
            audio_level,
            self.config.click_to_barge_in,
            reason_or_error,
        );
        if !matches!(next, HaloState::Idle) {
            self.dismissed = false;
        }
        self.state = next;
    }

    pub fn should_show_overlay(&self) -> bool {
        if self.dismissed {
            return false;
        }
        !matches!(
            (&self.state, self.config.visibility_mode),
            (HaloState::Idle, HaloVisibilityMode::AutoHideIdle)
        )
    }

    pub fn dismiss(&mut self) {
        self.dismissed = true;
    }

    /// Returns true if clicking/tapping Halo should trigger TTS barge-in.
    pub fn on_primary_click(&self) -> bool {
        matches!(
            self.state,
            HaloState::Speaking {
                barge_in_enabled: true
            }
        )
    }

    /// Computes restrained logical `(width, height)` for the Halo pill/ring surface.
    pub fn overlay_logical_size(&self) -> (f32, f32) {
        let scale = self.config.compact_scale.clamp(0.75, 1.5);
        (320.0 * scale, 140.0 * scale)
    }

    /// Computes physical `(x, y)` inside `monitor_pos`/`monitor_size` respecting `HaloAnchor`.
    pub fn compute_anchor_position(
        &self,
        monitor_x: i32,
        monitor_y: i32,
        monitor_w: i32,
        monitor_h: i32,
        scale_factor: f64,
    ) -> (i32, i32) {
        let (lw, lh) = self.overlay_logical_size();
        let pw = (lw as f64 * scale_factor).round() as i32;
        let ph = (lh as f64 * scale_factor).round() as i32;
        let margin = (16.0 * scale_factor).round() as i32;

        match self.config.anchor {
            HaloAnchor::TopCenter => (
                monitor_x + ((monitor_w - pw) / 2).max(0),
                monitor_y + margin,
            ),
            HaloAnchor::BottomCenter => (
                monitor_x + ((monitor_w - pw) / 2).max(0),
                monitor_y + (monitor_h - ph - margin).max(0),
            ),
            HaloAnchor::TopRight => (
                monitor_x + (monitor_w - pw - margin).max(0),
                monitor_y + margin,
            ),
            HaloAnchor::BottomRight => (
                monitor_x + (monitor_w - pw - margin).max(0),
                monitor_y + (monitor_h - ph - margin).max(0),
            ),
            HaloAnchor::TopLeft => (monitor_x + margin, monitor_y + margin),
            HaloAnchor::BottomLeft => (
                monitor_x + margin,
                monitor_y + (monitor_h - ph - margin).max(0),
            ),
        }
    }

    /// Computes animation pulse phase in `[0.0, 1.0]`, frozen to `0.5` when `reduced_motion` is enabled.
    pub fn pulse_phase(&self, elapsed_secs: f32) -> f32 {
        if self.config.reduced_motion {
            0.5
        } else {
            0.5 + 0.5 * (elapsed_secs * 1.75).sin()
        }
    }
}

/// Physical screen coordinates and scale factor of a connected display monitor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DisplayMonitorGeometry {
    pub index: usize,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HaloEdgeKind {
    Top,
    Bottom,
    Left,
    Right,
}

/// Screen-edge overlay window placement for one edge on one display.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonitorEdgeOverlayRect {
    pub monitor_index: usize,
    pub edge: HaloEdgeKind,
    pub physical_x: i32,
    pub physical_y: i32,
    pub physical_width: u32,
    pub physical_height: u32,
    pub logical_x: f64,
    pub logical_y: f64,
    pub logical_width: f64,
    pub logical_height: f64,
}

/// Computes non-overlapping top/bottom/left/right edge overlay rectangles across all
/// connected displays, or only `target_monitor_index` when that index exists.
pub fn compute_multi_monitor_edge_rects(
    monitors: &[DisplayMonitorGeometry],
    target_monitor_index: Option<usize>,
    thickness_logical_px: i32,
) -> Vec<MonitorEdgeOverlayRect> {
    if monitors.is_empty() {
        return Vec::new();
    }

    let selected: Vec<&DisplayMonitorGeometry> = match target_monitor_index {
        Some(idx) if monitors.iter().any(|m| m.index == idx) => {
            monitors.iter().filter(|m| m.index == idx).collect()
        }
        _ => monitors.iter().collect(),
    };

    let mut rects = Vec::with_capacity(selected.len() * 4);
    for monitor in selected {
        let scale = monitor.scale_factor.max(1.0);
        let width = monitor.width as i32;
        let height = monitor.height as i32;
        if width <= 4 || height <= 4 {
            continue;
        }
        let t = ((thickness_logical_px as f64 * scale).round() as i32)
            .max(4)
            .min(width / 3)
            .min(height / 3);
        let left = monitor.x as f64 / scale;
        let top = monitor.y as f64 / scale;
        let logical_w = width as f64 / scale;
        let t_logical = t as f64 / scale;
        let inner_h_phys = (height - 2 * t).max(1);
        let inner_h = inner_h_phys as f64 / scale;

        rects.push(MonitorEdgeOverlayRect {
            monitor_index: monitor.index,
            edge: HaloEdgeKind::Top,
            physical_x: monitor.x,
            physical_y: monitor.y,
            physical_width: width as u32,
            physical_height: t as u32,
            logical_x: left,
            logical_y: top,
            logical_width: logical_w,
            logical_height: t_logical,
        });
        rects.push(MonitorEdgeOverlayRect {
            monitor_index: monitor.index,
            edge: HaloEdgeKind::Bottom,
            physical_x: monitor.x,
            physical_y: monitor.y + height - t,
            physical_width: width as u32,
            physical_height: t as u32,
            logical_x: left,
            logical_y: (monitor.y + height - t) as f64 / scale,
            logical_width: logical_w,
            logical_height: t_logical,
        });
        rects.push(MonitorEdgeOverlayRect {
            monitor_index: monitor.index,
            edge: HaloEdgeKind::Left,
            physical_x: monitor.x,
            physical_y: monitor.y + t,
            physical_width: t as u32,
            physical_height: inner_h_phys as u32,
            logical_x: left,
            logical_y: (monitor.y + t) as f64 / scale,
            logical_width: t_logical,
            logical_height: inner_h,
        });
        rects.push(MonitorEdgeOverlayRect {
            monitor_index: monitor.index,
            edge: HaloEdgeKind::Right,
            physical_x: monitor.x + width - t,
            physical_y: monitor.y + t,
            physical_width: t as u32,
            physical_height: inner_h_phys as u32,
            logical_x: (monitor.x + width - t) as f64 / scale,
            logical_y: (monitor.y + t) as f64 / scale,
            logical_width: t_logical,
            logical_height: inner_h,
        });
    }
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_monitor_edge_rects_cover_all_displays_and_respect_scale_and_target() {
        let monitors = vec![
            DisplayMonitorGeometry {
                index: 0,
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                scale_factor: 1.0,
            },
            DisplayMonitorGeometry {
                index: 1,
                x: 1920,
                y: 0,
                width: 3840,
                height: 2160,
                scale_factor: 2.0,
            },
        ];

        let all_rects = compute_multi_monitor_edge_rects(&monitors, None, 12);
        assert_eq!(all_rects.len(), 8);
        // Display 0: 1920x1080 @ 1.0x -> logical 1920x1080, edge thickness 12
        assert_eq!(all_rects[0].monitor_index, 0);
        assert_eq!(all_rects[0].edge, HaloEdgeKind::Top);
        assert!((all_rects[0].logical_width - 1920.0).abs() < 0.01);
        assert!((all_rects[0].logical_height - 12.0).abs() < 0.01);
        // Display 1: 3840x2160 @ 2.0x -> logical origin (960, 0), logical size 1920x1080, thickness 12
        assert_eq!(all_rects[4].monitor_index, 1);
        assert!((all_rects[4].logical_x - 960.0).abs() < 0.01);
        assert!((all_rects[4].logical_width - 1920.0).abs() < 0.01);
        assert!((all_rects[4].logical_height - 12.0).abs() < 0.01);

        let targeted = compute_multi_monitor_edge_rects(&monitors, Some(1), 12);
        assert_eq!(targeted.len(), 4);
        assert!(targeted.iter().all(|r| r.monitor_index == 1));

        // Out-of-range target falls back to all active displays instead of disappearing.
        let fallback = compute_multi_monitor_edge_rects(&monitors, Some(9), 12);
        assert_eq!(fallback.len(), 8);
    }

    #[test]
    fn halo_never_steals_focus_and_maps_all_privacy_states() {
        let mut ctrl = HaloController::default();
        assert!(!ctrl.steal_keyboard_focus());
        assert!(!ctrl.should_show_overlay()); // AutoHideIdle

        ctrl.update_from_privacy(PrivacyState::Listening, 0.72, None);
        assert!(ctrl.should_show_overlay());
        assert_eq!(ctrl.state.status_badge(), "LISTENING");

        ctrl.update_from_privacy(PrivacyState::Processing, 0.0, None);
        assert_eq!(ctrl.state.status_badge(), "THINKING");

        ctrl.update_from_privacy(PrivacyState::Speaking, 0.0, None);
        assert_eq!(ctrl.state.status_badge(), "SPEAKING");
        assert!(ctrl.on_primary_click());

        ctrl.update_from_privacy(PrivacyState::EmergencyMuted, 0.0, Some("Privacy mute"));
        assert_eq!(ctrl.state.status_badge(), "MUTED");
        assert!(!ctrl.on_primary_click());

        ctrl.dismiss();
        assert!(!ctrl.should_show_overlay());
    }

    #[test]
    fn halo_reduced_motion_and_anchor_math() {
        let mut ctrl = HaloController::default();
        ctrl.config.reduced_motion = true;
        assert_eq!(ctrl.pulse_phase(1.23), 0.5);
        assert_eq!(ctrl.pulse_phase(4.56), 0.5);

        ctrl.config.anchor = HaloAnchor::BottomRight;
        let (x, y) = ctrl.compute_anchor_position(0, 0, 1920, 1080, 1.0);
        assert!(x > 1000 && y > 800);
    }
}
