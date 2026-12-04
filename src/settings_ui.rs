use std::{cell::RefCell, collections::VecDeque, path::PathBuf, rc::Rc};

use windows::{
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{
                EM_SETLIMITTEXT, EM_SETSEL, TBM_SETPOS, TBM_SETRANGEMAX, TBM_SETRANGEMIN,
                TBS_NOTICKS, TRACKBAR_CLASSW,
            },
            Input::KeyboardAndMouse::{EnableWindow, ReleaseCapture, SetCapture, SetFocus},
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PCWSTR, Result, w},
};

use crate::{
    displays::Display,
    parameters::{self, Parameter, Values},
    profiling::{RenderShare, RenderShares},
    renderer::PlacedWidget,
    settings::{EdgeOffset, WidgetOptions},
    ui::APP_COMMAND,
};

pub const MAP_CLASS: PCWSTR = w!("RustLiveWallpaper.DisplayMap");
pub const WORKSPACE_CLASS: PCWSTR = w!("RustLiveWallpaper.Workspace");
pub const EDITOR_CLASS: PCWSTR = w!("RustLiveWallpaper.Configuration");
pub const MAP_CHANGED: usize = 120;
pub const WORKSPACE_SCROLL: usize = 121;
pub const DESELECT_WIDGET: usize = 122;
pub const EDIT_CHANGED: usize = 123;
pub const EDIT_SAVE: usize = 124;
pub const EDIT_CANCEL: usize = 125;
pub const EDIT_TYPE_CHANGED: usize = 126;
pub const EDIT_TYPE: usize = 499;
const TBM_GETPOS: u32 = WM_USER;

pub fn control(
    parent: HWND,
    class: PCWSTR,
    label: PCWSTR,
    style: WINDOW_STYLE,
    id: usize,
) -> Result<HWND> {
    unsafe {
        let handle = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            label,
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | style,
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(id as *mut _)),
            Some(HINSTANCE(GetModuleHandleW(None)?.0)),
            None,
        )?;
        SendMessageW(
            handle,
            WM_SETFONT,
            Some(WPARAM(GetStockObject(DEFAULT_GUI_FONT).0 as usize)),
            Some(LPARAM(1)),
        );
        Ok(handle)
    }
}

pub fn place(window: HWND, x: i32, y: i32, width: i32, height: i32) {
    unsafe {
        let _ = MoveWindow(window, x, y, width.max(1), height.max(1), true);
    }
}

pub fn place_children(positions: &[(HWND, [i32; 4])]) {
    // A scroll or resize invalidates the old locations and the contents of the moved controls.
    // Let the caller repaint their common parent after all the new positions are in place.
    let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOCOPYBITS | SWP_NOREDRAW;
    unsafe {
        let moved = BeginDeferWindowPos(positions.len() as i32).and_then(|batch| {
            let batch = positions
                .iter()
                .try_fold(batch, |batch, &(window, [x, y, w, h])| {
                    DeferWindowPos(batch, window, None, x, y, w.max(1), h.max(1), flags)
                })?;
            EndDeferWindowPos(batch)
        });
        if moved.is_ok() {
            return;
        }
        for &(window, [x, y, w, h]) in positions {
            let _ = SetWindowPos(window, None, x, y, w.max(1), h.max(1), flags);
        }
    }
}

pub fn repaint_children(parent: HWND) {
    unsafe {
        let _ = RedrawWindow(
            Some(parent),
            None,
            None,
            RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN | RDW_UPDATENOW,
        );
    }
}

pub fn set_text(window: HWND, value: &str) {
    unsafe {
        let _ = SetWindowTextW(window, &HSTRING::from(value));
    }
}

pub fn post(window: HWND, command: usize, data: LPARAM) {
    unsafe {
        let _ = PostMessageW(Some(window), APP_COMMAND, WPARAM(command), data);
    }
}

pub unsafe extern "system" fn workspace_proc(
    window: HWND,
    message: u32,
    word: WPARAM,
    long: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_COMMAND => {
                return SendMessageW(
                    GetAncestor(window, GA_ROOT),
                    message,
                    Some(word),
                    Some(long),
                );
            }
            WM_VSCROLL => {
                SendMessageW(
                    GetAncestor(window, GA_ROOT),
                    APP_COMMAND,
                    Some(WPARAM(WORKSPACE_SCROLL)),
                    Some(LPARAM(word.0 as isize)),
                );
            }
            WM_MOUSEWHEEL => {
                let delta = (word.0 >> 16) as i16;
                SendMessageW(
                    GetAncestor(window, GA_ROOT),
                    APP_COMMAND,
                    Some(WPARAM(WORKSPACE_SCROLL)),
                    Some(LPARAM(isize::from(delta) << 16 | 0xffff)),
                );
            }
            WM_LBUTTONDOWN => {
                let _ = SetFocus(Some(window));
                post(GetAncestor(window, GA_ROOT), DESELECT_WIDGET, LPARAM(0));
            }
            _ => return DefWindowProcW(window, message, word, long),
        }
    }
    LRESULT(0)
}

