use std::mem::size_of;

use windows::{
    Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::Gdi::*,
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
                SetThreadDpiAwarenessContext,
            },
            WindowsAndMessaging::MONITORINFOF_PRIMARY,
        },
    },
    core::BOOL,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    pub device: String,
    pub number: String,
    pub bounds: RECT,
    pub primary: bool,
    pub dpi: u32,
}

impl Display {
    pub fn size(&self) -> [u32; 2] {
        [
            (self.bounds.right - self.bounds.left) as u32,
            (self.bounds.bottom - self.bounds.top) as u32,
        ]
    }

    pub fn name(&self) -> String {
        format!("Display {}", self.number)
    }

    pub fn label(&self) -> String {
        let primary = if self.primary { " (primary)" } else { "" };
        format!(
            "{}{primary}  —  {} × {}",
            self.name(),
            self.bounds.right - self.bounds.left,
            self.bounds.bottom - self.bounds.top
        )
    }
}

pub fn connected() -> Vec<Display> {
    let mut displays = Vec::new();
    unsafe {
        let previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM((&raw mut displays) as isize),
        );
        if !previous.0.is_null() {
            SetThreadDpiAwarenessContext(previous);
        }
    }
    displays.sort_by_key(|display: &Display| {
        (
            display.number.parse::<u32>().unwrap_or(u32::MAX),
            display.bounds.left,
        )
    });
    displays
}

unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) }.as_bool() {
        let displays = unsafe { &mut *(data.0 as *mut Vec<Display>) };
        let end = info
            .szDevice
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(info.szDevice.len());
        let device = String::from_utf16_lossy(&info.szDevice[..end]);
        let number = device
            .strip_prefix(r"\\.\DISPLAY")
            .map_or_else(|| (displays.len() + 1).to_string(), str::to_owned);
        let (mut dpi, mut vertical_dpi) = (96, 96);
        let _ =
            unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical_dpi) };
        displays.push(Display {
            device,
            number,
            bounds: info.monitorInfo.rcMonitor,
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            dpi: dpi.max(96),
        });
    }
    true.into()
}
