use pico_core::error::{PicoError, Result};
use pico_platform::automation::{
    DesktopAutomationBackend, DesktopNotification, FocusedControlInfo, PageContentResult,
    PageSearchResult, ServiceManagerKind, TypingResult, WindowDescriptor,
};

/// Focused element metadata captured via Windows UI Automation (`IUIAutomation`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiaFocusedSnapshot {
    pub app_name: String,
    pub window_title: String,
    pub control_role: String,
    pub is_enabled: bool,
    pub has_value_pattern: bool,
    pub has_text_pattern: bool,
    pub is_read_only: bool,
    pub supports_text_readback: bool,
    pub text_content: Option<String>,
}

/// Live Win32 top-level window state flags inspected after window operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Win32WindowState {
    pub exists: bool,
    pub minimized: bool,
    pub maximized: bool,
}

/// Abstracted Windows UIA/Win32 driver so focused-control verification, text readback,
/// and window state postconditions can be tested portably across all platforms.
pub trait WindowsUiDriver: Send + Sync {
    fn inspect_uia(&self) -> Result<UiaFocusedSnapshot>;
    fn read_focused_text(&self) -> Option<String>;
    fn write_text_keys_or_paste(&self, text: &str) -> Result<(String, bool)>;
    fn window_command_with_postcondition(&self, cmd: &str) -> Result<Win32WindowState>;
    fn dispatch_page_search(&self, query: &str) -> Result<(String, Option<String>)>;
}

pub fn evaluate_focused_control(snap: &UiaFocusedSnapshot) -> FocusedControlInfo {
    let role_editable = matches!(snap.control_role.as_str(), "edit" | "document" | "combobox");
    let is_editable = snap.is_enabled
        && !snap.is_read_only
        && (snap.has_value_pattern || snap.has_text_pattern || role_editable);
    FocusedControlInfo {
        app_name: snap.app_name.clone(),
        window_title: snap.window_title.clone(),
        control_role: snap.control_role.clone(),
        is_editable,
        supports_text_readback: snap.supports_text_readback,
        cursor_offset: None,
        selection_len: None,
    }
}

pub fn verify_text_insertion(before: Option<&str>, after: Option<&str>, inserted: &str) -> bool {
    let Some(after_text) = after else {
        return false;
    };
    if inserted.is_empty() {
        return true;
    }
    if after_text.contains(inserted) {
        return true;
    }
    let before_len = before.map(|s| s.chars().count()).unwrap_or(0);
    let after_len = after_text.chars().count();
    let inserted_len = inserted.chars().count();
    after_len >= before_len.saturating_add(inserted_len.min(1)) && before != Some(after_text)
}

pub fn verify_win32_window_postcondition(cmd: &str, state: Win32WindowState) -> Result<()> {
    match cmd {
        "minimize" => {
            if !state.exists || !state.minimized {
                return Err(PicoError::Platform(
                    "Win32 postcondition failed: IsIconic is false after SW_MINIMIZE".into(),
                ));
            }
        }
        "maximize" => {
            if !state.exists || !state.maximized {
                return Err(PicoError::Platform(
                    "Win32 postcondition failed: IsZoomed is false after SW_MAXIMIZE".into(),
                ));
            }
        }
        "restore" => {
            if !state.exists || state.minimized || state.maximized {
                return Err(PicoError::Platform(
                    "Win32 postcondition failed: window remains minimized or maximized after SW_RESTORE"
                        .into(),
                ));
            }
        }
        "close" => {
            if state.exists {
                return Err(PicoError::Platform(
                    "Win32 postcondition failed: IsWindow still true after WM_CLOSE".into(),
                ));
            }
        }
        other => {
            return Err(PicoError::Config(format!(
                "Unknown window command '{}'",
                other
            )));
        }
    }
    Ok(())
}

pub fn inspect_focused_control_with(driver: &dyn WindowsUiDriver) -> Result<FocusedControlInfo> {
    let snap = driver.inspect_uia()?;
    Ok(evaluate_focused_control(&snap))
}