pub struct MapScreen {
    pub display: Display,
    pub enabled: bool,
    pub effect: String,
    pub effect_folder: Option<PathBuf>,
    pub widgets: Vec<PlacedWidget>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct MapSelection {
    pub display: String,
    pub widget: std::path::PathBuf,
}

pub enum MapEvent {
    Select {
        display: Option<String>,
        widget: Option<MapSelection>,
    },
    Configure {
        display: String,
        widget: Option<MapSelection>,
    },
    Move {
        target: MapSelection,
        options: WidgetOptions,
    },
    Commit,
}

#[derive(Default)]
struct MapState {
    screens: Vec<MapScreen>,
    screen: Option<String>,
    selection: Option<MapSelection>,
    drag: Option<Drag>,
    events: VecDeque<MapEvent>,
    shares: Option<Rc<RenderShares>>,
}

struct Drag {
    target: MapSelection,
    at: POINT,
    options: WidgetOptions,
    last: WidgetOptions,
    was_selected: bool,
    moved: bool,
}

thread_local! {
    static MAP: RefCell<MapState> = RefCell::new(MapState::default());
}

pub fn update_map(
    window: HWND,
    screens: Vec<MapScreen>,
    screen: Option<String>,
    selection: Option<MapSelection>,
    shares: Option<Rc<RenderShares>>,
) {
    MAP.with_borrow_mut(|map| {
        map.screens = screens;
        map.screen = screen;
        map.selection = selection;
        map.shares = shares;
    });
    repaint(window);
}

pub fn map_events() -> VecDeque<MapEvent> {
    MAP.with_borrow_mut(|map| std::mem::take(&mut map.events))
}

fn repaint(window: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(window), None, false);
    }
}

pub unsafe extern "system" fn map_proc(
    window: HWND,
    message: u32,
    word: WPARAM,
    long: LPARAM,
) -> LRESULT {
    let point = POINT {
        x: long.0 as i16 as i32,
        y: (long.0 >> 16) as i16 as i32,
    };
    let mut bounds = RECT::default();
    unsafe {
        let _ = GetClientRect(window, &mut bounds);
        let root = GetAncestor(window, GA_ROOT);
        match message {
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(window, &mut paint);
                let buffered = CreateCompatibleDC(Some(dc));
                let bitmap = CreateCompatibleBitmap(dc, bounds.right, bounds.bottom);
                if buffered.is_invalid() || bitmap.is_invalid() {
                    MAP.with_borrow(|map| map.draw(dc, bounds));
                } else {
                    let previous = SelectObject(buffered, bitmap.into());
                    MAP.with_borrow(|map| map.draw(buffered, bounds));
                    let _ = BitBlt(
                        dc,
                        0,
                        0,
                        bounds.right,
                        bounds.bottom,
                        Some(buffered),
                        0,
                        0,
                        SRCCOPY,
                    );
                    SelectObject(buffered, previous);
                }
                let _ = DeleteObject(bitmap.into());
                let _ = DeleteDC(buffered);
                let _ = EndPaint(window, &paint);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_LBUTTONDOWN => {
                let _ = SetFocus(Some(window));
                if MAP.with_borrow_mut(|map| map.press(bounds, point)) {
                    SetCapture(window);
                }
                repaint(window);
                post(root, MAP_CHANGED, LPARAM(0));
            }
            WM_LBUTTONDBLCLK => {
                if MAP.with_borrow_mut(|map| map.configure_at(bounds, point)) {
                    repaint(window);
                    post(root, MAP_CHANGED, LPARAM(0));
                }
            }
            WM_MOUSEMOVE => {
                if MAP.with_borrow_mut(|map| map.drag(bounds, point)) {
                    repaint(window);
                    post(root, MAP_CHANGED, LPARAM(0));
                }
            }
            WM_LBUTTONUP | WM_CANCELMODE | WM_CAPTURECHANGED => {
                if message == WM_LBUTTONUP {
                    MAP.with_borrow_mut(|map| map.drag(bounds, point));
                }
                if MAP.with_borrow_mut(|map| map.release(message == WM_LBUTTONUP)) {
                    if message != WM_CAPTURECHANGED {
                        let _ = ReleaseCapture();
                    }
                    repaint(window);
                    post(root, MAP_CHANGED, LPARAM(0));
                }
            }
            WM_MOUSEWHEEL => {
                return SendMessageW(
                    GetParent(window).unwrap_or_default(),
                    message,
                    Some(word),
                    Some(long),
                );
            }
            WM_NCDESTROY => {
                MAP.with_borrow_mut(|map| *map = MapState::default());
                return DefWindowProcW(window, message, word, long);
            }
            _ => return DefWindowProcW(window, message, word, long),
        }
    }
    LRESULT(0)
}

impl MapState {
    fn hit_at(&self, bounds: RECT, point: POINT) -> Option<(&MapScreen, Option<&PlacedWidget>)> {
        let transform = Transform::fit(bounds, &self.screens)?;
        let screen = self
            .screens
            .iter()
            .find(|screen| contains(transform.rect(screen.display.bounds), point))?;
        let widget = screen.widgets.iter().rev().find(|placed| {
            placed.options.enabled && contains(transform.widget(screen, placed.options), point)
        });
        Some((screen, widget))
    }

    fn configure_at(&mut self, bounds: RECT, point: POINT) -> bool {
        let Some((screen, widget)) = self.hit_at(bounds, point) else {
            return false;
        };
        let display = screen.display.device.clone();
        let widget = widget.map(|placed| MapSelection {
            display: display.clone(),
            widget: placed.widget.folder.clone(),
        });
        self.screen = Some(display.clone());
        self.selection = widget.clone();
        self.events
            .push_back(MapEvent::Configure { display, widget });
        true
    }

    fn press(&mut self, bounds: RECT, point: POINT) -> bool {
        if let Some((screen, widget)) = self.hit_at(bounds, point) {
            let display = screen.display.device.clone();
            let selection = widget.map(|placed| MapSelection {
                display: screen.display.device.clone(),
                widget: placed.widget.folder.clone(),
            });
            if let Some((target, placed)) = selection.clone().zip(widget) {
                let was_selected = self.selection.as_ref() == Some(&target);
                let options = placed.options;
                self.drag = Some(Drag {
                    target,
                    at: point,
                    options,
                    last: options,
                    was_selected,
                    moved: false,
                });
            }
            self.screen = Some(display);
            self.selection = selection;
            self.events.push_back(MapEvent::Select {
                display: self.screen.clone(),
                widget: self.selection.clone(),
            });
            return self.drag.is_some();
        }
        self.selection = None;
        self.events.push_back(MapEvent::Select {
            display: None,
            widget: None,
        });
        false
    }

