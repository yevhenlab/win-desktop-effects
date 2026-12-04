use windows::{
    Win32::{
        Foundation::{
            COLORREF, E_FAIL, ERROR_SUCCESS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT,
            SetLastError, WPARAM,
        },
        Graphics::Gdi::MapWindowPoints,
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, Error, PCWSTR, Result, w},
};

use crate::displays::Display;

pub const SURFACE_CLASS: PCWSTR = w!("RustLiveWallpaper.Surface");

pub struct DesktopSurface {
    window: HWND,
    insert_after: HWND,
    origin: POINT,
    pub width: u32,
    pub height: u32,
}

impl DesktopSurface {
    pub fn new(display: &Display) -> Result<Self> {
        unsafe {
            let (parent, insert_after) = find_wallpaper_layer()?;
            let mut origins = [POINT {
                x: display.bounds.left,
                y: display.bounds.top,
            }];
            SetLastError(ERROR_SUCCESS);
            let offset = MapWindowPoints(None, Some(parent), &mut origins);
            if offset == 0 && GetLastError() != ERROR_SUCCESS {
                return Err(Error::from_thread());
            }
            let [origin] = origins;
            let width = display.bounds.right - display.bounds.left;
            let height = display.bounds.bottom - display.bounds.top;
            let window = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                SURFACE_CLASS,
                w!("Live Wallpaper Surface"),
                WS_POPUP,
                0,
                0,
                width,
                height,
                None,
                None,
                Some(HINSTANCE(GetModuleHandleW(None)?.0)),
                None,
            )
            .map_err(|error| desktop_error("Create the rendering window", error))?;
            let surface = Self {
                window,
                insert_after,
                origin,
                width: width as u32,
                height: height as u32,
            };
            SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA)
                .map_err(|error| desktop_error("Set the desktop window opacity", error))?;
            // Create our window locally before attaching it to Explorer's window tree.
            SetLastError(ERROR_SUCCESS);
            if SetWindowLongPtrW(window, GWL_STYLE, WS_CHILD.0 as isize) == 0
                && GetLastError() != ERROR_SUCCESS
            {
                return Err(desktop_error(
                    "Set the rendering window style",
                    Error::from_thread(),
                ));
            }
            let attachment = SetParent(window, Some(parent));
            if GetAncestor(window, GA_PARENT) != parent {
                let error = attachment
                    .err()
                    .unwrap_or_else(|| Error::from_hresult(E_FAIL));
                return Err(desktop_error(
                    "Parent the rendering window to Explorer",
                    error,
                ));
            }
            Ok(surface)
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.window
    }

    pub fn description(&self) -> String {
        let layer = if self.insert_after == HWND_BOTTOM {
            "Explorer WorkerW"
        } else {
            "Explorer Progman, below the desktop icons"
        };
        format!(
            "Attached to {layer}. Surface {} × {}, origin ({}, {}).",
            self.width, self.height, self.origin.x, self.origin.y
        )
    }

    pub fn show(&self) -> Result<()> {
        unsafe {
            SetWindowPos(
                self.window,
                Some(self.insert_after),
                self.origin.x,
                self.origin.y,
                self.width as i32,
                self.height as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        }
    }
}

impl Drop for DesktopSurface {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}

unsafe fn find_wallpaper_layer() -> Result<(HWND, HWND)> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), PCWSTR::null()).map_err(|_| {
            Error::new(
                E_FAIL,
                "Explorer's Program Manager was not found on this desktop.",
            )
        })?;
        // Explorer's undocumented message prepares a distinct wallpaper layer.
        SendMessageTimeoutW(
            progman,
            0x052c,
            WPARAM(0x0d),
            LPARAM(1),
            SMTO_ABORTIFHUNG,
            1_000,
            None,
        );

        // The raised desktop places the icon view and wallpaper under Progman.
        if let Ok(icons) =
            FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), PCWSTR::null())
            && FindWindowExW(Some(progman), Some(icons), w!("WorkerW"), PCWSTR::null()).is_ok()
        {
            return Ok((progman, icons));
        }

        // The older layout hosts the wallpaper in the WorkerW behind the icon host.
        let mut worker = HWND::default();
        let _ = EnumWindows(Some(find_legacy_worker), LPARAM((&raw mut worker) as isize));
        if worker.is_invalid() {
            return Err(Error::new(
                E_FAIL,
                "Explorer's wallpaper layer could not be found.",
            ));
        }
        Ok((worker, HWND_BOTTOM))
    }
}

