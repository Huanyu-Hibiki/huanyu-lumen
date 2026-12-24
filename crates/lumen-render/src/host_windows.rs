//! Product `SurfaceHost` adapter for the Windows live preview (E5' locked
//! channel (a1)): a native child HWND pinned to `HWND_BOTTOM`, presenting the
//! shared [`FrameComposer`] graph; the WebView2 above it is transparent so
//! React overlays draw on top of the video. E5' measured V1 (Tauri as-is, no
//! window-style patching) at 59.95 fps with 0 px misalignment, so this host
//! deliberately does **not** touch the main window's styles; the V3
//! blur-behind undo stays a documented fallback for driver differences.

use crate::{FrameComposer, FrameInput, RenderError, SurfaceHost};
use raw_window_handle::{
    HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle, Win32WindowHandle,
    WindowsDisplayHandle,
};
use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_HINSTANCE, GetClientRect,
    GetWindowLongPtrW, HWND_BOTTOM, RegisterClassExW, SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, ShowWindow, WINDOW_EX_STYLE, WM_ERASEBKGND, WM_PAINT,
    WNDCLASSEXW, WS_CHILD, WS_VISIBLE,
};
use windows::core::w;

/// Carries the HWND as an integer: windows-rs HWND is !Send, and wgpu requires
/// the window handle type to be sendable across the render thread boundary.
struct HwndTarget {
    hwnd: isize,
}

impl HasWindowHandle for HwndTarget {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let hwnd = std::num::NonZeroIsize::new(self.hwnd)
            .ok_or(raw_window_handle::HandleError::Unavailable)?;
        let mut raw = Win32WindowHandle::new(hwnd);
        raw.hinstance = unsafe {
            std::num::NonZeroIsize::new(GetWindowLongPtrW(
                HWND(self.hwnd as *mut _),
                GWLP_HINSTANCE,
            ))
        };
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(RawWindowHandle::Win32(raw)) })
    }
}

impl HasDisplayHandle for HwndTarget {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Ok(unsafe {
            raw_window_handle::DisplayHandle::borrow_raw(RawDisplayHandle::Windows(
                WindowsDisplayHandle::new(),
            ))
        })
    }
}

unsafe extern "system" fn child_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // Tell Windows we handled background erasure (nonzero) to avoid flicker.
        WM_ERASEBKGND => LRESULT(1),
        // Validate the update rect so Windows does not spin re-dispatching WM_PAINT.
        WM_PAINT => {
            unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Creates the child HWND that hosts the wgpu surface, as a sibling below the
/// WebView2. Registered once per process (`ERROR_CLASS_ALREADY_EXISTS` is fine).
fn create_child(parent: HWND, width: i32, height: i32) -> Result<HWND, RenderError> {
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| RenderError::Window(e.to_string()))?;
        let hinstance = HINSTANCE(instance.0);
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(child_wnd_proc),
            hInstance: hinstance,
            hCursor: Default::default(),
            lpszClassName: w!("LumenPreviewSurface"),
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(RenderError::Window(
                windows::core::Error::from_thread().to_string(),
            ));
        }
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("LumenPreviewSurface"),
            None,
            WS_CHILD | WS_VISIBLE,
            0,
            0,
            width,
            height,
            Some(parent),
            None,
            Some(hinstance),
            None,
        )
        .map_err(|e| RenderError::Window(e.to_string()))?;
        // Bottom of the sibling z-order: under the WebView2 child windows.
        SetWindowPos(
            hwnd,
            Some(HWND_BOTTOM),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .map_err(|e| RenderError::Window(e.to_string()))?;
        Ok(hwnd)
    }
}

/// Live preview host presenting onto a child HWND under the transparent
/// WebView2. The adapter is chosen for the surface, so the caller builds the
/// [`FrameComposer`] through [`WinPreviewSurfaceHost::build_composer`] to
/// guarantee one shared device.
pub struct WinPreviewSurfaceHost {
    hwnd: isize,
    adapter: wgpu::Adapter,
    surface: wgpu::Surface<'static>,
    format: wgpu::TextureFormat,
    configured: (u32, u32),
}

/// CSS-px slot (React-measured) mapped to physical pixels (× dpr, rounded)
/// and applied to the child window relative to the parent client area,
/// keeping the bottom sibling z-order without changing visibility (visibility
/// is strictly controlled by [`set_child_slot_visible`]).
pub fn place_child_slot(
    child_hwnd: isize,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    dpr: f64,
) -> Result<(), RenderError> {
    if !x.is_finite()
        || !y.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || !dpr.is_finite()
        || dpr <= 0.0
    {
        return Err(RenderError::Window(
            "non-finite preview slot coordinates".into(),
        ));
    }
    // Same rounding per edge as the E5' spike (`apply_slot`); JS `Math.round`
    // and Rust `f64::round` agree for positive CSS values.
    let (px, py) = ((x * dpr).round() as i32, (y * dpr).round() as i32);
    let (pw, ph) = (
        (width * dpr).round().max(1.0) as i32,
        (height * dpr).round().max(1.0) as i32,
    );
    unsafe {
        SetWindowPos(
            HWND(child_hwnd as *mut _),
            Some(HWND_BOTTOM),
            px,
            py,
            pw,
            ph,
            SWP_NOACTIVATE,
        )
        .map_err(|e| RenderError::Window(e.to_string()))?;
    }
    Ok(())
}