    fn drag(&mut self, bounds: RECT, point: POINT) -> bool {
        let Some(drag) = &mut self.drag else {
            return false;
        };
        let delta = [point.x - drag.at.x, point.y - drag.at.y];
        if !drag.moved && delta.into_iter().all(|value| value.abs() < 3) {
            return false;
        }
        let Some(transform) = Transform::fit(bounds, &self.screens) else {
            return false;
        };
        let Some(screen) = self
            .screens
            .iter_mut()
            .find(|screen| screen.display.device == drag.target.display)
        else {
            return false;
        };
        let mut options = drag.options;
        let size = screen.display.size();
        let bounds = drag.options.fitted(size);
        let peers: Vec<_> = screen
            .widgets
            .iter()
            .filter(|placed| placed.options.enabled && placed.widget.folder != drag.target.widget)
            .map(|placed| placed.options.fitted(size))
            .collect();
        let snap_distance = (8.0 / transform.scale).round() as i32;
        for axis in 0..2 {
            let origin =
                bounds[axis] as i32 + (f64::from(delta[axis]) / transform.scale).round() as i32;
            let snapped = snap(
                origin,
                bounds[axis + 2],
                size[axis],
                &peers,
                axis,
                snap_distance,
            );
            options.offset[axis] =
                EdgeOffset::nearest(snapped, size[axis].saturating_sub(bounds[axis + 2]));
        }
        drag.moved = true;
        if options == drag.last {
            return false;
        }
        if let Some(placed) = screen
            .widgets
            .iter_mut()
            .find(|placed| placed.widget.folder == drag.target.widget)
        {
            placed.options = options;
        }
        drag.last = options;
        if matches!(self.events.back(), Some(MapEvent::Move { .. })) {
            self.events.pop_back();
        }
        self.events.push_back(MapEvent::Move {
            target: drag.target.clone(),
            options,
        });
        true
    }

    fn release(&mut self, click: bool) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        if drag.moved {
            self.events.push_back(MapEvent::Commit);
        } else if click && drag.was_selected {
            self.selection = None;
            self.events.push_back(MapEvent::Select {
                display: self.screen.clone(),
                widget: None,
            });
        }
        true
    }

    fn draw(&self, dc: HDC, bounds: RECT) {
        unsafe {
            FillRect(dc, &bounds, GetSysColorBrush(COLOR_BTNFACE));
        }
        let Some(transform) = Transform::fit(bounds, &self.screens) else {
            return;
        };
        let line_height = unsafe {
            SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
            SetBkMode(dc, TRANSPARENT);
            let mut metrics = TEXTMETRICW::default();
            let _ = GetTextMetricsW(dc, &mut metrics);
            (metrics.tmHeight + metrics.tmExternalLeading + 1).max(14)
        };
        for screen in &self.screens {
            let rect = transform.rect(screen.display.bounds);
            let current = self.screen.as_deref() == Some(&screen.display.device);
            let fill = if screen.enabled {
                0x00553820
            } else {
                0x00f5f2ee
            };
            let outline = if current { 0x00ff7e38 } else { 0x00998f83 };
            paint_box(dc, rect, fill, outline);

            let widgets: Vec<_> = screen
                .widgets
                .iter()
                .filter(|placed| placed.options.enabled)
                .map(|placed| (placed, transform.widget(screen, placed.options)))
                .collect();
            let mut occupied: Vec<_> = widgets.iter().map(|(_, rect)| *rect).collect();
            let device = &screen.display.device;
            let pass = |folder: &std::path::Path| {
                self.shares
                    .as_ref()
                    .map_or_else(RenderShare::default, |shares| shares.pass(device, folder))
            };
            let inner = RECT {
                left: rect.left + 4,
                right: rect.right - 4,
                top: rect.top + 3,
                bottom: rect.bottom - 3,
            };
            for (placed, widget) in &widgets {
                let selected = self.selection.as_ref().is_some_and(|target| {
                    target.display == *device && target.widget == placed.widget.folder
                });
                paint_box(
                    dc,
                    *widget,
                    if selected { 0x00ffd494 } else { 0x00dfd6c7 },
                    if selected { 0x00fff4df } else { 0x00a19682 },
                );
                draw_map_text(dc, &placed.widget.name, *widget, 0x00342615);
            }
            if let Some(effect) = screen.effect_folder.as_ref().filter(|_| screen.enabled) {
                let total = self
                    .shares
                    .as_ref()
                    .map_or_else(RenderShare::default, |shares| shares.display(device));
                if let Some(summary) = draw_screen_summary(
                    dc,
                    inner,
                    screen,
                    total,
                    pass(effect),
                    line_height,
                    &occupied,
                ) {
                    occupied.push(summary);
                }
            } else {
                let name = screen.display.name();
                let caption = if screen.enabled {
                    "No effect"
                } else {
                    "Wallpaper off"
                };
                let title = if inner.bottom - inner.top >= line_height * 2 {
                    format!("{name} · {caption}")
                } else {
                    name
                };
                draw_map_text(
                    dc,
                    &title,
                    inner,
                    if screen.enabled {
                        0x00ffffff
                    } else {
                        0x00504840
                    },
                );
            }

            if screen.enabled {
                for (placed, widget) in widgets {
                    let mut label =
                        share_label(total_width(inner), dc, pass(&placed.widget.folder));
                    if widget.right - widget.left < text_width(dc, &placed.widget.name)
                        || widget.bottom - widget.top < line_height - 2
                    {
                        label = format!("{} · {label}", placed.widget.name);
                    }
                    let size = [text_width(dc, &label) + 2, line_height];
                    if let Some(area) = widget_caption(inner, widget, size, &occupied) {
                        draw_map_text(dc, &label, area, 0x00efd4a8);
                        occupied.push(area);
                    } else {
                        // Large widgets can leave no space around their bounds.
                        let area = RECT {
                            left: widget.left.max(inner.left),
                            top: (widget.bottom.min(inner.bottom) - line_height).max(inner.top),
                            right: widget.right.min(inner.right),
                            bottom: widget.bottom.min(inner.bottom),
                        };
                        if area.bottom - area.top == line_height
                            && total_width(area) >= size[0]
                            && occupied
                                .iter()
                                .all(|other| *other == widget || !overlaps(area, *other))
                        {
                            paint_box(dc, area, 0x00553820, 0x00553820);
                            draw_map_text(dc, &label, area, 0x00efd4a8);
                            occupied.push(area);
                        }
                    }
                }
            }
        }
    }
}

