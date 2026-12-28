use std::ffi::c_void;

use crate::types::PluginError;

/// Native host window handle wrapper for opening VST2 (`effEditOpen`) and
/// VST3 (`IPlugView::attached(..., "HWND")`) plugin editor GUIs on Windows.
pub struct NativeEditorWindow {
    #[cfg(windows)]
    hwnd: windows::Win32::Foundation::HWND,
    #[cfg(not(windows))]
    _dummy: (),
}

// SAFETY: Window handles are managed on the Windows UI thread or destroyed cleanly via DestroyWindow.
unsafe impl Send for NativeEditorWindow {}

impl NativeEditorWindow {
    /// Create a top-level native Windows tool window for a plugin editor.
    #[cfg(windows)]
    pub fn create(title: &str, width: i32, height: i32) -> Result<Self, PluginError> {
        use std::sync::Once;
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
        use windows::Win32::Graphics::Gdi::UpdateWindow;
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, RegisterClassW, ShowWindow,
            CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, SW_SHOW, WM_CLOSE, WNDCLASSW, WS_CAPTION,
            WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_SYSMENU,
        };

        static REGISTER: Once = Once::new();
        let class_name: Vec<u16> = "PrismAPO_PluginEditorWnd\0".encode_utf16().collect();

        unsafe extern "system" fn wnd_proc(
            hwnd: HWND,
            msg: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            if msg == WM_CLOSE {
                // Hide instead of destroying so the plugin host cleanly detaches its view.
                let _ = unsafe { ShowWindow(hwnd, windows::Win32::UI::WindowsAndMessaging::SW_HIDE) };
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        unsafe {
            let hinstance = GetModuleHandleW(None)
                .map_err(|e| PluginError::EditorUnavailable(format!("GetModuleHandleW: {e}")))?;

            REGISTER.call_once(|| {
                let wc = WNDCLASSW {
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(wnd_proc),
                    hInstance: hinstance.into(),
                    lpszClassName: PCWSTR::from_raw(class_name.as_ptr()),
                    ..Default::default()
                };
                let _ = RegisterClassW(&wc);
            });

            let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
            let ex_style = WS_EX_APPWINDOW;
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: width.clamp(240, 2400),
                bottom: height.clamp(160, 1600),
            };
            let _ = AdjustWindowRectEx(&mut rect, style, false, ex_style);

            let wide_title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
            let hwnd = CreateWindowExW(
                ex_style,
                PCWSTR::from_raw(class_name.as_ptr()),
                PCWSTR::from_raw(wide_title.as_ptr()),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                rect.right - rect.left,
                rect.bottom - rect.top,
                None,
                None,
                Some(hinstance.into()),
                None,
            )
            .map_err(|e| PluginError::EditorUnavailable(format!("CreateWindowExW: {e}")))?;

            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = UpdateWindow(hwnd);

            Ok(Self { hwnd })
        }
    }

    #[cfg(not(windows))]
    pub fn create(_title: &str, _width: i32, _height: i32) -> Result<Self, PluginError> {
        Err(PluginError::EditorUnavailable(
            "Native HWND plugin editor windows are only available on Windows".into(),
        ))
    }

    pub fn raw_hwnd(&self) -> *mut c_void {
        #[cfg(windows)]
        {
            self.hwnd.0
        }
        #[cfg(not(windows))]
        {
            std::ptr::null_mut()
        }
    }

    pub fn is_visible(&self) -> bool {
        #[cfg(windows)]
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(self.hwnd).as_bool()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    pub fn resize(&self, width: i32, height: i32) {
        #[cfg(windows)]
        unsafe {
            use windows::Win32::Foundation::RECT;
            use windows::Win32::UI::WindowsAndMessaging::{
                AdjustWindowRectEx, SetWindowPos, SWP_NOMOVE, SWP_NOZORDER, WS_CAPTION,
                WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_SYSMENU,
            };
            let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: width.clamp(240, 2400),
                bottom: height.clamp(160, 1600),
            };
            let _ = AdjustWindowRectEx(&mut rect, style, false, WS_EX_APPWINDOW);
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOMOVE | SWP_NOZORDER,
            );
        }
        #[cfg(not(windows))]
        {
            let _ = (width, height);
        }
    }
}

impl Drop for NativeEditorWindow {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(self.hwnd);
        }
    }
}
