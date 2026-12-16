use pico_core::error::{PicoError, Result};
use pico_platform::automation::{
    DesktopAutomationBackend, DesktopNotification, FocusedControlInfo, GlobalShortcut,
    PageContentResult, PageSearchResult, ServiceManagerKind, TypingResult, WindowDescriptor,
};
use pico_platform::PlatformClipboard;
use std::collections::{HashSet, VecDeque};
use std::process::Command;
use std::sync::Arc;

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

/// Capabilities exposed by `org.freedesktop.portal.Desktop` in a Wayland session.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WaylandPortalStatus {
    pub remote_desktop_available: bool,
    pub remote_desktop_version: Option<u32>,
    pub global_shortcuts_available: bool,
    pub global_shortcuts_version: Option<u32>,
}

/// Authorized XDG Desktop Portal `RemoteDesktop` session handle for keyboard dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaylandRemoteDesktopSession {
    pub session_handle: String,
    pub request_handle: String,
    pub authorized_devices: u32,
}

/// Command runner abstraction enabling deterministic tests for AT-SPI2, X11, and Portal calls.
pub trait LinuxCommandRunner: Send + Sync {
    fn run(&self, program: &str, args: &[&str]) -> Result<String>;
}

#[derive(Debug, Default, Clone, Copy)]
struct SystemCommandRunner;

impl LinuxCommandRunner for SystemCommandRunner {
    fn run(&self, program: &str, args: &[&str]) -> Result<String> {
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct AtspiFocusProbe {
    bus_address: String,
    dest: String,
    object_path: String,
    role: String,
    is_editable: bool,
    supports_text_readback: bool,
    text_content: Option<String>,
}

const VERIFIED_TERMINAL_PROCS: &[&str] = &[
    "alacritty",
    "kitty",
    "wezterm",
    "wezterm-gui",
    "foot",
    "gnome-terminal",
    "gnome-terminal-",
    "konsole",
    "xterm",
    "uxterm",
    "xfce4-terminal",
    "tilix",
    "terminator",
    "urxvt",
    "st",
];

fn is_verified_terminal_app(app_name: &str) -> bool {
    let lower = app_name.trim().to_ascii_lowercase();
    VERIFIED_TERMINAL_PROCS.iter().any(|p| lower.starts_with(p))
}

fn decimal_wid_to_hex(wid: &str) -> Option<String> {
    let trimmed = wid.trim();
    if trimmed.starts_with("0x") || trimmed.starts_with("0X") {
        Some(trimmed.to_ascii_lowercase())
    } else {
        trimmed
            .parse::<u64>()
            .ok()
            .map(|id| format!("0x{:08x}", id))
    }
}

fn extract_gdbus_single_string(output: &str) -> Option<String> {
    let start = output.find('\'')?;
    let rest = &output[start + 1..];
    let end = rest.rfind('\'')?;
    Some(rest[..end].to_string())
}

fn parse_gdbus_u32(output: &str) -> Option<u32> {
    for raw in output.split(['(', ')', '<', '>', ',', '\'', ' ', '\t', '\n']) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(v) = trimmed.parse::<u32>() {
                return Some(v);
            }
        }
    }
    None
}

fn parse_gdbus_object_refs(output: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut idx = 0;
    let bytes = output.as_bytes();
    while idx < bytes.len() {
        if bytes[idx] == b'(' {
            if let Some(close) = output[idx + 1..].find(')') {
                let inner = &output[idx + 1..idx + 1 + close];
                if inner.contains('(') {
                    idx += 1;
                    continue;
                }
                if let Some((a, b)) = inner.split_once(',') {
                    let bus = a.trim().trim_matches('\'').to_string();
                    let path = b.trim().trim_matches('\'').to_string();
                    if !bus.is_empty() && path.starts_with('/') {
                        out.push((bus, path));
                    }
                }
                idx += close + 2;
                continue;
            }
        }
        idx += 1;
    }
    out
}

fn parse_atspi_u32_pair(output: &str) -> Option<(u32, u32)> {
    let nums: Vec<u32> = output
        .split(|c: char| !c.is_ascii_digit())
        .filter(|t| !t.is_empty())
        .filter_map(|t| t.parse::<u32>().ok())
        .collect();
    if nums.len() >= 2 {
        Some((nums[0], nums[1]))
    } else {
        None
    }
}

fn net_wm_state_has(xprop_out: &str, atom: &str) -> bool {
    xprop_out.contains(atom)
}

fn extract_portal_field_string(output: &str, field: &str) -> Option<String> {
    let key = format!("'{}'", field);
    let idx = output.find(&key)?;
    let after = &output[idx + key.len()..];
    let q1 = after.find('\'')?;
    let rest = &after[q1 + 1..];
    let q2 = rest.find('\'')?;
    Some(rest[..q2].to_string())
}

fn extract_portal_field_u32(output: &str, field: &str) -> Option<u32> {
    let key = format!("'{}'", field);
    let idx = output.find(&key)?;
    parse_gdbus_u32(&output[idx + key.len()..])
}

/// Native Linux desktop automation backend (AT-SPI2, X11 postconditions, XDG Portal).
#[derive(Clone)]
pub struct LinuxAutomationBackend {
    display_server: DisplayServer,
    runner: Arc<dyn LinuxCommandRunner>,
}