fn draw_screen_summary(
    dc: HDC,
    bounds: RECT,
    screen: &MapScreen,
    total: RenderShare,
    effect: RenderShare,
    line: i32,
    occupied: &[RECT],
) -> Option<RECT> {
    let height = bounds.bottom - bounds.top;
    if height < line || total_width(bounds) <= 0 {
        return None;
    }
    let name = screen.display.name();
    let combined = |name: &str, share| {
        let prefix = format!("{name} · ");
        let room = total_width(bounds) - text_width(dc, &prefix);
        let label = share_label(room, dc, share);
        if text_width(dc, &label) <= room {
            format!("{prefix}{label}")
        } else {
            label
        }
    };
    let lines = if height >= 4 * line {
        vec![
            (format!("{name} total"), 0x00ffffff),
            (share_label(total_width(bounds), dc, total), 0x00efd4a8),
            (screen.effect.clone(), 0x00ffffff),
            (share_label(total_width(bounds), dc, effect), 0x00efd4a8),
        ]
    } else if height >= 2 * line {
        vec![
            (combined(&name, total), 0x00ffffff),
            (combined(&screen.effect, effect), 0x00efd4a8),
        ]
    } else {
        vec![(combined(&name, total), 0x00ffffff)]
    };

    let gap = if lines.len() == 4 {
        (height - 4 * line).min(6)
    } else {
        0
    };
    let width = lines
        .iter()
        .map(|(text, _)| text_width(dc, text))
        .max()
        .unwrap_or(0)
        + 4;
    let width = width.min(total_width(bounds));
    let block_height = lines.len() as i32 * line + gap;
    let left = bounds.left + (total_width(bounds) - width) / 2;
    let preferred = bounds.top + (height - block_height) / 2;
    let rect_at = |top| RECT {
        left,
        right: left + width,
        top,
        bottom: top + block_height,
    };
    let area = std::iter::once(preferred)
        .chain(
            occupied
                .iter()
                .flat_map(|rect| [rect.top - block_height - 2, rect.bottom + 2]),
        )
        .map(|top| top.clamp(bounds.top, bounds.bottom - block_height))
        .map(rect_at)
        .filter(|area| occupied.iter().all(|other| !overlaps(*area, *other)))
        .min_by_key(|area| (area.top - preferred).abs())
        .unwrap_or_else(|| {
            let area = rect_at(preferred);
            paint_box(dc, area, 0x00553820, 0x00553820);
            area
        });

    let mut top = area.top;
    for (index, (text, color)) in lines.iter().enumerate() {
        if index == 2 {
            top += gap
        }
        draw_map_text(
            dc,
            text,
            RECT {
                top,
                bottom: top + line,
                ..area
            },
            *color,
        );
        top += line;
    }
    Some(area)
}

fn share_label(width: i32, dc: HDC, share: RenderShare) -> String {
    let pct = |share: Option<u8>| share.map_or_else(|| "—".into(), |number| format!("{number}%"));
    let cpu = pct(share.cpu);
    let gpu = pct(share.gpu);
    let full = format!("CPU {cpu} · GPU {gpu}");
    if text_width(dc, &full) <= width {
        full
    } else {
        format!("C {cpu} · G {gpu}")
    }
}

