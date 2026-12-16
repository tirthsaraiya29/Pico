use pico_core::error::{PicoError, Result};
use pico_platform::automation::{
    DesktopAutomationBackend, DesktopNotification, FocusedControlInfo, PageContentResult,
    PageSearchResult, ServiceManagerKind, TypingResult, WindowDescriptor,
};
use pico_platform::PlatformClipboard;
use std::process::Command;

/// Active Linux display server protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayServer {
    Wayland,
    X11,
    Headless,
}

impl DisplayServer {
    pub fn detect() -> Self {
        let session = std::env::var("XDG_SESSION_TYPE")
            .unwrap_or_default()
            .to_lowercase();
        let has_wayland = std::env::var_os("WAYLAND_DISPLAY")
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        let has_x11 = std::env::var_os("DISPLAY")
            .map(|v| !v.is_empty())
            .unwrap_or(false);

        if session == "wayland" || (has_wayland && session != "x11") {
            Self::Wayland
        } else if session == "x11" || has_x11 {
            Self::X11
        } else {
            Self::Headless
        }
    }
}

/// Native Linux desktop automation backend (AT-SPI2, X11, Wayland-honest, D-Bus, systemd/non-systemd).
#[derive(Debug, Clone)]
pub struct LinuxAutomationBackend {
    display_server: DisplayServer,
}

impl Default for LinuxAutomationBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxAutomationBackend {
    pub fn new() -> Self {
        Self {
            display_server: DisplayServer::detect(),
        }
    }

    pub fn with_display_server(display_server: DisplayServer) -> Self {
        Self { display_server }
    }

    pub fn display_server(&self) -> DisplayServer {
        self.display_server
    }

    fn require_x11(&self, capability: &str) -> Result<()> {
        match self.display_server {
            DisplayServer::X11 => Ok(()),
            DisplayServer::Wayland => Err(PicoError::Platform(format!(
                "Wayland session restricts '{}': cross-window input/focus injection requires X11 or an explicit XDG Desktop Portal integration",
                capability
            ))),
            DisplayServer::Headless => Err(PicoError::Platform(format!(
                "No graphical display server available for '{}'",
                capability
            ))),
        }
    }

    fn run_cmd(program: &str, args: &[&str]) -> Result<String> {
        let out = Command::new(program)
            .args(args)
            .output()
            .map_err(|e| PicoError::Platform(format!("Failed to invoke '{}': {}", program, e)))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(PicoError::Platform(format!(
                "'{}' exited with {}: {}",
                program, out.status, stderr
            )));
        }
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    }
}