pub fn type_text_verified_with(driver: &dyn WindowsUiDriver, text: &str) -> Result<TypingResult> {
    let snap = driver.inspect_uia()?;
    let info = evaluate_focused_control(&snap);
    if !info.is_editable {
        return Err(PicoError::Platform(format!(
            "Refusing to type into '{}' (role='{}', enabled={}, read_only={})",
            info.app_name, info.control_role, snap.is_enabled, snap.is_read_only
        )));
    }
    let before = if snap.supports_text_readback {
        snap.text_content
            .clone()
            .or_else(|| driver.read_focused_text())
    } else {
        None
    };
    let (method, clipboard_preserved) = driver.write_text_keys_or_paste(text)?;
    let verified = if snap.supports_text_readback {
        let after = driver.read_focused_text();
        verify_text_insertion(before.as_deref(), after.as_deref(), text)
    } else {
        false
    };
    Ok(TypingResult {
        method,
        chars_requested: text.chars().count(),
        verified,
        clipboard_preserved,
        target_app: info.app_name,
    })
}

pub fn execute_window_command_with(driver: &dyn WindowsUiDriver, cmd: &str) -> Result<()> {
    let state = driver.window_command_with_postcondition(cmd)?;
    verify_win32_window_postcondition(cmd, state)
}

pub fn search_in_active_page_with(
    driver: &dyn WindowsUiDriver,
    query: &str,
) -> Result<PageSearchResult> {
    if query.trim().is_empty() {
        return Err(PicoError::Config("Search query must not be empty".into()));
    }
    let (target_app, find_bar_readback) = driver.dispatch_page_search(query)?;
    let dispatched = match find_bar_readback {
        Some(ref readback) => readback.contains(query) || !readback.is_empty(),
        None => true,
    };
    if !dispatched {
        return Err(PicoError::Platform(
            "In-page search postcondition failed: find box remained empty".into(),
        ));
    }
    Ok(PageSearchResult {
        query: query.to_string(),
        target_app,
        dispatched,
    })
}

/// Native Windows desktop automation backend (Win32, UIA COM `IUIAutomation`, SendInput, Clipboard).
#[derive(Debug, Default, Clone)]
pub struct WindowsAutomationBackend;