fn draw_map_text(dc: HDC, label: &str, mut bounds: RECT, color: u32) {
    if bounds.left < bounds.right && bounds.top < bounds.bottom {
        let mut text: Vec<_> = label.encode_utf16().collect();
        unsafe {
            SetTextColor(dc, COLORREF(color));
            DrawTextW(
                dc,
                &mut text,
                &mut bounds,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
    }
}

fn text_width(dc: HDC, text: &str) -> i32 {
    let mut size = SIZE::default();
    let text: Vec<_> = text.encode_utf16().collect();
    unsafe {
        let _ = GetTextExtentPoint32W(dc, &text, &mut size);
    }
    size.cx
}

fn total_width(rect: RECT) -> i32 {
    rect.right - rect.left
}

fn overlaps(a: RECT, b: RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

fn widget_caption(
    bounds: RECT,
    widget: RECT,
    [width, height]: [i32; 2],
    occupied: &[RECT],
) -> Option<RECT> {
    let width = width.min(total_width(bounds));
    if width <= 0 || height > bounds.bottom - bounds.top {
        return None;
    }
    let left = ((widget.left + widget.right - width) / 2).clamp(bounds.left, bounds.right - width);
    let top = ((widget.top + widget.bottom - height) / 2).clamp(bounds.top, bounds.bottom - height);
    [
        (left, widget.bottom + 2),
        (left, widget.top - height - 2),
        (widget.right + 3, top),
        (widget.left - width - 3, top),
    ]
    .into_iter()
    .map(|(left, top)| RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    })
    .find(|area| {
        area.left >= bounds.left
            && area.right <= bounds.right
            && area.top >= bounds.top
            && area.bottom <= bounds.bottom
            && occupied.iter().all(|other| !overlaps(*area, *other))
    })
}

fn paint_box(dc: HDC, rect: RECT, color: u32, border: u32) {
    unsafe {
        let fill = CreateSolidBrush(COLORREF(color));
        let outline = CreateSolidBrush(COLORREF(border));
        FillRect(dc, &rect, fill);
        FrameRect(dc, &rect, outline);
        let _ = DeleteObject(fill.into());
        let _ = DeleteObject(outline.into());
    }
}

fn contains(rect: RECT, point: POINT) -> bool {
    point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom
}

struct Transform {
    origin: [f64; 2],
    scale: f64,
}

impl Transform {
    fn fit(bounds: RECT, screens: &[MapScreen]) -> Option<Self> {
        let total = screens
            .iter()
            .map(|screen| screen.display.bounds)
            .reduce(|a, b| RECT {
                left: a.left.min(b.left),
                top: a.top.min(b.top),
                right: a.right.max(b.right),
                bottom: a.bottom.max(b.bottom),
            })?;
        let width = f64::from((total.right - total.left).max(1));
        let height = f64::from((total.bottom - total.top).max(1));
        let canvas = [
            f64::from(bounds.right - bounds.left),
            f64::from(bounds.bottom - bounds.top),
        ];
        let scale = ((canvas[0] - 20.0) / width)
            .min((canvas[1] - 20.0) / height)
            .max(0.0001);
        Some(Self {
            origin: [
                (canvas[0] - width * scale) / 2.0 - f64::from(total.left) * scale,
                (canvas[1] - height * scale) / 2.0 - f64::from(total.top) * scale,
            ],
            scale,
        })
    }

    fn rect(&self, rect: RECT) -> RECT {
        let x = |coordinate| (self.origin[0] + f64::from(coordinate) * self.scale).round() as i32;
        let y = |coordinate| (self.origin[1] + f64::from(coordinate) * self.scale).round() as i32;
        RECT {
            left: x(rect.left),
            top: y(rect.top),
            right: x(rect.right).max(x(rect.left) + 1),
            bottom: y(rect.bottom).max(y(rect.top) + 1),
        }
    }

    fn widget(&self, screen: &MapScreen, options: WidgetOptions) -> RECT {
        let [x, y, w, h] = options
            .fitted(screen.display.size())
            .map(|value| value as i32);
        let rect = screen.display.bounds;
        self.rect(RECT {
            left: rect.left + x,
            top: rect.top + y,
            right: rect.left + x + w,
            bottom: rect.top + y + h,
        })
    }
}

fn snap(
    origin: i32,
    length: u32,
    limit: u32,
    peers: &[[u32; 4]],
    axis: usize,
    threshold: i32,
) -> u32 {
    let far_wall = limit.saturating_sub(length) as i32;
    let origin = origin.clamp(0, far_wall);
    let length = length as i32;
    [0, far_wall]
        .into_iter()
        .chain(peers.iter().flat_map(|peer| {
            let first = peer[axis] as i32;
            let last = first + peer[axis + 2] as i32;
            [first, last, first - length, last - length]
        }))
        .filter(|edge| (0..=far_wall).contains(edge) && (origin - edge).abs() <= threshold)
        .min_by_key(|edge| (origin - edge).abs())
        .unwrap_or(origin) as u32
}

pub struct Field {
    label: String,
    value: InputValue,
    kind: InputKind,
}

impl Field {
    pub fn range(label: &str, value: i32, min: i32, max: i32, slider: bool) -> Self {
        Self {
            label: label.into(),
            value: InputValue::Number(value),
            kind: InputKind::Number { min, max, slider },
        }
    }

    pub fn offset(label: &str, value: EdgeOffset, limit: u32) -> Self {
        Self {
            label: label.into(),
            value: InputValue::Offset(value),
            kind: InputKind::Offset(limit),
        }
    }

    pub fn custom(parameters: &[Parameter], values: Values) -> impl Iterator<Item = Self> {
        parameters
            .iter()
            .zip(values)
            .map(|(parameter, value)| Self {
                label: parameter.label.clone(),
                value: InputValue::Number(value),
                kind: match &parameter.kind {
                    parameters::Kind::Integer { min, max } => InputKind::Number {
                        min: *min,
                        max: *max,
                        slider: *min >= 0 && *max <= 1000,
                    },
                    parameters::Kind::Toggle => InputKind::Toggle,
                    parameters::Kind::Choice(choices) => InputKind::Choice(choices.clone()),
                },
            })
    }
}

#[derive(Clone, Copy)]
pub enum InputValue {
    Number(i32),
    Offset(EdgeOffset),
}

#[derive(Clone)]
enum InputKind {
    Number { min: i32, max: i32, slider: bool },
    Offset(u32),
    Toggle,
    Choice(Vec<String>),
}

pub struct EditorType<'a> {
    pub label: &'a str,
    pub choices: &'a [String],
    pub selected: usize,
}

pub struct Editor {
    pub window: HWND,
    owner: HWND,
    kind: HWND,
    inputs: Vec<Input>,
    field_controls: Vec<HWND>,
    save: HWND,
    cancel: HWND,
    validation: HWND,
    dpi: i32,
}

struct Input {
    window: HWND,
    slider: Option<HWND>,
    kind: InputKind,
}

const EDIT_INPUT: usize = 500;
const EDIT_SLIDER: usize = 600;
const EDITOR_WIDTH: i32 = 500;
const EDITOR_STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_CLIPCHILDREN.0);
const EDITOR_EX_STYLE: WINDOW_EX_STYLE =
    WINDOW_EX_STYLE(WS_EX_DLGMODALFRAME.0 | WS_EX_CONTROLPARENT.0);

