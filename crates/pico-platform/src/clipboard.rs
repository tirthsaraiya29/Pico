#[cfg(not(any(target_os = "windows", target_os = "linux")))]
use pico_core::error::PicoError;
use pico_core::error::Result;

pub struct PlatformClipboard;

impl PlatformClipboard {
    /// Gets current text content from the system clipboard.
    pub fn get_text() -> Result<String> {
        #[cfg(target_os = "windows")]
        {
            win_clip::get_text()
        }
        #[cfg(target_os = "linux")]
        {
            linux_clip::get_text()
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            Err(PicoError::Platform(
                "Clipboard unsupported on this OS".into(),
            ))
        }
    }

    /// Sets text content into the system clipboard.
    pub fn set_text(text: &str) -> Result<()> {
        #[cfg(target_os = "windows")]
        {
            win_clip::set_text(text)
        }
        #[cfg(target_os = "linux")]
        {
            linux_clip::set_text(text)
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            let _ = text;
            Err(PicoError::Platform(
                "Clipboard unsupported on this OS".into(),
            ))
        }
    }
}

#[cfg(target_os = "windows")]
mod win_clip {
    use super::nul_terminated_utf16_len;
    use pico_core::error::{PicoError, Result};
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
        OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };

    const CF_UNICODETEXT_U32: u32 = 13;
    const MAX_CLIPBOARD_BYTES: usize = 16 * 1024 * 1024;

    struct GlobalAllocationGuard(Option<HGLOBAL>);
    impl Drop for GlobalAllocationGuard {
        fn drop(&mut self) {
            if let Some(handle) = self.0.take() {
                unsafe {
                    let _ = GlobalFree(Some(handle));
                }
            }
        }
    }

    struct GlobalUnlockGuard(HGLOBAL);
    impl Drop for GlobalUnlockGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = GlobalUnlock(self.0);
            }
        }
    }

    struct ClipboardLock;
    impl ClipboardLock {
        fn open() -> Result<Self> {
            for _ in 0..8 {
                if unsafe { OpenClipboard(None) }.is_ok() {
                    return Ok(Self);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Err(PicoError::Platform(
                "Unable to acquire system clipboard lock".into(),
            ))
        }
    }
    impl Drop for ClipboardLock {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    pub fn get_text() -> Result<String> {
        let _lock = ClipboardLock::open()?;
        unsafe {
            if IsClipboardFormatAvailable(CF_UNICODETEXT_U32).is_err() {
                return Ok(String::new());
            }
            let handle = GetClipboardData(CF_UNICODETEXT_U32)
                .map_err(|e| PicoError::Platform(format!("GetClipboardData failed: {}", e)))?;
            let hglobal = HGLOBAL(handle.0 as *mut _);
            let byte_len = GlobalSize(hglobal);
            if byte_len == 0 || byte_len > MAX_CLIPBOARD_BYTES || !byte_len.is_multiple_of(2) {
                return Err(PicoError::Platform(
                    "Clipboard text has an invalid or excessive allocation size".into(),
                ));
            }
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return Err(PicoError::Platform(
                    "Clipboard GlobalLock returned null".into(),
                ));
            }
            let _unlock = GlobalUnlockGuard(hglobal);
            let capacity = byte_len / std::mem::size_of::<u16>();
            let units = std::slice::from_raw_parts(ptr, capacity);
            let len = nul_terminated_utf16_len(units).ok_or_else(|| {
                PicoError::Platform(
                    "Clipboard text is not NUL-terminated within its allocation".into(),
                )
            })?;
            Ok(String::from_utf16_lossy(&units[..len]))
        }
    }

    pub fn set_text(text: &str) -> Result<()> {
        let _lock = ClipboardLock::open()?;
        unsafe {
            let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
            let byte_len = wide.len() * std::mem::size_of::<u16>();
            let hglobal = GlobalAlloc(GMEM_MOVEABLE, byte_len)
                .map_err(|e| PicoError::Platform(format!("Clipboard GlobalAlloc failed: {}", e)))?;
            let mut allocation = GlobalAllocationGuard(Some(hglobal));
            let dst = GlobalLock(hglobal) as *mut u16;
            if dst.is_null() {
                return Err(PicoError::Platform(
                    "Clipboard GlobalLock returned null".into(),
                ));
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            let _ = GlobalUnlock(hglobal);
            // Do not destroy the previous clipboard contents until the replacement
            // allocation is complete and ready to transfer to the OS.
            EmptyClipboard()
                .map_err(|e| PicoError::Platform(format!("EmptyClipboard failed: {}", e)))?;
            SetClipboardData(CF_UNICODETEXT_U32, Some(HANDLE(hglobal.0)))
                .map_err(|e| PicoError::Platform(format!("SetClipboardData failed: {}", e)))?;
            // Windows owns the movable allocation after SetClipboardData succeeds.
            allocation.0 = None;
            Ok(())
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_clip {
    use pico_core::error::{PicoError, Result};
    use std::io::Write;
    use std::process::{Command, Stdio};

    pub fn get_text() -> Result<String> {
        if let Ok(out) = Command::new("wl-paste").arg("-n").output() {
            if out.status.success() {
                return Ok(String::from_utf8_lossy(&out.stdout).to_string());
            }
        }
        if let Ok(out) = Command::new("xclip")
            .args(["-selection", "clipboard", "-o"])
            .output()
        {
            if out.status.success() {
                return Ok(String::from_utf8_lossy(&out.stdout).to_string());
            }
        }
        if let Ok(out) = Command::new("xsel")
            .args(["--clipboard", "--output"])
            .output()
        {
            if out.status.success() {
                return Ok(String::from_utf8_lossy(&out.stdout).to_string());
            }
        }
        Err(PicoError::Platform(
            "No clipboard provider found (install wl-clipboard, xclip, or xsel)".into(),
        ))
    }

    pub fn set_text(text: &str) -> Result<()> {
        let providers: [(&str, &[&str]); 3] = [
            ("wl-copy", &[]),
            ("xclip", &["-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--input"]),
        ];
        for (bin, args) in providers {
            if let Ok(mut child) = Command::new(bin)
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                if let Some(mut stdin) = child.stdin.take() {
                    stdin.write_all(text.as_bytes()).map_err(|e| {
                        PicoError::Platform(format!("Failed writing clipboard stdin: {}", e))
                    })?;
                }
                if child.wait().map(|s| s.success()).unwrap_or(false) {
                    return Ok(());
                }
            }
        }
        Err(PicoError::Platform(
            "No clipboard provider found (install wl-clipboard, xclip, or xsel)".into(),
        ))
    }
}

/// Finds the terminator without reading beyond the allocation-backed slice.
#[cfg(any(target_os = "windows", test))]
fn nul_terminated_utf16_len(units: &[u16]) -> Option<usize> {
    units.iter().position(|unit| *unit == 0)
}

#[cfg(test)]
mod tests {
    use super::nul_terminated_utf16_len;

    #[test]
    fn utf16_scan_stops_at_first_terminator() {
        assert_eq!(nul_terminated_utf16_len(&[65, 66, 0, 67]), Some(2));
    }

    #[test]
    fn utf16_scan_rejects_missing_terminator() {
        assert_eq!(nul_terminated_utf16_len(&[65, 66]), None);
    }

    #[test]
    fn utf16_scan_accepts_empty_text() {
        assert_eq!(nul_terminated_utf16_len(&[0]), Some(0));
    }
}