impl std::fmt::Debug for LinuxAutomationBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LinuxAutomationBackend")
            .field("display_server", &self.display_server)
            .finish()
    }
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
            runner: Arc::new(SystemCommandRunner),
        }
    }

    pub fn with_display_server(display_server: DisplayServer) -> Self {
        Self {
            display_server,
            runner: Arc::new(SystemCommandRunner),
        }
    }

    pub fn with_runner(display_server: DisplayServer, runner: Arc<dyn LinuxCommandRunner>) -> Self {
        Self {
            display_server,
            runner,
        }
    }

    pub fn display_server(&self) -> DisplayServer {
        self.display_server
    }

    fn require_x11(&self, capability: &str) -> Result<()> {
        match self.display_server {
            DisplayServer::X11 => Ok(()),
            DisplayServer::Wayland => {
                let portals = self.probe_wayland_portals();
                Err(PicoError::Platform(format!(
                    "WaylandRestriction: '{}' requires explicit XDG Desktop Portal authorization (RemoteDesktop={}, GlobalShortcuts={})",
                    capability, portals.remote_desktop_available, portals.global_shortcuts_available
                )))
            }
            DisplayServer::Headless => Err(PicoError::Platform(format!(
                "No graphical display server available for '{}'",
                capability
            ))),
        }
    }

    fn run_cmd(&self, program: &str, args: &[&str]) -> Result<String> {
        self.runner.run(program, args)
    }

    /// Probes XDG Desktop Portal capabilities (`RemoteDesktop` / `GlobalShortcuts`) over D-Bus.
    pub fn probe_wayland_portals(&self) -> WaylandPortalStatus {
        let query_version = |iface: &str| -> Option<u32> {
            let out = self
                .run_cmd(
                    "gdbus",
                    &[
                        "call",
                        "--session",
                        "--dest",
                        "org.freedesktop.portal.Desktop",
                        "--object-path",
                        "/org/freedesktop/portal/desktop",
                        "--method",
                        "org.freedesktop.DBus.Properties.Get",
                        iface,
                        "version",
                    ],
                )
                .ok()?;
            parse_gdbus_u32(&out)
        };
        let remote_ver = query_version("org.freedesktop.portal.RemoteDesktop");
        let shortcuts_ver = query_version("org.freedesktop.portal.GlobalShortcuts");
        WaylandPortalStatus {
            remote_desktop_available: remote_ver.is_some(),
            remote_desktop_version: remote_ver,
            global_shortcuts_available: shortcuts_ver.is_some(),
            global_shortcuts_version: shortcuts_ver,
        }
    }

    /// Requests an XDG Desktop Portal `RemoteDesktop` session when running under Wayland.
    pub fn start_wayland_remote_desktop_session(&self, session_token: &str) -> Result<String> {
        if self.display_server == DisplayServer::Headless {
            return Err(PicoError::Platform(
                "WaylandRestriction: cannot open RemoteDesktop portal session in headless session"
                    .into(),
            ));
        }
        let token = session_token.trim();
        if token.is_empty() {
            return Err(PicoError::Config("session_token must not be empty".into()));
        }
        let arg = format!(
            "{{'session_handle_token': <'{}'>, 'handle_token': <'pico_req_{}'>}}",
            token, token
        );
        let out = self
            .run_cmd(
                "gdbus",
                &[
                    "call",
                    "--session",
                    "--dest",
                    "org.freedesktop.portal.Desktop",
                    "--object-path",
                    "/org/freedesktop/portal/desktop",
                    "--method",
                    "org.freedesktop.portal.RemoteDesktop.CreateSession",
                    &arg,
                ],
            )
            .map_err(|e| {
                PicoError::Platform(format!(
                    "WaylandRestriction: RemoteDesktop portal unavailable ({e})"
                ))
            })?;
        extract_gdbus_single_string(&out).ok_or_else(|| {
            PicoError::Platform(
                "WaylandRestriction: RemoteDesktop.CreateSession returned no request handle".into(),
            )
        })
    }

    fn await_portal_request_response(&self, request_handle: &str) -> Result<String> {
        let out = self
            .run_cmd(
                "gdbus",
                &[
                    "monitor",
                    "--session",
                    "--dest",
                    "org.freedesktop.portal.Desktop",
                    "--object-path",
                    request_handle,
                ],
            )
            .map_err(|e| {
                PicoError::Platform(format!(
                    "WaylandRestriction: failed waiting for portal Request.Response ({e})"
                ))
            })?;
        let code = parse_gdbus_u32(&out).ok_or_else(|| {
            PicoError::Platform(
                "WaylandRestriction: portal Request.Response did not include status code".into(),
            )
        })?;
        match code {
            0 => Ok(out),
            1 => Err(PicoError::Security(
                "PermissionDenied: user cancelled XDG Desktop Portal authorization".into(),
            )),
            other => Err(PicoError::Platform(format!(
                "WaylandRestriction: compositor denied XDG Desktop Portal request (response={other})"
            ))),
        }
    }

    /// Runs the full XDG Desktop Portal `RemoteDesktop` lifecycle:
    /// `CreateSession` -> `Request.Response` -> `SelectDevices` -> `Start`.
    pub fn authorize_wayland_remote_desktop_session(
        &self,
        session_token: &str,
    ) -> Result<WaylandRemoteDesktopSession> {
        let create_req = self.start_wayland_remote_desktop_session(session_token)?;
        let create_resp = self.await_portal_request_response(&create_req)?;
        let session_handle = extract_portal_field_string(&create_resp, "session_handle")
            .ok_or_else(|| {
                PicoError::Platform(
                    "WaylandRestriction: CreateSession response missing session_handle".into(),
                )
            })?;

        let select_arg = format!(
            "{{'types': <uint32 1>, 'handle_token': <'pico_sel_{}'>}}",
            session_token.trim()
        );
        let select_out = self
            .run_cmd(
                "gdbus",
                &[
                    "call",
                    "--session",
                    "--dest",
                    "org.freedesktop.portal.Desktop",
                    "--object-path",
                    "/org/freedesktop/portal/desktop",
                    "--method",
                    "org.freedesktop.portal.RemoteDesktop.SelectDevices",
                    &session_handle,
                    &select_arg,
                ],
            )
            .map_err(|e| {
                PicoError::Platform(format!(
                    "WaylandRestriction: RemoteDesktop.SelectDevices failed ({e})"
                ))
            })?;
        let select_req = extract_gdbus_single_string(&select_out).ok_or_else(|| {
            PicoError::Platform(
                "WaylandRestriction: SelectDevices returned no request handle".into(),
            )
        })?;
        let _ = self.await_portal_request_response(&select_req)?;

        let start_arg = format!(
            "{{'handle_token': <'pico_start_{}'>}}",
            session_token.trim()
        );
        let start_out = self
            .run_cmd(
                "gdbus",
                &[
                    "call",
                    "--session",
                    "--dest",
                    "org.freedesktop.portal.Desktop",
                    "--object-path",
                    "/org/freedesktop/portal/desktop",
                    "--method",
                    "org.freedesktop.portal.RemoteDesktop.Start",
                    &session_handle,
                    "",
                    &start_arg,
                ],
            )
            .map_err(|e| {
                PicoError::Platform(format!(
                    "WaylandRestriction: RemoteDesktop.Start failed ({e})"
                ))
            })?;
        let start_req = extract_gdbus_single_string(&start_out).ok_or_else(|| {
            PicoError::Platform("WaylandRestriction: Start returned no request handle".into())
        })?;
        let start_resp = self.await_portal_request_response(&start_req)?;
        let authorized_devices = extract_portal_field_u32(&start_resp, "devices").unwrap_or(1);

        Ok(WaylandRemoteDesktopSession {
            session_handle,
            request_handle: start_req,
            authorized_devices,
        })
    }

    /// Dispatches a keyboard keycode event over an authorized `RemoteDesktop` portal session.
    pub fn notify_wayland_keyboard_keycode(
        &self,
        session: &WaylandRemoteDesktopSession,
        keycode: i32,
        pressed: bool,
    ) -> Result<()> {
        let state = if pressed { "1" } else { "0" };
        let keycode_str = keycode.to_string();
        self.run_cmd(
            "gdbus",
            &[
                "call",
                "--session",
                "--dest",
                "org.freedesktop.portal.Desktop",
                "--object-path",
                "/org/freedesktop/portal/desktop",
                "--method",
                "org.freedesktop.portal.RemoteDesktop.NotifyKeyboardKeycode",
                &session.session_handle,
                "{}",
                &keycode_str,
                state,
            ],
        )
        .map(|_| ())
        .map_err(|e| {
            PicoError::Platform(format!(
                "WaylandRestriction: NotifyKeyboardKeycode failed ({e})"
            ))
        })
    }

    /// Dispatches a keyboard keysym event over an authorized `RemoteDesktop` portal session.
    pub fn notify_wayland_keyboard_keysym(
        &self,
        session: &WaylandRemoteDesktopSession,
        keysym: i32,
        pressed: bool,
    ) -> Result<()> {
        let state = if pressed { "1" } else { "0" };
        let keysym_str = keysym.to_string();
        self.run_cmd(
            "gdbus",
            &[
                "call",
                "--session",
                "--dest",
                "org.freedesktop.portal.Desktop",
                "--object-path",
                "/org/freedesktop/portal/desktop",
                "--method",
                "org.freedesktop.portal.RemoteDesktop.NotifyKeyboardKeysym",
                &session.session_handle,
                "{}",
                &keysym_str,
                state,
            ],
        )
        .map(|_| ())
        .map_err(|e| {
            PicoError::Platform(format!(
                "WaylandRestriction: NotifyKeyboardKeysym failed ({e})"
            ))
        })
    }

    /// Creates an XDG Desktop Portal `GlobalShortcuts` session when supported by compositor.
    pub fn register_wayland_global_shortcuts(
        &self,
        shortcuts: &[GlobalShortcut],
    ) -> Result<String> {
        if shortcuts.is_empty() {
            return Err(PicoError::Config("No global shortcuts supplied".into()));
        }
        let arg = "{'session_handle_token': <'pico_gs'>, 'handle_token': <'pico_gs_req'>}";
        let out = self.run_cmd(
            "gdbus",
            &[
                "call",
                "--session",
                "--dest",
                "org.freedesktop.portal.Desktop",
                "--object-path",
                "/org/freedesktop/portal/desktop",
                "--method",
                "org.freedesktop.portal.GlobalShortcuts.CreateSession",
                arg,
            ],
        )?;
        extract_gdbus_single_string(&out).ok_or_else(|| {
            PicoError::Platform("GlobalShortcuts.CreateSession returned no request handle".into())
        })
    }

    fn resolve_atspi_bus_address(&self) -> Option<String> {
        if let Ok(out) = self.run_cmd(
            "gdbus",
            &[
                "call",
                "--session",
                "--dest",
                "org.a11y.Bus",
                "--object-path",
                "/org/a11y/bus",
                "--method",
                "org.a11y.Bus.GetAddress",
            ],
        ) {
            if let Some(addr) = extract_gdbus_single_string(&out) {
                return Some(addr);
            }
        }
        std::env::var("AT_SPI_BUS_ADDRESS")
            .ok()
            .map(|a| a.trim().to_string())
            .filter(|a| !a.is_empty())
    }

    fn probe_atspi_focus(&self, target_pid: u32) -> Option<AtspiFocusProbe> {
        let addr = self.resolve_atspi_bus_address()?;
        let children_out = self
            .run_cmd(
                "gdbus",
                &[
                    "call",
                    "--address",
                    &addr,
                    "--dest",
                    "org.a11y.atspi.Registry",
                    "--object-path",
                    "/org/a11y/atspi/accessible/root",
                    "--method",
                    "org.a11y.atspi.Accessible.GetChildren",
                ],
            )
            .ok()?;
        let apps = parse_gdbus_object_refs(&children_out);

        let mut matched_app = None;
        for (bus, path) in &apps {
            if target_pid == 0 {
                matched_app = Some((bus.clone(), path.clone()));
                break;
            }
            if let Ok(pid_out) = self.run_cmd(
                "gdbus",
                &[
                    "call",
                    "--address",
                    &addr,
                    "--dest",
                    "org.freedesktop.DBus",
                    "--object-path",
                    "/org/freedesktop/DBus",
                    "--method",
                    "org.freedesktop.DBus.GetConnectionUnixProcessID",
                    bus,
                ],
            ) {
                if parse_gdbus_u32(&pid_out) == Some(target_pid) {
                    matched_app = Some((bus.clone(), path.clone()));
                    break;
                }
            }
        }
        let (app_bus, app_path) = matched_app?;

        // Focused-branch-first bounded traversal with cycle protection across deep trees.
        const ATSPI_MAX_INSPECTED_NODES: usize = 512;
        const ATSPI_STATE_ACTIVE: u32 = 1 << 1;
        const ATSPI_STATE_EDITABLE: u32 = 1 << 7;
        const ATSPI_STATE_FOCUSED: u32 = 1 << 12;

        let mut worklist = VecDeque::from([(app_bus.clone(), app_path.clone())]);
        let mut visited: HashSet<(String, String)> = HashSet::new();
        let mut inspected = 0usize;
        let mut focused_node = (app_bus, app_path);
        while let Some((bus, path)) = worklist.pop_front() {
            if inspected >= ATSPI_MAX_INSPECTED_NODES {
                break;
            }
            if !visited.insert((bus.clone(), path.clone())) {
                continue;
            }
            inspected += 1;

            let mut prioritize_children = false;
            if let Ok(state_out) = self.run_cmd(
                "gdbus",
                &[
                    "call",
                    "--address",
                    &addr,
                    "--dest",
                    &bus,
                    "--object-path",
                    &path,
                    "--method",
                    "org.a11y.atspi.Accessible.GetState",
                ],
            ) {
                if let Some((low, _high)) = parse_atspi_u32_pair(&state_out) {
                    if (low & ATSPI_STATE_FOCUSED) != 0 {
                        focused_node = (bus, path);
                        break;
                    }
                    prioritize_children = (low & (ATSPI_STATE_ACTIVE | ATSPI_STATE_EDITABLE)) != 0;
                }
            }
            if let Ok(sub_out) = self.run_cmd(
                "gdbus",
                &[
                    "call",
                    "--address",
                    &addr,
                    "--dest",
                    &bus,
                    "--object-path",
                    &path,
                    "--method",
                    "org.a11y.atspi.Accessible.GetChildren",
                ],
            ) {
                let children: Vec<(String, String)> = parse_gdbus_object_refs(&sub_out)
                    .into_iter()
                    .filter(|c| !visited.contains(c))
                    .take(64)
                    .collect();
                if prioritize_children {
                    for child in children.into_iter().rev() {
                        worklist.push_front(child);
                    }
                } else {
                    for child in children {
                        worklist.push_back(child);
                    }
                }
            }
        }

        let (bus, path) = focused_node;
        let role = self
            .run_cmd(
                "gdbus",
                &[
                    "call",
                    "--address",
                    &addr,
                    "--dest",
                    &bus,
                    "--object-path",
                    &path,
                    "--method",
                    "org.a11y.atspi.Accessible.GetRoleName",
                ],
            )
            .ok()
            .and_then(|s| extract_gdbus_single_string(&s))
            .unwrap_or_else(|| "unknown".into());

        let interfaces = self
            .run_cmd(
                "gdbus",
                &[
                    "call",
                    "--address",
                    &addr,
                    "--dest",
                    &bus,
                    "--object-path",
                    &path,
                    "--method",
                    "org.a11y.atspi.Accessible.GetInterfaces",
                ],
            )
            .unwrap_or_default();

        let state_bits = self
            .run_cmd(
                "gdbus",
                &[
                    "call",
                    "--address",
                    &addr,
                    "--dest",
                    &bus,
                    "--object-path",
                    &path,
                    "--method",
                    "org.a11y.atspi.Accessible.GetState",
                ],
            )
            .ok()
            .and_then(|s| parse_atspi_u32_pair(&s));

        let has_editable_iface = interfaces.contains("EditableText");
        let has_text_iface = interfaces.contains("org.a11y.atspi.Text");
        let has_editable_state = state_bits
            .map(|(low, _)| (low & (1 << 7)) != 0)
            .unwrap_or(false);
        let role_lower = role.to_ascii_lowercase();
        let role_editable = matches!(
            role_lower.as_str(),
            "text" | "entry" | "terminal" | "password text" | "document text" | "combo box"
        );
        let role_readonly = matches!(
            role_lower.as_str(),
            "push button" | "button" | "label" | "frame" | "menu" | "menu item" | "check box"
        );

        let is_editable =
            !role_readonly && (has_editable_iface || has_editable_state || role_editable);

        let text_content = if has_text_iface {
            self.read_atspi_text(&addr, &bus, &path)
        } else {
            None
        };

        Some(AtspiFocusProbe {
            bus_address: addr,
            dest: bus,
            object_path: path,
            role,
            is_editable,
            supports_text_readback: has_text_iface && text_content.is_some(),
            text_content,
        })
    }

    fn read_atspi_text(&self, addr: &str, bus: &str, path: &str) -> Option<String> {
        let out = self
            .run_cmd(
                "gdbus",
                &[
                    "call",
                    "--address",
                    addr,
                    "--dest",
                    bus,
                    "--object-path",
                    path,
                    "--method",
                    "org.a11y.atspi.Text.GetText",
                    "0",
                    "-1",
                ],
            )
            .ok()?;
        extract_gdbus_single_string(&out)
    }

    fn inspect_focused_with_probe(&self) -> Result<(FocusedControlInfo, Option<AtspiFocusProbe>)> {
        self.require_x11("inspect_focused_control")?;
        let win_id = self.run_cmd("xdotool", &["getactivewindow"])?;
        let wid = win_id.trim();
        let title = self
            .run_cmd("xdotool", &["getwindowname", wid])
            .unwrap_or_default()
            .trim()
            .to_string();
        let pid: u32 = self
            .run_cmd("xdotool", &["getwindowpid", wid])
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

        if let Some(probe) = self.probe_atspi_focus(pid) {
            let info = FocusedControlInfo {
                app_name,
                window_title: title,
                control_role: probe.role.clone(),
                is_editable: probe.is_editable,
                supports_text_readback: probe.supports_text_readback,
                cursor_offset: None,
                selection_len: None,
            };
            return Ok((info, Some(probe)));
        }

        // Verified terminal heuristic fallback when AT-SPI2 isn't available on the app.
        let terminal_editable = is_verified_terminal_app(&app_name);
        Ok((
            FocusedControlInfo {
                app_name,
                window_title: title,
                control_role: if terminal_editable {
                    "terminal_heuristic".into()
                } else {
                    "x11_window_unverified".into()
                },
                is_editable: terminal_editable,
                supports_text_readback: false,
                cursor_offset: None,
                selection_len: None,
            },
            None,
        ))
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
        let (info, _) = self.inspect_focused_with_probe()?;
        Ok(info)
    }

    fn type_text_verified(&self, text: &str) -> Result<TypingResult> {
        let (info, probe) = self.inspect_focused_with_probe()?;
        if !info.is_editable {
            return Err(PicoError::Platform(format!(
                "Refusing to type into '{}' (role='{}'): focused control is not editable",
                info.app_name, info.control_role
            )));
        }

        let before = probe.as_ref().and_then(|p| p.text_content.clone());
        let (method, clipboard_preserved) = if text.contains('\n') || !text.is_ascii() {
            let saved = PlatformClipboard::get_text().ok();
            PlatformClipboard::set_text(text)?;
            self.run_cmd("xdotool", &["key", "--clearmodifiers", "ctrl+v"])?;
            std::thread::sleep(std::time::Duration::from_millis(30));
            let preserved = if let Some(prev) = saved {
                PlatformClipboard::set_text(&prev).is_ok()
            } else {
                true
            };
            ("x11_clipboard_paste_restore".to_string(), preserved)
        } else {
            self.run_cmd(
                "xdotool",
                &["type", "--clearmodifiers", "--delay", "2", text],
            )?;
            ("x11_xdotool_type".to_string(), true)
        };

        let verified = match probe {
            Some(ref p) if p.supports_text_readback => {
                let after = self.read_atspi_text(&p.bus_address, &p.dest, &p.object_path);
                match after {
                    Some(after_txt) => {
                        after_txt.contains(text)
                            || (before.as_deref() != Some(after_txt.as_str())
                                && after_txt.chars().count()
                                    > before.as_deref().map(|b| b.chars().count()).unwrap_or(0))
                    }
                    None => false,
                }
            }
            _ => false,
        };

        Ok(TypingResult {
            method,
            chars_requested: text.chars().count(),
            verified,
            clipboard_preserved,
            target_app: info.app_name,
        })
    }

    fn list_windows(&self) -> Result<Vec<WindowDescriptor>> {
        self.require_x11("list_windows")?;
        let active_id = self
            .run_cmd("xdotool", &["getactivewindow"])
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok());
        let raw = self.run_cmd("wmctrl", &["-lp"])?;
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
            let state_str = self
                .run_cmd("xprop", &["-id", parts[0], "_NET_WM_STATE"])
                .unwrap_or_default();
            let is_minimized = net_wm_state_has(&state_str, "_NET_WM_STATE_HIDDEN");
            let is_maximized = net_wm_state_has(&state_str, "_NET_WM_STATE_MAXIMIZED_VERT")
                && net_wm_state_has(&state_str, "_NET_WM_STATE_MAXIMIZED_HORZ");
            windows.push(WindowDescriptor {
                window_id: parts[0].to_string(),
                pid,
                process_name,
                title,
                is_active: active_id.is_some() && active_id == num_id,
                is_minimized,
                is_maximized,
            });
        }
        Ok(windows)
    }

    fn focus_window(&self, window_id: &str) -> Result<WindowDescriptor> {
        self.require_x11("focus_window")?;
        self.run_cmd("wmctrl", &["-ia", window_id])?;
        std::thread::sleep(std::time::Duration::from_millis(30));
        let active_dec = self
            .run_cmd("xdotool", &["getactivewindow"])?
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
        let wid = self.run_cmd("xdotool", &["getactivewindow"])?;
        let wid = wid.trim();
        let hex_wid = decimal_wid_to_hex(wid).unwrap_or_else(|| wid.to_string());
        self.run_cmd("xdotool", &["windowminimize", wid])?;
        let state = self
            .run_cmd("xprop", &["-id", &hex_wid, "_NET_WM_STATE"])
            .unwrap_or_default();
        let active_after = self
            .run_cmd("xdotool", &["getactivewindow"])
            .ok()
            .map(|s| s.trim().to_string());
        if !net_wm_state_has(&state, "_NET_WM_STATE_HIDDEN") && active_after.as_deref() == Some(wid)
        {
            return Err(PicoError::Platform(
                "X11 postcondition failed: window remained active and not _NET_WM_STATE_HIDDEN after minimize"
                    .into(),
            ));
        }
        Ok(())
    }

    fn maximize_active_window(&self) -> Result<()> {
        self.require_x11("maximize_active_window")?;
        let wid = self.run_cmd("xdotool", &["getactivewindow"])?;
        let wid = wid.trim();
        let hex_wid = decimal_wid_to_hex(wid).unwrap_or_else(|| wid.to_string());
        self.run_cmd(
            "wmctrl",
            &["-ir", &hex_wid, "-b", "add,maximized_vert,maximized_horz"],
        )?;
        let state = self.run_cmd("xprop", &["-id", &hex_wid, "_NET_WM_STATE"])?;
        if !net_wm_state_has(&state, "_NET_WM_STATE_MAXIMIZED_VERT")
            || !net_wm_state_has(&state, "_NET_WM_STATE_MAXIMIZED_HORZ")
        {
            return Err(PicoError::Platform(
                "X11 postcondition failed: _NET_WM_STATE_MAXIMIZED_{VERT,HORZ} not set".into(),
            ));
        }
        Ok(())
    }

    fn restore_active_window(&self) -> Result<()> {
        self.require_x11("restore_active_window")?;
        let wid = self.run_cmd("xdotool", &["getactivewindow"])?;
        let wid = wid.trim();
        let hex_wid = decimal_wid_to_hex(wid).unwrap_or_else(|| wid.to_string());
        self.run_cmd(
            "wmctrl",
            &[
                "-ir",
                &hex_wid,
                "-b",
                "remove,maximized_vert,maximized_horz,hidden",
            ],
        )?;
        let state = self.run_cmd("xprop", &["-id", &hex_wid, "_NET_WM_STATE"])?;
        if net_wm_state_has(&state, "_NET_WM_STATE_MAXIMIZED_VERT")
            || net_wm_state_has(&state, "_NET_WM_STATE_MAXIMIZED_HORZ")
            || net_wm_state_has(&state, "_NET_WM_STATE_HIDDEN")
        {
            return Err(PicoError::Platform(
                "X11 postcondition failed: window still has maximized or hidden _NET_WM_STATE"
                    .into(),
            ));
        }
        Ok(())
    }

    fn close_active_window(&self) -> Result<()> {
        self.require_x11("close_active_window")?;
        let wid = self.run_cmd("xdotool", &["getactivewindow"])?;
        let wid_trimmed = wid.trim();
        let hex_wid = decimal_wid_to_hex(wid_trimmed).unwrap_or_else(|| wid_trimmed.to_string());
        let target_num = u64::from_str_radix(hex_wid.trim_start_matches("0x"), 16).ok();
        self.run_cmd("wmctrl", &["-ic", &hex_wid])?;
        let remaining = self.run_cmd("wmctrl", &["-l"]).unwrap_or_default();
        let still_present = remaining.lines().any(|line| {
            line.split_whitespace()
                .next()
                .and_then(|tok| u64::from_str_radix(tok.trim_start_matches("0x"), 16).ok())
                .zip(target_num)
                .is_some_and(|(a, b)| a == b)
        });
        if still_present {
            return Err(PicoError::Platform(
                "X11 postcondition failed: window remained listed in wmctrl -l after close".into(),
            ));
        }
        Ok(())
    }

    fn scroll_active_surface(&self, delta_lines: i32) -> Result<()> {
        self.require_x11("scroll_active_surface")?;
        let button = if delta_lines >= 0 { "5" } else { "4" };
        let count = delta_lines.abs().clamp(1, 25).to_string();
        self.run_cmd("xdotool", &["click", "--repeat", &count, button])?;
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
        self.run_cmd("xdotool", &["key", "--clearmodifiers", key])?;
        Ok(())
    }

    fn search_in_active_page(&self, query: &str) -> Result<PageSearchResult> {
        self.require_x11("search_in_active_page")?;
        let (info, _) = self.inspect_focused_with_probe()?;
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
        self.run_cmd(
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
    use std::collections::VecDeque;
    use std::sync::Mutex;

    struct ScriptedRunner {
        responses: Mutex<VecDeque<(&'static str, Result<String>)>>,
    }

    impl ScriptedRunner {
        fn new(items: Vec<(&'static str, Result<String>)>) -> Arc<Self> {
            Arc::new(Self {
                responses: Mutex::new(VecDeque::from(items)),
            })
        }
    }

    impl LinuxCommandRunner for ScriptedRunner {
        fn run(&self, program: &str, args: &[&str]) -> Result<String> {
            let mut q = self.responses.lock().unwrap();
            let full = format!("{} {}", program, args.join(" "));
            if let Some((expected_prefix, resp)) = q.pop_front() {
                assert!(
                    full.contains(expected_prefix),
                    "unexpected command '{full}', expected fragment '{expected_prefix}'"
                );
                return resp;
            }
            Err(PicoError::Platform(format!(
                "no scripted response left for '{full}'"
            )))
        }
    }

    #[test]
    fn wayland_and_headless_fail_honestly_without_faking_injection() {
        let no_portal_runner = ScriptedRunner::new(vec![
            (
                "org.freedesktop.portal.RemoteDesktop",
                Err(PicoError::Platform("ServiceUnknown".into())),
            ),
            (
                "org.freedesktop.portal.GlobalShortcuts",
                Err(PicoError::Platform("ServiceUnknown".into())),
            ),
        ]);
        let wayland = LinuxAutomationBackend::with_runner(DisplayServer::Wayland, no_portal_runner);
        assert_eq!(wayland.backend_name(), "linux-wayland");
        let err = wayland.type_text_verified("hello").unwrap_err();
        assert!(err.to_string().contains("Wayland"));
        assert!(wayland.focus_window("0x123").is_err());

        let headless = LinuxAutomationBackend::with_display_server(DisplayServer::Headless);
        assert_eq!(headless.backend_name(), "linux-headless");
        assert!(headless.list_windows().is_err());
        assert!(headless.extract_active_page_content().is_err());
    }

    #[test]
    fn atspi_inspects_editable_control_and_verifies_text_readback() {
        let bus_addr = "('unix:path=/tmp/atspi-bus',)";
        let runner = ScriptedRunner::new(vec![
            ("xdotool getactivewindow", Ok("1048577\n".into())),
            ("xdotool getwindowname", Ok("Notes\n".into())),
            ("xdotool getwindowpid", Ok("0\n".into())),
            ("org.a11y.Bus.GetAddress", Ok(bus_addr.into())),
            (
                "org.a11y.atspi.Accessible.GetChildren",
                Ok("([('1.42', '/org/a11y/atspi/accessible/1')],)".into()),
            ),
            // BFS node 1: focused text control!
            (
                "org.a11y.atspi.Accessible.GetState",
                Ok("([4096, 0],)".into()),
            ),
            (
                "org.a11y.atspi.Accessible.GetRoleName",
                Ok("('text',)".into()),
            ),
            (
                "org.a11y.atspi.Accessible.GetInterfaces",
                Ok("(['org.a11y.atspi.Text', 'org.a11y.atspi.EditableText'],)".into()),
            ),
            (
                "org.a11y.atspi.Accessible.GetState",
                Ok("([4224, 0],)".into()),
            ),
            ("org.a11y.atspi.Text.GetText", Ok("('initial ',)".into())),
            // typing
            ("xdotool type", Ok(String::new())),
            // readback after typing
            (
                "org.a11y.atspi.Text.GetText",
                Ok("('initial hello pico',)".into()),
            ),
        ]);

        let backend = LinuxAutomationBackend::with_runner(DisplayServer::X11, runner);
        let res = backend.type_text_verified("hello pico").unwrap();
        assert!(res.verified);
        assert_eq!(res.method, "x11_xdotool_type");
    }

    #[test]
    fn atspi_refuses_non_editable_button_focus() {
        let runner = ScriptedRunner::new(vec![
            ("xdotool getactivewindow", Ok("1048578\n".into())),
            ("xdotool getwindowname", Ok("Dialog\n".into())),
            ("xdotool getwindowpid", Ok("0\n".into())),
            (
                "org.a11y.Bus.GetAddress",
                Ok("('unix:path=/tmp/atspi-bus',)".into()),
            ),
            (
                "org.a11y.atspi.Accessible.GetChildren",
                Ok("([('1.43', '/org/a11y/atspi/accessible/2')],)".into()),
            ),
            (
                "org.a11y.atspi.Accessible.GetState",
                Ok("([4096, 0],)".into()),
            ),
            (
                "org.a11y.atspi.Accessible.GetRoleName",
                Ok("('push button',)".into()),
            ),
            (
                "org.a11y.atspi.Accessible.GetInterfaces",
                Ok("(['org.a11y.atspi.Action'],)".into()),
            ),
            (
                "org.a11y.atspi.Accessible.GetState",
                Ok("([4096, 0],)".into()),
            ),
        ]);

        let backend = LinuxAutomationBackend::with_runner(DisplayServer::X11, runner);
        let err = backend.type_text_verified("should fail").unwrap_err();
        assert!(err.to_string().contains("not editable"));
    }

    #[test]
    fn x11_window_postconditions_check_net_wm_state_and_closure() {
        let runner = ScriptedRunner::new(vec![
            // maximize success
            ("xdotool getactivewindow", Ok("2097152\n".into())),
            ("wmctrl -ir 0x00200000 -b add,maximized_vert,maximized_horz", Ok(String::new())),
            (
                "xprop -id 0x00200000 _NET_WM_STATE",
                Ok("_NET_WM_STATE(ATOM) = _NET_WM_STATE_MAXIMIZED_VERT, _NET_WM_STATE_MAXIMIZED_HORZ\n".into()),
            ),
            // restore failure when atom remains maximized
            ("xdotool getactivewindow", Ok("2097152\n".into())),
            ("wmctrl -ir 0x00200000 -b remove,maximized_vert,maximized_horz,hidden", Ok(String::new())),
            (
                "xprop -id 0x00200000 _NET_WM_STATE",
                Ok("_NET_WM_STATE(ATOM) = _NET_WM_STATE_MAXIMIZED_VERT\n".into()),
            ),
            // close succeeds when window absent from wmctrl -l
            ("xdotool getactivewindow", Ok("2097152\n".into())),
            ("wmctrl -ic 0x00200000", Ok(String::new())),
            ("wmctrl -l", Ok("0x00300000  0 host Terminal\n".into())),
        ]);

        let backend = LinuxAutomationBackend::with_runner(DisplayServer::X11, runner);
        assert!(backend.maximize_active_window().is_ok());
        assert!(backend.restore_active_window().is_err());
        assert!(backend.close_active_window().is_ok());
    }

    #[test]
    fn wayland_xdg_portal_probing_and_session_creation_work_when_available() {
        let runner = ScriptedRunner::new(vec![
            (
                "org.freedesktop.portal.RemoteDesktop",
                Ok("(<uint32 2>,)".into()),
            ),
            (
                "org.freedesktop.portal.GlobalShortcuts",
                Ok("(<uint32 1>,)".into()),
            ),
            (
                "org.freedesktop.portal.RemoteDesktop.CreateSession",
                Ok(
                    "(objectpath '/org/freedesktop/portal/desktop/request/1_1/pico_req_s1',)"
                        .into(),
                ),
            ),
        ]);
        let wayland = LinuxAutomationBackend::with_runner(DisplayServer::Wayland, runner);
        let caps = wayland.probe_wayland_portals();
        assert!(caps.remote_desktop_available);
        assert_eq!(caps.remote_desktop_version, Some(2));
        assert!(caps.global_shortcuts_available);
        let handle = wayland.start_wayland_remote_desktop_session("s1").unwrap();
        assert!(handle.contains("pico_req_s1"));
    }

    #[test]
    fn atspi_focused_first_traversal_handles_deep_trees_and_cycles() {
        // Tree has 30+ nodes and a back-edge cycle from node 2 -> node 1, while
        // the active branch (STATE_ACTIVE = 1<<1 = 2) leads directly to node 32 (STATE_FOCUSED = 4096).
        struct TreeRunner {
            calls: Mutex<usize>,
        }
        impl LinuxCommandRunner for TreeRunner {
            fn run(&self, _program: &str, args: &[&str]) -> Result<String> {
                *self.calls.lock().unwrap() += 1;
                let joined = args.join(" ");
                if joined.contains("getactivewindow") {
                    return Ok("1048590\n".into());
                }
                if joined.contains("getwindowname") {
                    return Ok("Browser\n".into());
                }
                if joined.contains("getwindowpid") {
                    return Ok("0\n".into());
                }
                if joined.contains("org.a11y.Bus.GetAddress") {
                    return Ok("('unix:path=/tmp/atspi-bus',)".into());
                }
                if joined.contains("org.a11y.atspi.Accessible.GetChildren") {
                    if joined.contains("/accessible/root") {
                        return Ok("([('1.50', '/node/0')],)".into());
                    }
                    if joined.contains("/node/0") {
                        // Child 1 is an inactive toolbar with 30 siblings; Child 2 is active window!
                        return Ok(
                            "([('1.50', '/node/inactive'), ('1.50', '/node/active')],)".into()
                        );
                    }
                    if joined.contains("/node/active") {
                        // Contains cycle back to /node/0 plus deep focused editor chain
                        return Ok("([('1.50', '/node/0'), ('1.50', '/node/deep/1')],)".into());
                    }
                    if let Some(pos) = joined.find("/node/deep/") {
                        let rest = &joined[pos + "/node/deep/".len()..];
                        let depth: usize = rest
                            .split_whitespace()
                            .next()
                            .unwrap_or("0")
                            .parse()
                            .unwrap_or(0);
                        if depth < 28 {
                            return Ok(format!("([('1.50', '/node/deep/{}')],)", depth + 1));
                        }
                    }
                    return Ok("([],)".into());
                }
                if joined.contains("org.a11y.atspi.Accessible.GetState") {
                    if joined.contains("/node/active") {
                        return Ok("([2, 0],)".into()); // STATE_ACTIVE
                    }
                    if joined.contains("/node/deep/28") {
                        return Ok("([4224, 0],)".into()); // STATE_FOCUSED | STATE_EDITABLE
                    }
                    if joined.contains("/node/deep/") {
                        return Ok("([2, 0],)".into()); // STATE_ACTIVE container chain
                    }
                    return Ok("([0, 0],)".into());
                }
                if joined.contains("GetRoleName") {
                    return Ok("('entry',)".into());
                }
                if joined.contains("GetInterfaces") {
                    return Ok("(['org.a11y.atspi.Text', 'org.a11y.atspi.EditableText'],)".into());
                }
                if joined.contains("Text.GetText") {
                    return Ok("('search query',)".into());
                }
                Ok(String::new())
            }
        }

        let backend = LinuxAutomationBackend::with_runner(
            DisplayServer::X11,
            Arc::new(TreeRunner {
                calls: Mutex::new(0),
            }),
        );
        let info = backend.inspect_focused_control().unwrap();
        assert!(info.is_editable);
        assert!(info.supports_text_readback);
        assert_eq!(info.control_role, "entry");
    }

    #[test]
    fn wayland_remote_desktop_full_lifecycle_and_denial_paths() {
        let ok_runner = ScriptedRunner::new(vec![
            (
                "RemoteDesktop.CreateSession",
                Ok("(objectpath '/org/freedesktop/portal/desktop/request/1_1/pico_req_s2',)".into()),
            ),
            (
                "monitor --session --dest org.freedesktop.portal.Desktop --object-path /org/freedesktop/portal/desktop/request/1_1/pico_req_s2",
                Ok("org.freedesktop.portal.Request.Response (uint32 0, {'session_handle': <'/org/freedesktop/portal/desktop/session/1_1/s2'>})".into()),
            ),
            (
                "RemoteDesktop.SelectDevices",
                Ok("(objectpath '/org/freedesktop/portal/desktop/request/1_1/pico_sel_s2',)".into()),
            ),
            (
                "monitor --session --dest org.freedesktop.portal.Desktop --object-path /org/freedesktop/portal/desktop/request/1_1/pico_sel_s2",
                Ok("org.freedesktop.portal.Request.Response (uint32 0, {})".into()),
            ),
            (
                "RemoteDesktop.Start",
                Ok("(objectpath '/org/freedesktop/portal/desktop/request/1_1/pico_start_s2',)".into()),
            ),
            (
                "monitor --session --dest org.freedesktop.portal.Desktop --object-path /org/freedesktop/portal/desktop/request/1_1/pico_start_s2",
                Ok("org.freedesktop.portal.Request.Response (uint32 0, {'devices': <uint32 1>})".into()),
            ),
            (
                "RemoteDesktop.NotifyKeyboardKeycode",
                Ok(String::new()),
            ),
            (
                "RemoteDesktop.NotifyKeyboardKeysym",
                Ok(String::new()),
            ),
        ]);
        let wayland = LinuxAutomationBackend::with_runner(DisplayServer::Wayland, ok_runner);
        let session = wayland
            .authorize_wayland_remote_desktop_session("s2")
            .unwrap();
        assert_eq!(
            session.session_handle,
            "/org/freedesktop/portal/desktop/session/1_1/s2"
        );
        assert_eq!(session.authorized_devices, 1);
        wayland
            .notify_wayland_keyboard_keycode(&session, 30, true)
            .unwrap();
        wayland
            .notify_wayland_keyboard_keysym(&session, 0x0061, true)
            .unwrap();

        // User cancelled portal prompt (response=1) -> structured PermissionDenied error.
        let denied_runner = ScriptedRunner::new(vec![
            (
                "RemoteDesktop.CreateSession",
                Ok(
                    "(objectpath '/org/freedesktop/portal/desktop/request/1_1/pico_req_deny',)"
                        .into(),
                ),
            ),
            (
                "monitor",
                Ok("org.freedesktop.portal.Request.Response (uint32 1, {})".into()),
            ),
        ]);
        let wayland_denied =
            LinuxAutomationBackend::with_runner(DisplayServer::Wayland, denied_runner);
        let err = wayland_denied
            .authorize_wayland_remote_desktop_session("deny")
            .unwrap_err();
        assert!(matches!(err, PicoError::Security(_)));
        assert!(err.to_string().contains("PermissionDenied"));
    }
}