impl Editor {
    pub fn new(
        owner: HWND,
        title: &str,
        hint: &str,
        kind: EditorType<'_>,
        fields: &[Field],
        dpi: i32,
    ) -> Result<Self> {
        unsafe {
            let scale = |value| (value * dpi + 48) / 96;
            let mut frame = RECT {
                right: scale(EDITOR_WIDTH),
                bottom: scale(Self::height(fields)),
                ..Default::default()
            };
            AdjustWindowRectEx(&mut frame, EDITOR_STYLE, false, EDITOR_EX_STYLE)?;
            let mut parent = RECT::default();
            GetWindowRect(owner, &mut parent)?;
            let (w, h) = (frame.right - frame.left, frame.bottom - frame.top);
            let window = CreateWindowExW(
                EDITOR_EX_STYLE,
                EDITOR_CLASS,
                &HSTRING::from(title),
                EDITOR_STYLE,
                (parent.left + parent.right - w) / 2,
                (parent.top + parent.bottom - h) / 2,
                w,
                h,
                Some(owner),
                None,
                Some(HINSTANCE(GetModuleHandleW(None)?.0)),
                None,
            )?;
            let mut editor = Self {
                window,
                owner,
                dpi,
                kind: HWND::default(),
                inputs: Vec::new(),
                field_controls: Vec::new(),
                save: HWND::default(),
                cancel: HWND::default(),
                validation: HWND::default(),
            };
            let plain = WINDOW_STYLE::default();
            editor.control(
                w!("STATIC"),
                hint,
                plain,
                0,
                [16, 14, EDITOR_WIDTH - 32, 36],
            )?;
            editor.control(w!("STATIC"), kind.label, plain, 0, [16, 55, 147, 23])?;
            editor.kind = editor.control(
                w!("COMBOBOX"),
                "",
                combo_style(),
                EDIT_TYPE,
                [166, 50, EDITOR_WIDTH - 182, 230],
            )?;
            fill_picker(editor.kind, kind.choices, kind.selected);
            editor.validation = control(window, w!("STATIC"), w!(""), plain, 0)?;
            editor.save = control(
                window,
                w!("BUTTON"),
                w!("Save"),
                WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32),
                IDOK.0 as usize,
            )?;
            editor.cancel = control(
                window,
                w!("BUTTON"),
                w!("Cancel"),
                WS_TABSTOP,
                IDCANCEL.0 as usize,
            )?;
            editor.set_fields(fields)?;
            let _ = EnableWindow(owner, false);
            let _ = ShowWindow(window, SW_SHOW);
            if let Some(first) = editor.inputs.first() {
                let _ = SetFocus(Some(first.window));
                if matches!(first.kind, InputKind::Number { .. } | InputKind::Offset(_)) {
                    SendMessageW(first.window, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                }
            }
            Ok(editor)
        }
    }

    fn height(fields: &[Field]) -> i32 {
        161 + fields.len() as i32 * 34
    }

    fn scale(&self, value: i32) -> i32 {
        (value * self.dpi + 48) / 96
    }

    fn control(
        &self,
        class: PCWSTR,
        label: &str,
        style: WINDOW_STYLE,
        id: usize,
        rect: [i32; 4],
    ) -> Result<HWND> {
        let label = HSTRING::from(label);
        let child = control(self.window, class, PCWSTR(label.as_ptr()), style, id)?;
        self.position(child, rect);
        Ok(child)
    }

    fn position(&self, child: HWND, [x, y, w, h]: [i32; 4]) {
        place(
            child,
            self.scale(x),
            self.scale(y),
            self.scale(w),
            self.scale(h),
        );
    }

