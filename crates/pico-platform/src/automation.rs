use pico_core::error::Result;
use serde::{Deserialize, Serialize};

/// Focused UI control metadata discovered through native accessibility APIs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusedControlInfo {
    pub app_name: String,
    pub window_title: String,
    pub control_role: String,
    pub is_editable: bool,
    pub supports_text_readback: bool,
    pub cursor_offset: Option<usize>,
    pub selection_len: Option<usize>,
}

/// Discovered top-level application window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowDescriptor {
    pub window_id: String,
    pub pid: u32,
    pub process_name: String,
    pub title: String,
    pub is_active: bool,
    pub is_minimized: bool,
    pub is_maximized: bool,
}

/// Result of resolving a window target query (e.g. `"firefox"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowMatchResolution {
    Unique(WindowDescriptor),
    Ambiguous(Vec<WindowDescriptor>),
    NotFound,
}

/// Verified text insertion result with pre/post clipboard and readback status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypingResult {
    pub method: String,
    pub chars_requested: usize,
    pub verified: bool,
    pub clipboard_preserved: bool,
    pub target_app: String,
}

/// Result of in-page search on the active browser/document window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageSearchResult {
    pub query: String,
    pub target_app: String,
    pub dispatched: bool,
}

/// Extracted page content for summarization (never fabricated).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageContentResult {
    pub target_app: String,
    pub window_title: String,
    pub content: String,
    pub source: String,
}

/// Desktop notification payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopNotification {
    pub title: String,
    pub body: String,
    pub app_name: String,
}

/// Global shortcut specification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalShortcut {
    pub id: String,
    pub modifiers: Vec<String>,
    pub key: String,
}

/// Detected background service/lifecycle manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceManagerKind {
    SystemdUser,
    NonSystemdDesktopAutostart,
    WindowsTaskScheduler,
}

/// Cross-platform contract implemented by `pico-platform-windows` and `pico-platform-linux`.
pub trait DesktopAutomationBackend: Send + Sync {
    fn backend_name(&self) -> &'static str;

    fn inspect_focused_control(&self) -> Result<FocusedControlInfo>;

    fn type_text_verified(&self, text: &str) -> Result<TypingResult>;

    fn list_windows(&self) -> Result<Vec<WindowDescriptor>>;

    fn resolve_window(&self, query: &str) -> Result<WindowMatchResolution> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Ok(WindowMatchResolution::NotFound);
        }
        let matches: Vec<WindowDescriptor> = self
            .list_windows()?
            .into_iter()
            .filter(|w| {
                w.process_name.to_lowercase().contains(&q) || w.title.to_lowercase().contains(&q)
            })
            .collect();
        match matches.len() {
            0 => Ok(WindowMatchResolution::NotFound),
            1 => Ok(WindowMatchResolution::Unique(
                matches.into_iter().next().unwrap(),
            )),
            _ => Ok(WindowMatchResolution::Ambiguous(matches)),
        }
    }

    fn focus_window(&self, window_id: &str) -> Result<WindowDescriptor>;

    fn minimize_active_window(&self) -> Result<()>;

    fn maximize_active_window(&self) -> Result<()>;

    fn restore_active_window(&self) -> Result<()>;

    fn close_active_window(&self) -> Result<()>;

    fn scroll_active_surface(&self, delta_lines: i32) -> Result<()>;

    fn send_edit_shortcut(&self, action: &str) -> Result<()>;

    fn search_in_active_page(&self, query: &str) -> Result<PageSearchResult>;

    fn extract_active_page_content(&self) -> Result<PageContentResult>;

    fn send_notification(&self, notification: &DesktopNotification) -> Result<()>;

    fn detect_service_manager(&self) -> ServiceManagerKind;
}
