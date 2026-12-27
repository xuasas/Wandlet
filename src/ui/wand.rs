use std::ptr;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA,
    GetWindowLongPtrW, HWND_TOPMOST, IDC_HAND, LoadCursorW, MA_NOACTIVATE, PostMessageW,
    RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SetCursor, SetWindowLongPtrW, SetWindowPos, ShowWindow, ULW_ALPHA,
    UpdateLayeredWindow, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCCREATE, WM_RBUTTONUP,
    WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
use windows::core::w;

use crate::error::{Result, WandletError};
use crate::state::PixelRect;
use crate::ui::{WandVisualState, render_wand_bitmap_bgra};

pub const WM_APP_WAND_CLICKED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 20;
pub const WM_APP_WAND_DISMISSED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 21;

struct WandState {
    controller_hwnd: HWND,
    hover: bool,
    tracking_leave: bool,
    x: i32,
    y: i32,
    size: i32,
}

/// Floating non-focus-stealing (`WS_EX_NOACTIVATE`) magic wand icon rendered via `UpdateLayeredWindow`.
pub struct WandWindow {
    hwnd: HWND,
    state_ptr: *mut WandState,
    visible: bool,
    last_rect: PixelRect,
}

impl WandWindow {
    pub fn create(controller_hwnd: HWND) -> Result<Self> {
        let hinstance = unsafe { GetModuleHandleW(None) }.map_err(|e| WandletError::Win32 {
            context: "GetModuleHandleW",
            source: e,
        })?;
        let class_name = w!("Wandlet_FloatingWand");

        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wand_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_HAND).unwrap_or_default() },
            lpszClassName: class_name,
            ..Default::default()
        };
        // Ignore ALREADY_EXISTS if recreated in tests.
        unsafe {
            let _ = RegisterClassExW(&wc);
        }

        let state = Box::new(WandState {
            controller_hwnd,
            hover: false,
            tracking_leave: false,
            x: 0,
            y: 0,
            size: 34,
        });
        let state_ptr = Box::into_raw(state);

        let ex_style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        // SAFETY: `state_ptr` lives until `Drop` destroys the window.
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                class_name,
                w!("WandletWand"),
                WS_POPUP,
                0,
                0,
                34,
                34,
                None,
                None,
                Some(hinstance.into()),
                Some(state_ptr.cast()),
            )
        }
        .map_err(|e| {
            // Reclaim state on failure.
            unsafe {
                drop(Box::from_raw(state_ptr));
            }
            WandletError::Win32 {
                context: "CreateWindowExW(WandWindow)",
                source: e,
            }
        })?;

        Ok(Self {
            hwnd,
            state_ptr,
            visible: false,
            last_rect: PixelRect::default(),
        })
    }

    pub fn show_at(&mut self, rect: PixelRect) {
        let size = rect.width().max(24);
        self.last_rect = rect;

        // SAFETY: `self.state_ptr` is owned by `Self` and valid while window exists.
        unsafe {
            (*self.state_ptr).x = rect.left;
            (*self.state_ptr).y = rect.top;
            (*self.state_ptr).size = size;
            (*self.state_ptr).hover = false;
            (*self.state_ptr).tracking_leave = false;
        }

        // SAFETY: Move/show without activating or stealing focus from user's editor,
        // and pass exact destination coordinates to `UpdateLayeredWindow` for atomic compositing.
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                rect.left,
                rect.top,
                size,
                size,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            if !self.visible {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
        paint_layered_wand(self.hwnd, rect.left, rect.top, size, WandVisualState::Normal);
        self.visible = true;
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn hide(&mut self) {
        if self.visible {
            // SAFETY: Valid wand window handle.
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                (*self.state_ptr).hover = false;
                (*self.state_ptr).tracking_leave = false;
            }
            self.visible = false;
        }
        self.last_rect = PixelRect::default();
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn last_rect(&self) -> PixelRect {
        self.last_rect
    }
}

impl Drop for WandWindow {
    fn drop(&mut self) {
        if !self.hwnd.is_invalid() {
            // SAFETY: Clear userdata before destroying window, then free `state_ptr`.
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
        }
        if !self.state_ptr.is_null() {
            unsafe {
                drop(Box::from_raw(self.state_ptr));
            }
            self.state_ptr = ptr::null_mut();
        }
    }
}

fn paint_layered_wand(hwnd: HWND, x: i32, y: i32, size: i32, visual: WandVisualState) {
    let s = size.max(16) as u32;
    let pixels = render_wand_bitmap_bgra(s, visual);

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: s as i32,
            biHeight: -(s as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    // SAFETY: Standard GDI `UpdateLayeredWindow` sequence with cleanup of all temporary handles.
    unsafe {
        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        let mut bits: *mut core::ffi::c_void = ptr::null_mut();
        if let Ok(bmp) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bits.is_null() {
                ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u8>(), pixels.len());
            }
            let old = SelectObject(mem_dc, bmp.into());
            let pt_dst = POINT { x, y };
            let sz = SIZE {
                cx: s as i32,
                cy: s as i32,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                Some(screen_dc),
                Some(&pt_dst),
                Some(&sz),
                Some(mem_dc),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            let _ = SelectObject(mem_dc, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
    }
}

unsafe extern "system" fn wand_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW;
        if !cs.is_null() {
            // SAFETY: `lpCreateParams` is `state_ptr` passed to `CreateWindowExW`.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
            }
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // Never steal activation or keyboard focus from the user's input box.
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }

    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WandState;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *ptr };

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
            if !state.tracking_leave {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
                state.tracking_leave = true;
            }
            if !state.hover {
                state.hover = true;
                paint_layered_wand(hwnd, state.x, state.y, state.size, WandVisualState::Hover);
                let _ = unsafe {
                    SetWindowPos(
                        hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                    )
                };
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            state.tracking_leave = false;
            if state.hover {
                state.hover = false;
                paint_layered_wand(hwnd, state.x, state.y, state.size, WandVisualState::Normal);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            paint_layered_wand(hwnd, state.x, state.y, state.size, WandVisualState::Pressed);
            unsafe {
                let _ = PostMessageW(
                    Some(state.controller_hwnd),
                    WM_APP_WAND_CLICKED,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            unsafe {
                let _ = PostMessageW(
                    Some(state.controller_hwnd),
                    WM_APP_WAND_DISMISSED,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