    pub fn set_fields(&mut self, fields: &[Field]) -> Result<()> {
        let plain = WINDOW_STYLE::default();
        unsafe {
            for child in self.field_controls.drain(..) {
                let _ = DestroyWindow(child);
            }
            self.inputs.clear();
            let height = Self::height(fields);
            let mut frame = RECT {
                right: self.scale(EDITOR_WIDTH),
                bottom: self.scale(height),
                ..Default::default()
            };
            AdjustWindowRectEx(&mut frame, EDITOR_STYLE, false, EDITOR_EX_STYLE)?;
            SetWindowPos(
                self.window,
                None,
                0,
                0,
                frame.right - frame.left,
                frame.bottom - frame.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
            for (index, field) in fields.iter().enumerate() {
                let y = 89 + index as i32 * 34;
                let label =
                    self.control(w!("STATIC"), &field.label, plain, 0, [16, y + 5, 145, 23])?;
                self.field_controls.push(label);
                let id = EDIT_INPUT + index;
                let mut slider = None;
                let window = match (&field.kind, field.value) {
                    (InputKind::Toggle, InputValue::Number(value)) => {
                        let check = self.control(
                            w!("BUTTON"),
                            "",
                            WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
                            id,
                            [166, y, 36, 25],
                        )?;
                        SendMessageW(check, BM_SETCHECK, Some(WPARAM(value as usize)), None);
                        check
                    }
                    (InputKind::Choice(choices), InputValue::Number(value)) => {
                        let picker = self.control(
                            w!("COMBOBOX"),
                            "",
                            combo_style(),
                            id,
                            [166, y, 315, 160],
                        )?;
                        fill_picker(picker, choices, value as usize);
                        picker
                    }
                    (
                        InputKind::Number {
                            min,
                            max,
                            slider: with_slider,
                        },
                        InputValue::Number(value),
                    ) => {
                        let edit = self.number(id, y, &value.to_string(), *min >= 0)?;
                        if *with_slider {
                            let bar = self.control(
                                TRACKBAR_CLASSW,
                                "",
                                WS_TABSTOP | WINDOW_STYLE(TBS_NOTICKS),
                                EDIT_SLIDER + index,
                                [269, y, 125, 26],
                            )?;
                            SendMessageW(
                                bar,
                                TBM_SETRANGEMIN,
                                Some(WPARAM(0)),
                                Some(LPARAM(*min as isize)),
                            );
                            SendMessageW(
                                bar,
                                TBM_SETRANGEMAX,
                                Some(WPARAM(0)),
                                Some(LPARAM(*max as isize)),
                            );
                            SendMessageW(
                                bar,
                                TBM_SETPOS,
                                Some(WPARAM(1)),
                                Some(LPARAM(value as isize)),
                            );
                            slider = Some(bar);
                            self.field_controls.push(bar);
                        }
                        let x = if *with_slider { 399 } else { 269 };
                        let hint = self.control(
                            w!("STATIC"),
                            &format!("{min}–{max}"),
                            plain,
                            0,
                            [x, y + 5, EDITOR_WIDTH - x - 15, 26],
                        )?;
                        self.field_controls.push(hint);
                        edit
                    }
                    (InputKind::Offset(_), InputValue::Offset(value)) => {
                        let edit = self.number(id, y, &value.to_string(), false)?;
                        let edges = if index == 0 {
                            "+ left / − right"
                        } else {
                            "+ top / − bottom"
                        };
                        let hint =
                            self.control(w!("STATIC"), edges, plain, 0, [269, y + 5, 215, 24])?;
                        self.field_controls.push(hint);
                        edit
                    }
                    _ => unreachable!("field kind and value match"),
                };
                self.field_controls.push(window);
                self.inputs.push(Input {
                    window,
                    slider,
                    kind: field.kind.clone(),
                });
            }
            self.position(self.validation, [16, height - 65, EDITOR_WIDTH - 32, 20]);
            self.position(self.save, [EDITOR_WIDTH - 204, height - 39, 90, 26]);
            self.position(self.cancel, [EDITOR_WIDTH - 106, height - 39, 90, 26]);
            // Keep the footer after all fields in the keyboard navigation order.
            SetWindowPos(
                self.save,
                Some(HWND_BOTTOM),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )?;
            SetWindowPos(
                self.cancel,
                Some(HWND_BOTTOM),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )?;
        }
        self.values();
        Ok(())
    }

    fn number(&self, id: usize, y: i32, value: &str, unsigned: bool) -> Result<HWND> {
        let style = WS_BORDER
            | WS_TABSTOP
            | WINDOW_STYLE(ES_AUTOHSCROLL as u32)
            | if unsigned {
                WINDOW_STYLE(ES_NUMBER as u32)
            } else {
                WINDOW_STYLE::default()
            };
        let input = self.control(w!("EDIT"), value, style, id, [166, y, 95, 25])?;
        unsafe {
            SendMessageW(input, EM_SETLIMITTEXT, Some(WPARAM(12)), None);
        }
        Ok(input)
    }

    pub fn values(&self) -> Option<Vec<InputValue>> {
        let values: Option<Vec<_>> = self.inputs.iter().map(Input::value).collect();
        let _ = unsafe { EnableWindow(self.save, values.is_some()) };
        set_text(
            self.validation,
            if values.is_some() {
                ""
            } else {
                "Enter values within the ranges shown."
            },
        );
        values
    }

    pub fn selected_type(&self) -> Option<usize> {
        selection(self.kind)
    }

    pub fn type_dropdown_open(&self) -> bool {
        unsafe {
            [self.kind]
                .into_iter()
                .chain(
                    self.inputs
                        .iter()
                        .filter(|input| matches!(input.kind, InputKind::Choice(_)))
                        .map(|input| input.window),
                )
                .any(|picker| SendMessageW(picker, CB_GETDROPPEDSTATE, None, None).0 != 0)
        }
    }
}

impl Input {
    fn value(&self) -> Option<InputValue> {
        unsafe {
            match &self.kind {
                InputKind::Toggle => {
                    return Some(InputValue::Number(
                        SendMessageW(self.window, BM_GETCHECK, None, None).0 as i32,
                    ));
                }
                InputKind::Choice(_) => {
                    return selection(self.window).map(|value| InputValue::Number(value as i32));
                }
                _ => {}
            }
            let mut buffer = [0u16; 13];
            let count = GetWindowTextW(self.window, &mut buffer);
            let text = String::from_utf16_lossy(&buffer[..count as usize]);
            match self.kind {
                InputKind::Offset(limit) => {
                    let offset = text.parse::<EdgeOffset>().ok()?;
                    let (EdgeOffset::Near(distance) | EdgeOffset::Far(distance)) = offset;
                    (distance <= limit).then_some(InputValue::Offset(offset))
                }
                InputKind::Number { min, max, .. } => {
                    let value: i32 = text.parse().ok()?;
                    if !(min..=max).contains(&value) {
                        return None;
                    }
                    if let Some(slider) = self.slider {
                        SendMessageW(
                            slider,
                            TBM_SETPOS,
                            Some(WPARAM(1)),
                            Some(LPARAM(value as isize)),
                        );
                    }
                    Some(InputValue::Number(value))
                }
                _ => unreachable!(),
            }
        }
    }
}

fn combo_style() -> WINDOW_STYLE {
    WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32)
}

fn fill_picker(window: HWND, choices: &[String], selected: usize) {
    unsafe {
        for label in choices {
            let label = HSTRING::from(label.as_str());
            SendMessageW(
                window,
                CB_ADDSTRING,
                None,
                Some(LPARAM(label.as_ptr() as isize)),
            );
        }
        SendMessageW(window, CB_SETCURSEL, Some(WPARAM(selected)), None);
    }
}

fn selection(window: HWND) -> Option<usize> {
    usize::try_from(unsafe { SendMessageW(window, CB_GETCURSEL, None, None) }.0).ok()
}

