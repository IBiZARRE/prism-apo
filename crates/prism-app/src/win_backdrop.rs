//! Native Windows 11 DWM Acrylic / Mica backdrop & rounded-corner integration.
//!
//! Uses `DwmSetWindowAttribute` (`DWMWA_SYSTEMBACKDROP_TYPE`, `DWMWA_USE_IMMERSIVE_DARK_MODE`,
//! `DWMWA_WINDOW_CORNER_PREFERENCE`) and `DwmExtendFrameIntoClientArea` so Windows 11's
//! Desktop Window Manager paints live frosted Acrylic / Mica glass directly behind
//! PrismAPO's transparent OpenGL viewport.

use prism_core::BackdropStyle;

#[cfg(windows)]
pub fn apply_backdrop<H: raw_window_handle::HasWindowHandle>(
    handle_owner: &H,
    style: BackdropStyle,
) -> bool {
    use std::ffi::c_void;
    use raw_window_handle::RawWindowHandle;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMSBT_NONE,
        DWMSBT_TABBEDWINDOW, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    use windows::Win32::UI::Controls::MARGINS;

    let Ok(win_handle) = handle_owner.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(win32) = win_handle.as_raw() else {
        return false;
    };
    let hwnd = HWND(win32.hwnd.get() as *mut c_void);

    unsafe {
        // Always request Windows 11 dark immersive chrome + rounded window corners.
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );

        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const c_void,
            std::mem::size_of_val(&corner) as u32,
        );

        let dwm_type = match style {
            BackdropStyle::Acrylic => DWMSBT_TRANSIENTWINDOW,
            BackdropStyle::Mica => DWMSBT_MAINWINDOW,
            BackdropStyle::MicaAlt => DWMSBT_TABBEDWINDOW,
            BackdropStyle::Solid => DWMSBT_NONE,
        };

        let margins = if style == BackdropStyle::Solid {
            MARGINS {
                cxLeftWidth: 0,
                cxRightWidth: 0,
                cyTopHeight: 0,
                cyBottomHeight: 0,
            }
        } else {
            MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            }
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

        let res = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &dwm_type as *const _ as *const c_void,
            std::mem::size_of_val(&dwm_type) as u32,
        );

        res.is_ok() && style != BackdropStyle::Solid
    }
}

#[cfg(not(windows))]
pub fn apply_backdrop<H>(_handle_owner: &H, _style: BackdropStyle) -> bool {
    false
}
