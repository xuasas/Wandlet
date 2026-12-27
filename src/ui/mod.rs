pub mod popup;
pub mod settings;
pub mod tray;
pub mod wand;
mod wand_icon_sdf;

use std::ptr;

use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS, CreateBitmap, CreateDIBSection,
    CreateFontW, DIB_RGB_COLORS, DEFAULT_CHARSET, DEFAULT_QUALITY, DeleteObject, FF_SWISS,
    FW_NORMAL, FW_SEMIBOLD, HBITMAP, HFONT, InvalidateRect, OUT_DEFAULT_PRECIS,
};
use windows::Win32::UI::Controls::{EM_SETMARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, GetPropW, HICON, ICONINFO, IDC_HAND, LoadCursorW, RemovePropW,
    SendMessageW, SetCursor, SetPropW, WM_MOUSEMOVE, WM_NCDESTROY, WM_SETCURSOR,
};
use windows::core::{BOOL, PCWSTR, w};

use crate::config::ThemeMode;
use crate::error::{Result, WandletError};
use crate::state::scale_px;
use crate::win_util;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WandVisualState {
    Normal,
    Hover,
    Pressed,
}

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub is_dark: bool,
    pub bg: COLORREF,
    pub sidebar_bg: COLORREF,
    pub surface: COLORREF,
    pub surface_alt: COLORREF,
    pub input_bg: COLORREF,
    pub border: COLORREF,
    pub text: COLORREF,
    pub text_muted: COLORREF,
    pub accent: COLORREF,
    pub accent_hover: COLORREF,
    pub accent_soft: COLORREF,
    pub accent_text: COLORREF,
    pub btn_bg: COLORREF,
    pub btn_hover: COLORREF,
    pub switch_off: COLORREF,
    pub error: COLORREF,
    pub success: COLORREF,
    pub warning: COLORREF,
    pub chart_bar: COLORREF,
    pub chart_grid: COLORREF,
    pub badge_bg: COLORREF,
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

impl ThemePalette {
    pub fn resolve(mode: ThemeMode) -> Self {
        let dark = match mode {
            ThemeMode::System => win_util::is_windows_dark_theme(),
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
        };
        if dark { Self::dark() } else { Self::light() }
    }

    pub const fn dark() -> Self {
        Self {
            is_dark: true,
            bg: rgb(22, 23, 28),
            sidebar_bg: rgb(28, 29, 36),
            surface: rgb(32, 34, 42),
            surface_alt: rgb(40, 42, 52),
            input_bg: rgb(26, 28, 34),
            border: rgb(56, 59, 73),
            text: rgb(243, 244, 248),
            text_muted: rgb(172, 178, 194),
            accent: rgb(99, 102, 241),
            accent_hover: rgb(120, 123, 250),
            accent_soft: rgb(47, 49, 86),
            accent_text: rgb(255, 255, 255),
            btn_bg: rgb(44, 46, 57),
            btn_hover: rgb(58, 61, 76),
            switch_off: rgb(68, 72, 88),
            error: rgb(248, 113, 113),
            success: rgb(74, 222, 128),
            warning: rgb(251, 191, 36),
            chart_bar: rgb(111, 114, 246),
            chart_grid: rgb(48, 51, 64),
            badge_bg: rgb(44, 47, 74),
        }
    }

    pub const fn light() -> Self {
        Self {
            is_dark: false,
            bg: rgb(245, 246, 250),
            sidebar_bg: rgb(238, 240, 246),
            surface: rgb(255, 255, 255),
            surface_alt: rgb(241, 243, 248),
            input_bg: rgb(255, 255, 255),
            border: rgb(214, 218, 228),
            text: rgb(24, 26, 32),
            text_muted: rgb(86, 94, 112),
            accent: rgb(79, 70, 229),
            accent_hover: rgb(99, 91, 245),
            accent_soft: rgb(232, 234, 253),
            accent_text: rgb(255, 255, 255),
            btn_bg: rgb(236, 239, 246),
            btn_hover: rgb(222, 226, 237),
            switch_off: rgb(184, 190, 206),
            error: rgb(200, 35, 51),
            success: rgb(21, 128, 61),
            warning: rgb(180, 83, 9),
            chart_bar: rgb(79, 70, 229),
            chart_grid: rgb(226, 230, 239),
            badge_bg: rgb(228, 232, 247),
        }
    }
}