impl Drop for Editor {
    fn drop(&mut self) {
        unsafe {
            let _ = EnableWindow(self.owner, true);
            let _ = DestroyWindow(self.window);
        }
    }
}

pub unsafe extern "system" fn editor_proc(
    window: HWND,
    message: u32,
    word: WPARAM,
    long: LPARAM,
) -> LRESULT {
    unsafe {
        let command = match message {
            WM_CLOSE => EDIT_CANCEL,
            WM_HSCROLL if long.0 != 0 => {
                let slider = HWND(long.0 as *mut _);
                if let Ok(input) = GetDlgItem(Some(window), GetDlgCtrlID(slider) - 100) {
                    let position = SendMessageW(slider, TBM_GETPOS, None, None).0;
                    set_text(input, &position.to_string());
                }
                return LRESULT(0);
            }
            WM_COMMAND => {
                let id = word.0 & 0xffff;
                let notification = word.0 >> 16;
                match (id, notification) {
                    (id, 0) if id == IDOK.0 as usize => EDIT_SAVE,
                    (id, 0) if id == IDCANCEL.0 as usize => EDIT_CANCEL,
                    (EDIT_TYPE, code)
                        if code == CBN_SELCHANGE as usize || code == CBN_SELENDCANCEL as usize =>
                    {
                        EDIT_TYPE_CHANGED
                    }
                    (EDIT_INPUT..=507, code)
                        if matches!(code as u32, EN_CHANGE | BN_CLICKED)
                            || code == CBN_SELCHANGE as usize
                            || code == CBN_SELENDCANCEL as usize =>
                    {
                        EDIT_CHANGED
                    }
                    _ => return DefWindowProcW(window, message, word, long),
                }
            }
            _ => return DefWindowProcW(window, message, word, long),
        };
        if let Ok(owner) = GetWindow(window, GW_OWNER) {
            post(owner, command, LPARAM(window.0 as isize));
        }
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_resource_labels_stay_near_the_widget_and_inside_its_display() {
        let bounds = RECT {
            left: 30,
            top: 10,
            right: 310,
            bottom: 160,
        };
        let top_right = RECT {
            left: 269,
            top: 15,
            right: 306,
            bottom: 31,
        };
        let bottom_left = RECT {
            left: 35,
            top: 142,
            right: 78,
            bottom: 157,
        };
        let below = widget_caption(bounds, top_right, [106, 15], &[top_right]).unwrap();
        assert_eq!(below.top, top_right.bottom + 2);
        assert_eq!(below.right, bounds.right);
        let above = widget_caption(bounds, bottom_left, [106, 15], &[bottom_left]).unwrap();
        assert_eq!(above.bottom, bottom_left.top - 2);
        assert_eq!(above.left, bounds.left);
        let blocked = widget_caption(bounds, top_right, [106, 15], &[top_right, below]).unwrap();
        assert!(blocked.right < top_right.left);
    }

    #[test]
    fn drag_snaps_to_walls_and_both_edges_of_other_widgets() {
        let peers = [[80, 120, 100, 80]];
        assert_eq!(snap(6, 40, 250, &peers, 0, 8), 0);
        assert_eq!(snap(208, 40, 250, &peers, 0, 8), 210);
        assert_eq!(snap(44, 40, 250, &peers, 0, 8), 40);
        assert_eq!(snap(174, 40, 250, &peers, 0, 8), 180);
        assert_eq!(snap(110, 40, 250, &peers, 0, 8), 110);
    }

    #[test]
    fn choosing_or_dragging_widgets_selects_only_one_widget() {
        let (mut widgets, _) =
            crate::widgets::scan(std::path::Path::new(env!("CARGO_MANIFEST_DIR")));
        let clock = widgets.remove(0);
        let mut second = clock.clone();
        second.folder.set_file_name("second-widget");
        let display = |number: &str, left| Display {
            device: number.into(),
            number: number.into(),
            primary: number == "1",
            dpi: 96,
            bounds: RECT {
                left,
                top: 0,
                right: left + 400,
                bottom: 200,
            },
        };
        let placed = |widget, x| PlacedWidget {
            widget,
            options: WidgetOptions::from_rect(true, [x, 20, 60, 24], [400, 200]),
            parameters: [0; parameters::SLOTS],
        };
        let mut state = MapState {
            screens: vec![
                MapScreen {
                    display: display("1", 0),
                    enabled: true,
                    effect: "Aurora".into(),
                    effect_folder: Some("aurora".into()),
                    widgets: vec![placed(clock.clone(), 20), placed(second.clone(), 130)],
                },
                MapScreen {
                    display: display("2", 400),
                    enabled: true,
                    effect: "Ripples".into(),
                    effect_folder: Some("ripples".into()),
                    widgets: vec![placed(clock, 20)],
                },
            ],
            ..Default::default()
        };
        let bounds = RECT {
            left: 0,
            top: 0,
            right: 820,
            bottom: 220,
        };
        let point = |x, y| POINT { x, y };
        assert!(state.press(bounds, point(35, 35)));
        assert!(state.release(true));
        assert!(state.selection.is_some());
        assert!(state.press(bounds, point(35, 35)));
        state.release(true);
        assert!(state.selection.is_none());
        assert!(state.press(bounds, point(435, 35)));
        state.release(true);
        assert_eq!(state.selection.as_ref().unwrap().display, "2");
        assert!(state.press(bounds, point(145, 35)));
        assert_eq!(state.selection.as_ref().unwrap().widget, second.folder);
        assert!(state.drag(bounds, point(20, 180)));
        state.release(true);
        assert_eq!(
            state.screens[0].widgets[1].options.offset,
            [EdgeOffset::Near(0), EdgeOffset::Far(11)]
        );
        assert!(state.selection.is_some());
        assert!(!state.press(bounds, point(355, 160)));
        assert!(state.selection.is_none());
    }
}