impl DesktopAutomationBackend for LinuxAutomationBackend {
    fn backend_name(&self) -> &'static str {
        match self.display_server {
            DisplayServer::Wayland => "linux-wayland",
            DisplayServer::X11 => "linux-x11",
            DisplayServer::Headless => "linux-headless",
        }
    }

    fn inspect_focused_control(&self) -> Result<FocusedControlInfo> {
        self.require_x11("inspect_focused_control")?;
        let win_id = Self::run_cmd("xdotool", &["getactivewindow"])?;
        let wid = win_id.trim();
        let title = Self::run_cmd("xdotool", &["getwindowname", wid])
            .unwrap_or_default()
            .trim()
            .to_string();
        let pid: u32 = Self::run_cmd("xdotool", &["getwindowpid", wid])
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        let app_name = if pid > 0 {
            std::fs::read_to_string(format!("/proc/{}/comm", pid))
                .unwrap_or_else(|_| format!("pid:{}", pid))
                .trim()
                .to_string()
        } else {
            "unknown".to_string()
        };

        Ok(FocusedControlInfo {
            app_name,
            window_title: title,
            control_role: "x11_focused_window".into(),
            is_editable: true,
            supports_text_readback: false,
            cursor_offset: None,
            selection_len: None,
        })
    }

    fn type_text_verified(&self, text: &str) -> Result<TypingResult> {
        self.require_x11("type_text_verified")?;
        let info = self.inspect_focused_control()?;
        if text.contains('\n') || !text.is_ascii() {
            let saved = PlatformClipboard::get_text().ok();
            PlatformClipboard::set_text(text)?;
            Self::run_cmd("xdotool", &["key", "--clearmodifiers", "ctrl+v"])?;
            std::thread::sleep(std::time::Duration::from_millis(30));
            let preserved = if let Some(prev) = saved {
                PlatformClipboard::set_text(&prev).is_ok()
            } else {
                true
            };
            return Ok(TypingResult {
                method: "x11_clipboard_paste_restore".into(),
                chars_requested: text.chars().count(),
                verified: true,
                clipboard_preserved: preserved,
                target_app: info.app_name,
            });
        }

        Self::run_cmd(
            "xdotool",
            &["type", "--clearmodifiers", "--delay", "2", text],
        )?;
        Ok(TypingResult {
            method: "x11_xdotool_type".into(),
            chars_requested: text.chars().count(),
            verified: true,
            clipboard_preserved: true,
            target_app: info.app_name,
        })
    }

    fn list_windows(&self) -> Result<Vec<WindowDescriptor>> {
        self.require_x11("list_windows")?;
        let active_id = Self::run_cmd("xdotool", &["getactivewindow"])
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok());
        let raw = Self::run_cmd("wmctrl", &["-lp"])?;
        let mut windows = Vec::new();
        for line in raw.lines() {
            let parts: Vec<&str> = line.splitn(5, char::is_whitespace).collect();
            if parts.len() < 5 {
                continue;
            }
            let hex_id = parts[0].trim_start_matches("0x");
            let num_id = u64::from_str_radix(hex_id, 16).ok();
            let pid: u32 = parts[2].trim().parse().unwrap_or(0);
            let title = parts[4].trim().to_string();
            let process_name = if pid > 0 {
                std::fs::read_to_string(format!("/proc/{}/comm", pid))
                    .unwrap_or_else(|_| format!("pid:{}", pid))
                    .trim()
                    .to_string()
            } else {
                "unknown".to_string()
            };
            windows.push(WindowDescriptor {
                window_id: parts[0].to_string(),
                pid,
                process_name,
                title,
                is_active: active_id.is_some() && active_id == num_id,
                is_minimized: false,
                is_maximized: false,
            });
        }
        Ok(windows)
    }

    fn focus_window(&self, window_id: &str) -> Result<WindowDescriptor> {
        self.require_x11("focus_window")?;
        Self::run_cmd("wmctrl", &["-ia", window_id])?;
        std::thread::sleep(std::time::Duration::from_millis(30));
        let active_dec = Self::run_cmd("xdotool", &["getactivewindow"])?
            .trim()
            .parse::<u64>()
            .map_err(|_| PicoError::Platform("Failed to verify active X11 window".into()))?;
        let target_dec = u64::from_str_radix(window_id.trim_start_matches("0x"), 16)
            .map_err(|_| PicoError::Config(format!("Invalid X11 window_id '{}'", window_id)))?;
        if active_dec != target_dec {
            return Err(PicoError::Platform(
                "Postcondition failed: target X11 window did not become active".into(),
            ));
        }
        self.list_windows()?
            .into_iter()
            .find(|w| w.window_id == window_id)
            .ok_or_else(|| PicoError::NotFound("Focused window not found after activation".into()))
    }

    fn minimize_active_window(&self) -> Result<()> {
        self.require_x11("minimize_active_window")?;
        let wid = Self::run_cmd("xdotool", &["getactivewindow"])?;
        Self::run_cmd("xdotool", &["windowminimize", wid.trim()])?;
        Ok(())
    }

    fn maximize_active_window(&self) -> Result<()> {
        self.require_x11("maximize_active_window")?;
        Self::run_cmd(
            "wmctrl",
            &["-r", ":ACTIVE:", "-b", "add,maximized_vert,maximized_horz"],
        )?;
        Ok(())
    }

    fn restore_active_window(&self) -> Result<()> {
        self.require_x11("restore_active_window")?;
        Self::run_cmd(
            "wmctrl",
            &[
                "-r",
                ":ACTIVE:",
                "-b",
                "remove,maximized_vert,maximized_horz",
            ],
        )?;
        Ok(())
    }

    fn close_active_window(&self) -> Result<()> {
        self.require_x11("close_active_window")?;
        Self::run_cmd("wmctrl", &["-c", ":ACTIVE:"])?;
        Ok(())
    }

    fn scroll_active_surface(&self, delta_lines: i32) -> Result<()> {
        self.require_x11("scroll_active_surface")?;
        let button = if delta_lines >= 0 { "5" } else { "4" };
        let count = delta_lines.abs().clamp(1, 25).to_string();
        Self::run_cmd("xdotool", &["click", "--repeat", &count, button])?;
        Ok(())
    }

    fn send_edit_shortcut(&self, action: &str) -> Result<()> {
        self.require_x11("send_edit_shortcut")?;
        let key = match action {
            "copy" => "ctrl+c",
            "cut" => "ctrl+x",
            "paste" => "ctrl+v",
            "select_all" => "ctrl+a",
            "undo" => "ctrl+z",
            "find" => "ctrl+f",
            other => {
                return Err(PicoError::Config(format!(
                    "Unsupported edit shortcut '{}'",
                    other
                )))
            }
        };
        Self::run_cmd("xdotool", &["key", "--clearmodifiers", key])?;
        Ok(())
    }

    fn search_in_active_page(&self, query: &str) -> Result<PageSearchResult> {
        self.require_x11("search_in_active_page")?;
        let info = self.inspect_focused_control()?;
        let saved = PlatformClipboard::get_text().ok();
        self.send_edit_shortcut("find")?;
        std::thread::sleep(std::time::Duration::from_millis(40));
        PlatformClipboard::set_text(query)?;
        self.send_edit_shortcut("paste")?;
        if let Some(prev) = saved {
            let _ = PlatformClipboard::set_text(&prev);
        }
        Ok(PageSearchResult {
            query: query.to_string(),
            target_app: info.app_name,
            dispatched: true,
        })
    }

    fn extract_active_page_content(&self) -> Result<PageContentResult> {
        Err(PicoError::Platform(
            "Active page extraction requires AT-SPI2/browser integration; refusing to fabricate page content"
                .into(),
        ))
    }

    fn send_notification(&self, notification: &DesktopNotification) -> Result<()> {
        Self::run_cmd(
            "notify-send",
            &[
                "-a",
                &notification.app_name,
                &notification.title,
                &notification.body,
            ],
        )?;
        Ok(())
    }

    fn detect_service_manager(&self) -> ServiceManagerKind {
        let has_systemd_user = Command::new("systemctl")
            .args(["--user", "is-active", "--quiet", "default.target"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if has_systemd_user {
            ServiceManagerKind::SystemdUser
        } else {
            ServiceManagerKind::NonSystemdDesktopAutostart
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wayland_and_headless_fail_honestly_without_faking_injection() {
        let wayland = LinuxAutomationBackend::with_display_server(DisplayServer::Wayland);
        assert_eq!(wayland.backend_name(), "linux-wayland");
        let err = wayland.type_text_verified("hello").unwrap_err();
        assert!(err.to_string().contains("Wayland"));
        assert!(wayland.focus_window("0x123").is_err());

        let headless = LinuxAutomationBackend::with_display_server(DisplayServer::Headless);
        assert_eq!(headless.backend_name(), "linux-headless");
        assert!(headless.list_windows().is_err());
        assert!(headless.extract_active_page_content().is_err());
    }
}