const HOVER_SUBCLASS_ID: usize = 77;
const HOVER_PROP_NAME: PCWSTR = w!("WandletHover");

/// Installs hover tracking (`WM_MOUSEMOVE`/`WM_MOUSELEAVE`) and pointer hand cursor
/// on owner-drawn controls so they smoothly highlight on hover.
pub fn install_hover_subclass(hwnd: HWND) {
    if hwnd.is_invalid() {
        return;
    }
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(hover_subclass_proc), HOVER_SUBCLASS_ID, 0);
    }
}

/// Returns true if the mouse cursor is currently hovering over `hwnd`.
pub fn is_control_hovered(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    unsafe { !GetPropW(hwnd, HOVER_PROP_NAME).is_invalid() }
}

unsafe extern "system" fn hover_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    _ref_data: usize,
) -> LRESULT {
    match msg {
        WM_SETCURSOR => {
            if let Ok(cursor) = unsafe { LoadCursorW(None, IDC_HAND) } {
                unsafe {
                    SetCursor(Some(cursor));
                }
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            if !is_control_hovered(hwnd) {
                unsafe {
                    let _ = SetPropW(hwnd, HOVER_PROP_NAME, Some(HANDLE(ptr::dangling_mut())));
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSELEAVE => {
            unsafe {
                let _ = RemovePropW(hwnd, HOVER_PROP_NAME);
                let _ = InvalidateRect(Some(hwnd), None, false);
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
        }
        WM_NCDESTROY => {
            unsafe {
                let _ = RemovePropW(hwnd, HOVER_PROP_NAME);
                let _ = RemoveWindowSubclass(hwnd, Some(hover_subclass_proc), HOVER_SUBCLASS_ID);
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
        }
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

/// Sets inner left/right text padding in pixels on a standard Win32 `EDIT` control.
pub fn set_edit_horizontal_margins(hwnd: HWND, px: u16) {
    if hwnd.is_invalid() {
        return;
    }
    const EC_LEFTMARGIN: usize = 0x0001;
    const EC_RIGHTMARGIN: usize = 0x0002;
    let px_isize = px as isize;
    let margins = (px_isize << 16) | px_isize;
    unsafe {
        let _ = SendMessageW(
            hwnd,
            EM_SETMARGINS,
            Some(WPARAM(EC_LEFTMARGIN | EC_RIGHTMARGIN)),
            Some(LPARAM(margins)),
        );
    }
}

/// Applies Windows 11 DWM rounded corners and immersive dark mode attribute to a window.
pub fn apply_dwm_styling(hwnd: HWND, dark: bool, rounded: bool) {
    let dark_val = BOOL::from(dark);
    // SAFETY: Valid HWND and stack pointer to `BOOL`.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_val as *const BOOL).cast(),
            size_of::<BOOL>() as u32,
        );
    }

    if rounded {
        let pref: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
        // SAFETY: Valid HWND and stack pointer to `DWM_WINDOW_CORNER_PREFERENCE`.
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&pref as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            );
        }
    }
}

/// Creates a DPI-scaled Fluent UI font (`Microsoft YaHei UI`).
pub fn create_ui_font(dpi: u32, pt: i32, bold: bool) -> HFONT {
    let height = -scale_px(pt, dpi).max(11);
    let weight = if bold { FW_SEMIBOLD.0 } else { FW_NORMAL.0 };
    let face = win_util::to_wide_null("Microsoft YaHei UI");
    // SAFETY: Null-terminated font face name passed to `CreateFontW`.
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            DEFAULT_QUALITY,
            FF_SWISS.0 as u32,
            PCWSTR(face.as_ptr()),
        )
    }
}

/// Renders a 4x supersampled antialiased premultiplied-BGRA magic wand badge (`size x size`).
pub fn render_wand_bitmap_bgra(size: u32, state: WandVisualState) -> Vec<u8> {
    let scale = match state {
        WandVisualState::Normal => 1.0_f32,
        WandVisualState::Hover => 1.04_f32,
        WandVisualState::Pressed => 0.94_f32,
    };
    let boost = match state {
        WandVisualState::Normal => 1.0_f32,
        WandVisualState::Hover => 1.12_f32,
        WandVisualState::Pressed => 0.90_f32,
    };
    wand_icon_sdf::render_wand_bitmap_bgra_with_scale_boost(size, scale, boost)
}

/// Creates a Win32 `HICON` from the procedural antialiased wand renderer.
pub fn create_wand_hicon(size: u32) -> Result<HICON> {
    let premul = render_wand_bitmap_bgra(size, WandVisualState::Normal);
    // Un-premultiply for `CreateIconIndirect` color bitmap cleanly.
    let mut bgra = premul;
    for px in bgra.chunks_exact_mut(4) {
        let a = px[3];
        if a > 0 && a < 255 {
            let af = f32::from(a) / 255.0;
            px[0] = (f32::from(px[0]) / af).min(255.0) as u8;
            px[1] = (f32::from(px[1]) / af).min(255.0) as u8;
            px[2] = (f32::from(px[2]) / af).min(255.0) as u8;
        }
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32), // Top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits_ptr: *mut core::ffi::c_void = ptr::null_mut();
    // SAFETY: Creating 32-bit DIB section for icon color plane.
    let hbm_color: HBITMAP =
        unsafe { CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) }
            .map_err(|e| WandletError::Win32 {
                context: "CreateDIBSection(icon)",
                source: e,
            })?;

    if !bits_ptr.is_null() {
        // SAFETY: `bits_ptr` has capacity `bgra.len()`.
        unsafe {
            ptr::copy_nonoverlapping(bgra.as_ptr(), bits_ptr.cast::<u8>(), bgra.len());
        }
    }

    // SAFETY: Creating 1bpp mask bitmap (zeroed, alpha channel in color DIB controls transparency).
    let hbm_mask = unsafe { CreateBitmap(size as i32, size as i32, 1, 1, None) };
    let icon_info = ICONINFO {
        fIcon: BOOL(1),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };

    // SAFETY: Creating icon from valid bitmaps, then deleting temporary bitmaps.
    let hicon = unsafe { CreateIconIndirect(&icon_info) }.map_err(|e| {
        unsafe {
            let _ = DeleteObject(hbm_color.into());
            let _ = DeleteObject(hbm_mask.into());
        }
        WandletError::Win32 {
            context: "CreateIconIndirect",
            source: e,
        }
    })?;

    unsafe {
        let _ = DeleteObject(hbm_color.into());
        let _ = DeleteObject(hbm_mask.into());
    }

    Ok(hicon)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;

    #[test]
    fn wand_renderer_and_hicon_succeed() {
        let pixels = render_wand_bitmap_bgra(32, WandVisualState::Normal);
        assert_eq!(pixels.len(), 32 * 32 * 4);
        // Corner pixel should be transparent or near-zero shadow.
        assert!(pixels[3] < 40);
        // Center pixel must be opaque.
        let center_idx = (16 * 32 + 16) * 4;
        assert_eq!(pixels[center_idx + 3], 255);

        let icon = create_wand_hicon(32).expect("create wand HICON");
        assert!(!icon.is_invalid());
        unsafe {
            let _ = DestroyIcon(icon);
        }
    }
}