fn desktop_error(action: &str, error: Error) -> Error {
    if error.code().is_ok() {
        Error::new(
            E_FAIL,
            format!("{action} failed. Windows supplied no error code."),
        )
    } else {
        Error::new(error.code(), format!("{action}: {error}"))
    }
}

unsafe extern "system" fn find_legacy_worker(window: HWND, data: LPARAM) -> BOOL {
    unsafe {
        if FindWindowExW(Some(window), None, w!("SHELLDLL_DefView"), PCWSTR::null()).is_ok()
            && let Ok(worker) = FindWindowExW(None, Some(window), w!("WorkerW"), PCWSTR::null())
        {
            *(data.0 as *mut HWND) = worker;
            return false.into();
        }
        true.into()
    }
}

pub unsafe extern "system" fn surface_proc(
    window: HWND,
    message: u32,
    word: WPARAM,
    long: LPARAM,
) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        _ => unsafe { DefWindowProcW(window, message, word, long) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        effects,
        renderer::{RenderDevice, Renderer},
        widgets,
    };
    use std::rc::Rc;
    use windows::Win32::{
        Foundation::RECT,
        Graphics::{
            Dwm::DwmFlush,
            Gdi::{GetDC, GetPixel, ReleaseDC},
        },
    };

    #[test]
    #[ignore = "requires an interactive Windows Explorer desktop and a Direct3D device"]
    fn attaches_and_renders_on_the_explorer_desktop() {
        unsafe {
            let _ = SetProcessDPIAware();
            let class = WNDCLASSW {
                lpfnWndProc: Some(surface_proc),
                hInstance: HINSTANCE(GetModuleHandleW(None).unwrap().0),
                lpszClassName: SURFACE_CLASS,
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&class), 0);
        }
        let (catalog, _) = effects::scan(std::path::Path::new(env!("CARGO_MANIFEST_DIR")), 0);
        let find = |name: &str| {
            catalog
                .iter()
                .find(|effect| effect.name == name)
                .unwrap_or_else(|| panic!("Missing shipped effect {name}"))
        };
        let ripples = find("Ripples");
        let other_effects = [
            "Aurora",
            "Starfield",
            "Color Waves",
            "Jellyfish",
            "Solar Eclipse",
            "Lava Lamp",
            "Matrix Rain",
            "Slow Fire",
            "Sample: Ripple Shader",
            "Sample: Animated Image",
        ]
        .map(find);
        let primary = crate::displays::connected()
            .into_iter()
            .find(|display| display.primary)
            .expect("primary display");
        let surface = DesktopSurface::new(&primary).expect("create the desktop surface");
        let samples = unsafe { exposed_desktop_samples(&surface) };
        let before = unsafe { sample_screen(&samples) };
        let device = RenderDevice::new().expect("create the Direct3D device");
        let mut renderer = Renderer::for_display(
            Rc::clone(&device),
            surface.hwnd(),
            surface.width,
            surface.height,
        )
        .expect("create the Direct3D renderer");
        surface.show().expect("show the desktop surface");
        unsafe {
            assert!(IsWindowVisible(surface.hwnd()).as_bool());
            let mut bounds = RECT::default();
            GetWindowRect(surface.hwnd(), &mut bounds).expect("read the visible surface bounds");
            assert_eq!(
                (bounds.left, bounds.top, bounds.right, bounds.bottom),
                (0, 0, surface.width as i32, surface.height as i32)
            );
            if surface.insert_after != HWND_BOTTOM {
                assert_eq!(
                    GetWindow(surface.hwnd(), GW_HWNDPREV)
                        .expect("find the window above the shader"),
                    surface.insert_after,
                    "the desktop icons must be directly above the shader"
                );
            }
        }
        renderer
            .draw(0.0, ripples)
            .expect("present the first frame");
        let first = unsafe { wait_for_screen_change(&samples, &before) };
        renderer
            .draw(3.5, ripples)
            .expect("present a different animation frame");
        let second = unsafe { wait_for_screen_change(&samples, &first) };
        if !samples.is_empty() {
            assert!(
                before != first,
                "the first shader frame must change the exposed desktop"
            );
            assert!(
                first != second,
                "the next shader frame must visibly animate"
            );
            println!(
                "Verified visible desktop pixels at {} sample points",
                samples.len()
            );
        } else {
            println!("The desktop was covered. Skipping visible pixel comparisons.");
        }
        renderer
            .set_wallpaper_hidden(false)
            .expect("show the original wallpaper through the shader");
        renderer
            .draw(3.5, ripples)
            .expect("present the same frame with the wallpaper visible");
        let mut previous = unsafe { wait_for_screen_change(&samples, &second) };
        assert!(
            samples.is_empty() || second != previous,
            "the wallpaper toggle must visibly blend the existing background"
        );
        renderer.set_wallpaper_hidden(true).unwrap();
        for effect in other_effects {
            renderer
                .draw(3.5, effect)
                .expect("present the selected effect");
            let current = unsafe { wait_for_screen_change(&samples, &previous) };
            assert!(
                samples.is_empty() || previous != current,
                "{} must visibly change the wallpaper",
                effect.name
            );
            previous = current;
            if effect.name == "Color Waves" {
                renderer
                    .draw(4.2, effect)
                    .expect("present a later frame of the same effect");
                let later = unsafe { wait_for_screen_change(&samples, &previous) };
                assert!(
                    samples.is_empty() || previous != later,
                    "{} must continue animating",
                    effect.name
                );
                previous = later;
            }
        }
        // These shapes can move entirely behind open windows. Sample the render target.
        for effect in other_effects {
            let first = renderer.sample_frame(3.5, effect).unwrap();
            let next = renderer.sample_frame(4.2, effect).unwrap();
            assert_ne!(first, next, "{} must visibly animate", effect.name);
            if effect.name == "Jellyfish" {
                assert!(
                    first
                        .iter()
                        .any(|&[blue, _, red, _]| red > 65 && red > blue.saturating_mul(2)),
                    "The amber bell must be visible in the rendered frame."
                );
            }
        }
        let before = renderer.sample_frame(3.5, ripples).unwrap();
        let (mut widgets, _) = widgets::scan(std::path::Path::new(env!("CARGO_MANIFEST_DIR")));
        widgets.retain(|widget| widget.folder.ends_with("clock"));
        let clock = widgets.first().expect("shipped clock widget");
        let canvas = [surface.width as f32, surface.height as f32];
        let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(surface.hwnd()) };
        let [x, y, w, h] = clock.bounds(canvas, dpi.max(96) as f32 / 96.0);
        let region = Some([x, y, w, h].map(|coordinate| coordinate as usize));
        let plain = renderer
            .sample_frame_at(3.5, ripples, [12, 34, 56, 0], region)
            .unwrap();
        let errors = device.load_widgets(widgets);
        assert!(errors.is_empty(), "{errors:?}");
        let first = renderer
            .sample_frame_at(3.5, ripples, [12, 34, 56, 0], region)
            .unwrap();
        let later = renderer
            .sample_frame_at(3.5, ripples, [12, 34, 57, 0], region)
            .unwrap();
        let with_clock = renderer.sample_frame(3.5, ripples).unwrap();
        assert!(plain != first, "the clock must render over the effect");
        assert!(
            first != later,
            "local time must change the clock at fixed playback time"
        );
        let (mut widgets, _) = widgets::scan(std::path::Path::new(env!("CARGO_MANIFEST_DIR")));
        widgets.retain(|widget| widget.folder.ends_with("clock"));
        let placed = crate::renderer::PlacedWidget {
            widget: widgets.remove(0),
            options: crate::settings::WidgetOptions::from_rect(
                true,
                [x, y, w, h].map(|coordinate| coordinate as u32),
                [surface.width, surface.height],
            ),
            parameters: [0, 1, 0, 0],
        };
        renderer
            .configure(
                crate::settings::EffectOptions {
                    saturation: 0,
                    ..Default::default()
                },
                crate::parameters::resolve(&ripples.parameters, None),
                vec![placed.clone()],
            )
            .unwrap();
        let desaturated = renderer.sample_frame(3.5, ripples).unwrap();
        for (index, (a, b)) in before.iter().zip(&with_clock).enumerate() {
            let px = (surface.width as usize * (index % 31 + 1) / 32) as f32 + 0.5;
            let py = (surface.height as usize * (index / 31 + 1) / 32) as f32 + 0.5;
            if px < x || px >= x + w || py < y || py >= y + h {
                assert_eq!(a, b, "the widget must stay inside its viewport");
                let [blue, green, red, _] = desaturated[index];
                assert!(
                    blue.abs_diff(green) <= 1 && green.abs_diff(red) <= 1,
                    "saturation zero must make the wallpaper grayscale"
                );
            }
        }
        let matrix = find("Matrix Rain");
        let matrix_default = crate::parameters::resolve(&matrix.parameters, None);
        renderer
            .configure(Default::default(), matrix_default, vec![])
            .unwrap();
        let normal = renderer.sample_frame(3.5, matrix).unwrap();
        renderer
            .configure(Default::default(), [45, 180, 0, 0], vec![])
            .unwrap();
        assert_ne!(
            normal,
            renderer.sample_frame(3.5, matrix).unwrap(),
            "Matrix density and font controls must reach the shader"
        );

        let ripple_defaults = crate::parameters::resolve(&ripples.parameters, None);
        let mut custom_clock = placed.clone();
        custom_clock.parameters = [1, 0, 0, 0];
        renderer
            .configure(Default::default(), ripple_defaults, vec![custom_clock])
            .unwrap();
        let short = renderer
            .sample_frame_at(3.5, ripples, [23, 34, 56, 0], region)
            .unwrap();
        let next = renderer
            .sample_frame_at(3.5, ripples, [23, 34, 57, 0], region)
            .unwrap();
        assert_eq!(
            short, next,
            "hiding seconds must make the seconds value irrelevant"
        );
        renderer
            .configure(Default::default(), ripple_defaults, vec![placed])
            .unwrap();
        assert_ne!(
            short,
            renderer
                .sample_frame_at(3.5, ripples, [23, 34, 56, 0], region)
                .unwrap(),
            "time format and seconds controls must reach the clock shader"
        );

        let _ = device.begin_profile();
        renderer
            .draw_on_screen(3.5, ripples, Some(&primary.device))
            .unwrap();
        device.end_profile();
        let start = std::time::Instant::now();
        let samples = loop {
            renderer.draw(3.5, ripples).unwrap();
            if let Some(samples) = device.begin_profile() {
                device.end_profile();
                break samples;
            }
            assert!(
                start.elapsed().as_secs() < 6,
                "render timings did not become available"
            );
        };
        assert_eq!(
            samples.len(),
            2,
            "effect and clock must be measured separately"
        );
        assert!(
            samples
                .iter()
                .all(|pass| pass.display == primary.device && pass.cpu_ms >= 0.0)
        );
        assert!(samples[0].asset.ends_with("02-ripples"));
        assert!(samples[1].asset.ends_with("clock"));
        println!("Screen effect and clock timings: {samples:?}");

        let waves = find("Color Waves");
        for width in [100, 30] {
            renderer
                .configure(Default::default(), [5, width, 0, 0], vec![])
                .unwrap();
            let mut greatest_change = 0;
            for time in [0.0, 3.5, 7.3, 12.6, 21.4, 30.0, 51.2, 77.0] {
                let first = renderer.sample_frame(time, waves).unwrap();
                let next = renderer.sample_frame(time + 1.0 / 30.0, waves).unwrap();
                for (a, b) in first.iter().zip(&next) {
                    for (old, new) in a[..3].iter().zip(&b[..3]) {
                        greatest_change = greatest_change.max(old.abs_diff(*new));
                    }
                }
            }
            assert!(
                greatest_change <= 8,
                "Color Waves flashes between adjacent frames at {width}% width, changing by {greatest_change}/255"
            );
            println!(
                "Greatest Color Waves channel change at {width}% width: {greatest_change}/255"
            );
        }

        let window = surface.hwnd();
        drop(renderer);
        drop(surface);
        assert!(!unsafe { IsWindow(Some(window)).as_bool() });
    }

    unsafe fn exposed_desktop_samples(surface: &DesktopSurface) -> Vec<POINT> {
        unsafe {
            let shell = GetShellWindow();
            let mut samples = Vec::new();
            for column in 1..16 {
                for row in 1..16 {
                    let point = POINT {
                        x: surface.width as i32 * column / 16,
                        y: surface.height as i32 * row / 16,
                    };
                    let root = GetAncestor(WindowFromPoint(point), GA_ROOT);
                    let mut class = [0_u16; 32];
                    let length = GetClassNameW(root, &mut class) as usize;
                    let class = String::from_utf16_lossy(&class[..length]);
                    if root == shell || class == "WorkerW" {
                        samples.push(point);
                    }
                }
            }
            samples
        }
    }

    unsafe fn sample_screen(samples: &[POINT]) -> Vec<u32> {
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
            DwmFlush().expect("wait for the desktop compositor");
            let screen = GetDC(None);
            let pixels = samples
                .iter()
                .map(|point| GetPixel(screen, point.x, point.y).0)
                .collect();
            ReleaseDC(None, screen);
            pixels
        }
    }

    unsafe fn wait_for_screen_change(samples: &[POINT], previous: &[u32]) -> Vec<u32> {
        let mut pixels = unsafe { sample_screen(samples) };
        if samples.is_empty() {
            return pixels;
        }
        for _ in 0..12 {
            if pixels != previous {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(16));
            pixels = unsafe { sample_screen(samples) };
        }
        pixels
    }
}