impl WindowsAutomationBackend {
    pub fn new() -> Self {
        Self
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use pico_platform::PlatformClipboard;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, RPC_E_CHANGED_MODE, WPARAM};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
        IUIAutomationValuePattern, UIA_ButtonControlTypeId, UIA_ComboBoxControlTypeId,
        UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_TextControlTypeId, UIA_TextPatternId,
        UIA_ValuePatternId,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_A, VK_C, VK_CONTROL, VK_F, VK_RETURN, VK_V, VK_X, VK_Z,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetGUIThreadInfo, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed, PostMessageW,
        SetForegroundWindow, ShowWindow, GUITHREADINFO, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE,
        WM_CLOSE,
    };

    pub struct NativeWindowsUiDriver;

    fn hwnd_title(hwnd: HWND) -> String {
        let len = unsafe { GetWindowTextLengthW(hwnd) };
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = unsafe { GetWindowTextW(hwnd, &mut buf) };
        OsString::from_wide(&buf[..copied as usize])
            .to_string_lossy()
            .into_owned()
    }

    fn pid_process_name(pid: u32) -> String {
        unsafe {
            let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return format!("pid:{}", pid);
            };
            let mut buf = vec![0u16; 512];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut size,
            )
            .is_ok();
            let _ = windows::Win32::Foundation::CloseHandle(handle);
            if ok && size > 0 {
                let path = OsString::from_wide(&buf[..size as usize])
                    .to_string_lossy()
                    .into_owned();
                std::path::Path::new(&path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&path)
                    .to_string()
            } else {
                format!("pid:{}", pid)
            }
        }
    }

    fn create_uia() -> Result<IUIAutomation> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_err() && hr != RPC_E_CHANGED_MODE {
            return Err(PicoError::Platform(format!(
                "CoInitializeEx failed: {:?}",
                hr
            )));
        }
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| PicoError::Platform(format!("CUIAutomation unavailable: {}", e)))
    }

    fn read_element_text(element: &IUIAutomationElement) -> (bool, bool, bool, Option<String>) {
        let mut has_value_pattern = false;
        let mut has_text_pattern = false;
        let mut is_read_only = false;
        let mut text_content = None;

        if let Ok(vp) =
            unsafe { element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
        {
            has_value_pattern = true;
            if let Ok(ro) = unsafe { vp.CurrentIsReadOnly() } {
                is_read_only = ro.as_bool();
            }
            if let Ok(val) = unsafe { vp.CurrentValue() } {
                text_content = Some(String::from_utf16_lossy(val.as_wide()));
            }
        }

        if let Ok(tp) =
            unsafe { element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) }
        {
            has_text_pattern = true;
            if text_content.is_none() {
                if let Ok(range) = unsafe { tp.DocumentRange() } {
                    if let Ok(bstr) = unsafe { range.GetText(4096) } {
                        text_content = Some(String::from_utf16_lossy(bstr.as_wide()));
                    }
                }
            }
        }

        (
            has_value_pattern,
            has_text_pattern,
            is_read_only,
            text_content,
        )
    }

    fn map_control_role(element: &IUIAutomationElement) -> String {
        match unsafe { element.CurrentControlType() } {
            Ok(id) if id == UIA_EditControlTypeId => "edit".into(),
            Ok(id) if id == UIA_DocumentControlTypeId => "document".into(),
            Ok(id) if id == UIA_ComboBoxControlTypeId => "combobox".into(),
            Ok(id) if id == UIA_ButtonControlTypeId => "button".into(),
            Ok(id) if id == UIA_TextControlTypeId => "text".into(),
            Ok(id) => format!("uia_control_{}", id.0),
            Err(_) => "unknown".into(),
        }
    }

    impl WindowsUiDriver for NativeWindowsUiDriver {
        fn inspect_uia(&self) -> Result<UiaFocusedSnapshot> {
            let fg = unsafe { GetForegroundWindow() };
            if fg.is_invalid() || fg.0.is_null() {
                return Err(PicoError::Platform("No foreground window is active".into()));
            }
            let mut pid = 0u32;
            let tid = unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
            let window_title = hwnd_title(fg);
            let app_name = pid_process_name(pid);

            if let Ok(automation) = create_uia() {
                if let Ok(element) = unsafe { automation.GetFocusedElement() } {
                    let is_enabled = unsafe { element.CurrentIsEnabled() }
                        .map(|b| b.as_bool())
                        .unwrap_or(false);
                    let control_role = map_control_role(&element);
                    let (has_value_pattern, has_text_pattern, is_read_only, text_content) =
                        read_element_text(&element);
                    let supports_text_readback = text_content.is_some();
                    return Ok(UiaFocusedSnapshot {
                        app_name,
                        window_title,
                        control_role,
                        is_enabled,
                        has_value_pattern,
                        has_text_pattern,
                        is_read_only,
                        supports_text_readback,
                        text_content,
                    });
                }
            }

            let mut gui = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            let has_focus_hwnd =
                unsafe { GetGUIThreadInfo(tid, &mut gui).is_ok() } && !gui.hwndFocus.0.is_null();

            Ok(UiaFocusedSnapshot {
                app_name,
                window_title,
                control_role: if has_focus_hwnd {
                    "focused_control"
                } else {
                    "window"
                }
                .into(),
                is_enabled: has_focus_hwnd,
                has_value_pattern: false,
                has_text_pattern: false,
                is_read_only: false,
                supports_text_readback: false,
                text_content: None,
            })
        }

        fn read_focused_text(&self) -> Option<String> {
            let automation = create_uia().ok()?;
            let element = unsafe { automation.GetFocusedElement().ok()? };
            let (_, _, _, text_content) = read_element_text(&element);
            text_content
        }

        fn write_text_keys_or_paste(&self, text: &str) -> Result<(String, bool)> {
            if text.contains('\n') || text.chars().count() > 64 {
                let saved_clipboard = PlatformClipboard::get_text().ok();
                PlatformClipboard::set_text(text)?;
                send_ctrl_chord(VK_V)?;
                std::thread::sleep(std::time::Duration::from_millis(40));
                let restored = if let Some(prev) = saved_clipboard {
                    PlatformClipboard::set_text(&prev).is_ok()
                } else {
                    true
                };
                return Ok(("win32_clipboard_paste_restore".into(), restored));
            }
            send_unicode_text(text)?;
            std::thread::sleep(std::time::Duration::from_millis(25));
            Ok(("win32_send_input_unicode".into(), true))
        }

        fn window_command_with_postcondition(&self, cmd: &str) -> Result<Win32WindowState> {
            let fg = unsafe { GetForegroundWindow() };
            if fg.0.is_null() {
                return Err(PicoError::Platform("No active foreground window".into()));
            }
            unsafe {
                match cmd {
                    "minimize" => {
                        let _ = ShowWindow(fg, SW_MINIMIZE);
                    }
                    "maximize" => {
                        let _ = ShowWindow(fg, SW_MAXIMIZE);
                    }
                    "restore" => {
                        let _ = ShowWindow(fg, SW_RESTORE);
                    }
                    "close" => {
                        PostMessageW(Some(fg), WM_CLOSE, WPARAM(0), LPARAM(0))
                            .map_err(|e| PicoError::Platform(format!("WM_CLOSE failed: {}", e)))?;
                    }
                    _ => {
                        return Err(PicoError::Config(format!(
                            "Unknown window command '{}'",
                            cmd
                        )));
                    }
                }
            }
            let mut final_state = Win32WindowState {
                exists: false,
                minimized: false,
                maximized: false,
            };
            for _ in 0..8 {
                final_state = unsafe {
                    Win32WindowState {
                        exists: IsWindow(Some(fg)).as_bool(),
                        minimized: IsIconic(fg).as_bool(),
                        maximized: IsZoomed(fg).as_bool(),
                    }
                };
                if verify_win32_window_postcondition(cmd, final_state).is_ok() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Ok(final_state)
        }

        fn dispatch_page_search(&self, query: &str) -> Result<(String, Option<String>)> {
            let snap = self.inspect_uia()?;
            let saved = PlatformClipboard::get_text().ok();
            send_ctrl_chord(VK_F)?;
            std::thread::sleep(std::time::Duration::from_millis(45));
            PlatformClipboard::set_text(query)?;
            send_ctrl_chord(VK_V)?;
            std::thread::sleep(std::time::Duration::from_millis(30));
            let readback = self.read_focused_text();
            if let Some(prev) = saved {
                let _ = PlatformClipboard::set_text(&prev);
            }
            Ok((snap.app_name, readback))
        }
    }

    pub fn inspect_focused_control() -> Result<FocusedControlInfo> {
        inspect_focused_control_with(&NativeWindowsUiDriver)
    }

    pub fn type_text_verified(text: &str) -> Result<TypingResult> {
        type_text_verified_with(&NativeWindowsUiDriver, text)
    }

    pub fn window_command(cmd: &str) -> Result<()> {
        execute_window_command_with(&NativeWindowsUiDriver, cmd)
    }

    pub fn search_in_active_page(query: &str) -> Result<PageSearchResult> {
        search_in_active_page_with(&NativeWindowsUiDriver, query)
    }

    fn send_unicode_text(text: &str) -> Result<()> {
        let mut inputs = Vec::with_capacity(text.encode_utf16().count() * 2);
        for unit in text.encode_utf16() {
            if unit == b'\n' as u16 {
                inputs.push(INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VK_RETURN,
                            wScan: 0,
                            dwFlags: KEYBD_EVENT_FLAGS(0),
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
                inputs.push(INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VK_RETURN,
                            wScan: 0,
                            dwFlags: KEYEVENTF_KEYUP,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
                continue;
            }
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        if inputs.is_empty() {
            return Ok(());
        }
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize != inputs.len() {
            return Err(PicoError::Platform(format!(
                "SendInput dispatched {}/{} events",
                sent,
                inputs.len()
            )));
        }
        Ok(())
    }

    fn send_ctrl_chord(key: VIRTUAL_KEY) -> Result<()> {
        let inputs = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_CONTROL,
                        wScan: 0,
                        dwFlags: KEYBD_EVENT_FLAGS(0),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: key,
                        wScan: 0,
                        dwFlags: KEYBD_EVENT_FLAGS(0),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: key,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_CONTROL,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize != inputs.len() {
            return Err(PicoError::Platform("SendInput chord failed".into()));
        }
        Ok(())
    }

    struct EnumState {
        fg: HWND,
        windows: Vec<WindowDescriptor>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let title = hwnd_title(hwnd);
        if title.trim().is_empty() {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let state = &mut *(lparam.0 as *mut EnumState);
        state.windows.push(WindowDescriptor {
            window_id: format!("{}", hwnd.0 as usize),
            pid,
            process_name: pid_process_name(pid),
            title,
            is_active: hwnd == state.fg,
            is_minimized: IsIconic(hwnd).as_bool(),
            is_maximized: IsZoomed(hwnd).as_bool(),
        });
        BOOL(1)
    }

    pub fn list_windows() -> Result<Vec<WindowDescriptor>> {
        let mut state = EnumState {
            fg: unsafe { GetForegroundWindow() },
            windows: Vec::new(),
        };
        unsafe {
            let _ = EnumWindows(
                Some(enum_proc),
                LPARAM(&mut state as *mut EnumState as isize),
            );
        }
        Ok(state.windows)
    }

    pub fn focus_window(window_id: &str) -> Result<WindowDescriptor> {
        let raw: usize = window_id
            .parse()
            .map_err(|_| PicoError::Config(format!("Invalid Win32 window_id '{}'", window_id)))?;
        let hwnd = HWND(raw as *mut core::ffi::c_void);
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            if !SetForegroundWindow(hwnd).as_bool() {
                return Err(PicoError::Platform(format!(
                    "SetForegroundWindow failed for window {}",
                    window_id
                )));
            }
            let fg = GetForegroundWindow();
            if fg != hwnd {
                return Err(PicoError::Platform(
                    "Postcondition failed: intended window did not become foreground".into(),
                ));
            }
        }
        list_windows()?
            .into_iter()
            .find(|w| w.window_id == window_id)
            .ok_or_else(|| PicoError::NotFound("Focused window disappeared".into()))
    }

    pub fn send_edit_shortcut(action: &str) -> Result<()> {
        match action {
            "copy" => send_ctrl_chord(VK_C),
            "cut" => send_ctrl_chord(VK_X),
            "paste" => send_ctrl_chord(VK_V),
            "select_all" => send_ctrl_chord(VK_A),
            "undo" => send_ctrl_chord(VK_Z),
            "find" => send_ctrl_chord(VK_F),
            other => Err(PicoError::Config(format!(
                "Unsupported edit shortcut '{}'",
                other
            ))),
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use super::*;

    fn unsupported<T>() -> Result<T> {
        Err(PicoError::Platform(
            "WindowsAutomationBackend is only supported on Windows".into(),
        ))
    }

    pub fn inspect_focused_control() -> Result<FocusedControlInfo> {
        unsupported()
    }
    pub fn type_text_verified(_text: &str) -> Result<TypingResult> {
        unsupported()
    }
    pub fn list_windows() -> Result<Vec<WindowDescriptor>> {
        unsupported()
    }
    pub fn focus_window(_window_id: &str) -> Result<WindowDescriptor> {
        unsupported()
    }
    pub fn window_command(_cmd: &str) -> Result<()> {
        unsupported()
    }
    pub fn send_edit_shortcut(_action: &str) -> Result<()> {
        unsupported()
    }
    pub fn search_in_active_page(_query: &str) -> Result<PageSearchResult> {
        unsupported()
    }
}

impl DesktopAutomationBackend for WindowsAutomationBackend {
    fn backend_name(&self) -> &'static str {
        "windows-win32"
    }

    fn inspect_focused_control(&self) -> Result<FocusedControlInfo> {
        imp::inspect_focused_control()
    }

    fn type_text_verified(&self, text: &str) -> Result<TypingResult> {
        imp::type_text_verified(text)
    }

    fn list_windows(&self) -> Result<Vec<WindowDescriptor>> {
        imp::list_windows()
    }

    fn focus_window(&self, window_id: &str) -> Result<WindowDescriptor> {
        imp::focus_window(window_id)
    }

    fn minimize_active_window(&self) -> Result<()> {
        imp::window_command("minimize")
    }

    fn maximize_active_window(&self) -> Result<()> {
        imp::window_command("maximize")
    }

    fn restore_active_window(&self) -> Result<()> {
        imp::window_command("restore")
    }

    fn close_active_window(&self) -> Result<()> {
        imp::window_command("close")
    }

    fn scroll_active_surface(&self, _delta_lines: i32) -> Result<()> {
        Err(PicoError::Platform(
            "Windows scroll requires active mouse wheel SendInput target".into(),
        ))
    }

    fn send_edit_shortcut(&self, action: &str) -> Result<()> {
        imp::send_edit_shortcut(action)
    }

    fn search_in_active_page(&self, query: &str) -> Result<PageSearchResult> {
        imp::search_in_active_page(query)
    }

    fn extract_active_page_content(&self) -> Result<PageContentResult> {
        Err(PicoError::Platform(
            "Active page extraction requires UIA/browser extension context; refusing to fabricate content"
                .into(),
        ))
    }

    fn send_notification(&self, notification: &DesktopNotification) -> Result<()> {
        #[cfg(target_os = "windows")]
        {
            let _ = notification;
            Err(PicoError::Platform(
                "Windows toast notification requires packaged AppUserModelID".into(),
            ))
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = notification;
            Err(PicoError::Platform(
                "WindowsAutomationBackend is only supported on Windows".into(),
            ))
        }
    }

    fn detect_service_manager(&self) -> ServiceManagerKind {
        ServiceManagerKind::WindowsTaskScheduler
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct MockWindowsDriver {
        snap: Mutex<UiaFocusedSnapshot>,
        next_readback: Mutex<Option<String>>,
        next_window_state: Mutex<Win32WindowState>,
        find_readback: Mutex<Option<String>>,
    }

    impl WindowsUiDriver for MockWindowsDriver {
        fn inspect_uia(&self) -> Result<UiaFocusedSnapshot> {
            Ok(self.snap.lock().unwrap().clone())
        }

        fn read_focused_text(&self) -> Option<String> {
            self.next_readback.lock().unwrap().clone()
        }

        fn write_text_keys_or_paste(&self, _text: &str) -> Result<(String, bool)> {
            Ok(("mock_uia_send_input".into(), true))
        }

        fn window_command_with_postcondition(&self, _cmd: &str) -> Result<Win32WindowState> {
            Ok(*self.next_window_state.lock().unwrap())
        }

        fn dispatch_page_search(&self, _query: &str) -> Result<(String, Option<String>)> {
            Ok((
                self.snap.lock().unwrap().app_name.clone(),
                self.find_readback.lock().unwrap().clone(),
            ))
        }
    }

    #[test]
    fn windows_backend_reports_identity_and_never_fabricates_page_content() {
        let backend = WindowsAutomationBackend::new();
        assert_eq!(backend.backend_name(), "windows-win32");
        assert_eq!(
            backend.detect_service_manager(),
            ServiceManagerKind::WindowsTaskScheduler
        );
        assert!(backend.extract_active_page_content().is_err());
        #[cfg(not(target_os = "windows"))]
        assert!(backend.list_windows().is_err());
    }

    #[test]
    fn uia_readback_verifies_editable_controls_and_rejects_non_editable() {
        let editable_driver = MockWindowsDriver {
            snap: Mutex::new(UiaFocusedSnapshot {
                app_name: "notepad.exe".into(),
                window_title: "Untitled".into(),
                control_role: "edit".into(),
                is_enabled: true,
                has_value_pattern: true,
                has_text_pattern: true,
                is_read_only: false,
                supports_text_readback: true,
                text_content: Some("prefix ".into()),
            }),
            next_readback: Mutex::new(Some("prefix hello world".into())),
            next_window_state: Mutex::new(Win32WindowState {
                exists: true,
                minimized: true,
                maximized: false,
            }),
            find_readback: Mutex::new(Some("rust async".into())),
        };

        let typed = type_text_verified_with(&editable_driver, "hello world").unwrap();
        assert!(typed.verified);
        assert_eq!(typed.target_app, "notepad.exe");

        // Control without readable text pattern falls back honestly to verified: false.
        let opaque_driver = MockWindowsDriver {
            snap: Mutex::new(UiaFocusedSnapshot {
                app_name: "terminal.exe".into(),
                window_title: "Terminal".into(),
                control_role: "edit".into(),
                is_enabled: true,
                has_value_pattern: false,
                has_text_pattern: false,
                is_read_only: false,
                supports_text_readback: false,
                text_content: None,
            }),
            next_readback: Mutex::new(None),
            next_window_state: Mutex::new(Win32WindowState {
                exists: true,
                minimized: false,
                maximized: false,
            }),
            find_readback: Mutex::new(None),
        };
        let opaque_typed = type_text_verified_with(&opaque_driver, "ls -la").unwrap();
        assert!(!opaque_typed.verified);

        // Read-only / disabled / non-editable button refuses typing.
        let button_driver = MockWindowsDriver {
            snap: Mutex::new(UiaFocusedSnapshot {
                app_name: "explorer.exe".into(),
                window_title: "Files".into(),
                control_role: "button".into(),
                is_enabled: true,
                has_value_pattern: false,
                has_text_pattern: false,
                is_read_only: false,
                supports_text_readback: false,
                text_content: None,
            }),
            next_readback: Mutex::new(None),
            next_window_state: Mutex::new(Win32WindowState {
                exists: true,
                minimized: false,
                maximized: false,
            }),
            find_readback: Mutex::new(None),
        };
        assert!(type_text_verified_with(&button_driver, "bad").is_err());

        let search = search_in_active_page_with(&editable_driver, "rust async").unwrap();
        assert!(search.dispatched);
    }

    #[test]
    fn win32_window_postconditions_enforce_iconic_zoomed_restored_and_closed() {
        assert!(verify_win32_window_postcondition(
            "minimize",
            Win32WindowState {
                exists: true,
                minimized: true,
                maximized: false
            }
        )
        .is_ok());
        assert!(verify_win32_window_postcondition(
            "minimize",
            Win32WindowState {
                exists: true,
                minimized: false,
                maximized: false
            }
        )
        .is_err());

        assert!(verify_win32_window_postcondition(
            "maximize",
            Win32WindowState {
                exists: true,
                minimized: false,
                maximized: true
            }
        )
        .is_ok());
        assert!(verify_win32_window_postcondition(
            "restore",
            Win32WindowState {
                exists: true,
                minimized: false,
                maximized: false
            }
        )
        .is_ok());
        assert!(verify_win32_window_postcondition(
            "restore",
            Win32WindowState {
                exists: true,
                minimized: false,
                maximized: true
            }
        )
        .is_err());

        assert!(verify_win32_window_postcondition(
            "close",
            Win32WindowState {
                exists: false,
                minimized: false,
                maximized: false
            }
        )
        .is_ok());
        assert!(verify_win32_window_postcondition(
            "close",
            Win32WindowState {
                exists: true,
                minimized: false,
                maximized: false
            }
        )
        .is_err());
    }
}