/// Shows or hides the child preview HWND without activating it.
pub fn set_child_slot_visible(child_hwnd: isize, visible: bool) {
    unsafe {
        let cmd = if visible { SW_SHOWNA } else { SW_HIDE };
        let _ = ShowWindow(HWND(child_hwnd as *mut _), cmd);
    }
}

impl WinPreviewSurfaceHost {
    /// Creates the child preview window under `parent_hwnd` and prepares the
    /// wgpu surface. Slot positioning (CSS px × DPI → physical px) is the
    /// caller's job via [`SurfaceHost::resize`].
    pub fn new(parent_hwnd: isize) -> Result<Self, RenderError> {
        let child = create_child(HWND(parent_hwnd as *mut _), 320, 180)?;
        let cleanup_child = |h: HWND| unsafe {
            let _ = DestroyWindow(h);
        };
        let instance = wgpu::Instance::default();
        let surface = match instance.create_surface(Box::new(HwndTarget {
            hwnd: child.0 as isize,
        })) {
            Ok(s) => s,
            Err(e) => {
                cleanup_child(child);
                return Err(RenderError::Gpu(e.to_string()));
            }
        };
        let Some(adapter) = pollster::block_on(wgpu::Instance::request_adapter(
            &instance,
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            },
        ))
        .or_else(|| {
            pollster::block_on(wgpu::Instance::request_adapter(
                &instance,
                &wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::LowPower,
                    compatible_surface: Some(&surface),
                    force_fallback_adapter: true,
                },
            ))
        }) else {
            cleanup_child(child);
            return Err(RenderError::NoGpuAdapter);
        };
        let caps = surface.get_capabilities(&adapter);
        let format = match caps
            .formats
            .iter()
            .copied()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Rgba8UnormSrgb
                )
            })
            .or_else(|| caps.formats.first().copied())
        {
            Some(f) => f,
            None => {
                cleanup_child(child);
                return Err(RenderError::Gpu(
                    "surface reported no supported formats".into(),
                ));
            }
        };
        Ok(Self {
            hwnd: child.0 as isize,
            adapter,
            surface,
            format,
            configured: (0, 0),
        })
    }

    /// Builds the `FrameComposer` on the adapter that can present this host's
    /// surface, so the compositor and the swapchain share one device.
    pub fn build_composer(&self) -> Result<FrameComposer, RenderError> {
        FrameComposer::new_on_adapter(&self.adapter)
    }

    /// The child preview HWND as an integer (`!Send`-safe crossing), for
    /// slot placement from other threads via [`place_child_slot`].
    pub fn child_hwnd(&self) -> isize {
        self.hwnd
    }

    /// `GetClientRect` of the child window in physical pixels.
    fn client_size(&self) -> (u32, u32) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(HWND(self.hwnd as *mut _), &mut rc);
        }
        (
            (rc.right - rc.left).max(0) as u32,
            (rc.bottom - rc.top).max(0) as u32,
        )
    }
}

impl SurfaceHost for WinPreviewSurfaceHost {
    fn size(&self) -> (u32, u32) {
        self.client_size()
    }

    fn resize(&mut self, width: u32, height: u32) {
        unsafe {
            let _ = SetWindowPos(
                HWND(self.hwnd as *mut _),
                Some(HWND_BOTTOM),
                0,
                0,
                width.max(1) as i32,
                height.max(1) as i32,
                SWP_NOMOVE | SWP_NOACTIVATE,
            );
        }
        self.configured = (0, 0); // surface reconfigures on the next frame
    }

    fn render_frame(
        &mut self,
        composer: &mut FrameComposer,
        input: &FrameInput,
    ) -> Result<(), RenderError> {
        let (w, h) = self.client_size();
        if w < 8 || h < 8 {
            return Ok(()); // slot not laid out yet; nothing to present
        }
        if self.configured != (w, h) {
            self.surface.configure(
                composer.device(),
                &wgpu::SurfaceConfiguration {
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    format: self.format,
                    width: w,
                    height: h,
                    present_mode: wgpu::PresentMode::AutoVsync,
                    alpha_mode: wgpu::CompositeAlphaMode::Auto,
                    view_formats: Vec::new(),
                    desired_maximum_frame_latency: 2,
                },
            );
            self.configured = (w, h);
        }
        let frame = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                self.configured = (0, 0); // reconfigure on the next frame
                return Ok(());
            }
            Err(e) => return Err(RenderError::Gpu(e.to_string())),
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        composer.compose_frame(&view, w, h, input, self.format)?;
        frame.present();
        Ok(())
    }

    fn readback_rgba(&mut self) -> Result<Vec<u8>, RenderError> {
        Err(RenderError::Unsupported(
            "live preview hosts do not expose readback; verify pixels offscreen".into(),
        ))
    }
}

impl Drop for WinPreviewSurfaceHost {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(HWND(self.hwnd as *mut _));
        }
    }
}

#[cfg(test)]
#[path = "host_windows_tests.rs"]
mod tests;
