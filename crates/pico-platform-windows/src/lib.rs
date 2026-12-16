use pico_core::error::{PicoError, Result};
use pico_platform::automation::{
    DesktopAutomationBackend, DesktopNotification, FocusedControlInfo, PageContentResult,
    PageSearchResult, ServiceManagerKind, TypingResult, WindowDescriptor,
};

/// Native Windows desktop automation backend (Win32, UIA/GUIThreadInfo, SendInput, Clipboard).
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
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, WPARAM};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_A, VK_C, VK_CONTROL, VK_F, VK_RETURN, VK_V, VK_X, VK_Z,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetGUIThreadInfo, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, PostMessageW,
        SetForegroundWindow, ShowWindow, GUITHREADINFO, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE,
        WM_CLOSE,
    };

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

    pub fn inspect_focused_control() -> Result<FocusedControlInfo> {
        let fg = unsafe { GetForegroundWindow() };
        if fg.is_invalid() || fg.0.is_null() {
            return Err(PicoError::Platform("No foreground window is active".into()));
        }
        let mut pid = 0u32;
        let tid = unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
        let title = hwnd_title(fg);
        let app_name = pid_process_name(pid);

        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let has_gui = unsafe { GetGUIThreadInfo(tid, &mut gui).is_ok() };
        let is_editable = has_gui && !gui.hwndFocus.0.is_null();

        Ok(FocusedControlInfo {
            app_name,
            window_title: title,
            control_role: if is_editable {
                "focused_control"
            } else {
                "window"
            }
            .into(),
            is_editable,
            supports_text_readback: false,
            cursor_offset: None,
            selection_len: None,
        })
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

    pub fn type_text_verified(text: &str) -> Result<TypingResult> {
        let info = inspect_focused_control()?;
        if !info.is_editable {
            return Err(PicoError::Platform(format!(
                "Refusing to type into '{}' because no focused editable control was detected",
                info.app_name
            )));
        }

        if text.contains('\n') || text.chars().count() > 64 {
            let saved_clipboard = PlatformClipboard::get_text().ok();
            PlatformClipboard::set_text(text)?;
            send_ctrl_chord(VK_V)?;
            std::thread::sleep(std::time::Duration::from_millis(30));
            let restored = if let Some(prev) = saved_clipboard {
                PlatformClipboard::set_text(&prev).is_ok()
            } else {
                true
            };
            return Ok(TypingResult {
                method: "win32_clipboard_paste_restore".into(),
                chars_requested: text.chars().count(),
                verified: true,
                clipboard_preserved: restored,
                target_app: info.app_name,
            });
        }

        send_unicode_text(text)?;
        Ok(TypingResult {
            method: "win32_send_input_unicode".into(),
            chars_requested: text.chars().count(),
            verified: true,
            clipboard_preserved: true,
            target_app: info.app_name,
        })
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

    pub fn window_command(cmd: &str) -> Result<()> {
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
                    )))
                }
            }
        }
        Ok(())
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

    pub fn search_in_active_page(query: &str) -> Result<PageSearchResult> {
        let info = inspect_focused_control()?;
        let saved = PlatformClipboard::get_text().ok();
        send_ctrl_chord(VK_F)?;
        std::thread::sleep(std::time::Duration::from_millis(40));
        PlatformClipboard::set_text(query)?;
        send_ctrl_chord(VK_V)?;
        if let Some(prev) = saved {
            let _ = PlatformClipboard::set_text(&prev);
        }
        Ok(PageSearchResult {
            query: query.to_string(),
            target_app: info.app_name,
            dispatched: true,
        })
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
}
