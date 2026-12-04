use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    mem::size_of,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU32, Ordering},
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{
            CloseHandle, E_FAIL, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND,
            LPARAM, LRESULT, RECT, WPARAM,
        },
        Graphics::Gdi::{
            COLOR_WINDOW, DEFAULT_GUI_FONT, GetDC, GetStockObject, GetTextMetricsW, HBRUSH,
            ReleaseDC, SelectObject, TEXTMETRICW,
        },
        System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{
            Controls::*,
            HiDpi::GetDpiForSystem,
            Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus, VK_ESCAPE, VK_TAB},
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
    core::{Error, HSTRING, PCWSTR, Result, w},
};

use crate::{
    desktop::{SURFACE_CLASS, surface_proc},
    displays::{self, Display},
    effects::{self, Effect},
    parameters::{self, Parameter, Values},
    performance::Monitor,
    playback::{Command, Event, Playback, Screen, Status},
    profiling::RenderShares,
    renderer::PlacedWidget,
    settings::{EffectOptions, Settings, WidgetOptions, asset_id},
    settings_ui::*,
    widgets::{self, Widget},
};

const SETTINGS_CLASS: PCWSTR = w!("RustLiveWallpaper.Settings.SingleInstance");
const INSTANCE_NAME: PCWSTR = w!("Local\\RustLiveWallpaper.Instance");
const TITLE: PCWSTR = w!("Live Wallpaper");
const TRAY_ICON: u32 = 1;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
const TRAY_CALLBACK: u32 = WM_APP + 1;
const TRAY_EVENT: u32 = WM_APP + 2;
pub const APP_COMMAND: u32 = WM_APP + 3;
const PLAYBACK_UPDATE: u32 = WM_APP + 4;
const PERFORMANCE_UPDATE: u32 = WM_APP + 5;
const START_STOP: usize = 101;
const PAUSE_RESUME: usize = 102;
const HIDE_WALLPAPER: usize = 103;
const OPEN_SETTINGS: usize = 104;
const EXIT: usize = 105;
const DESKTOP_CHANGED: usize = 106;
const TRAY_RECREATED: usize = 107;
const EFFECT: usize = 108;
const RELOAD_FILES: usize = 111;
const SCREEN: usize = 112;
const ENABLE_SCREEN: usize = 113;
const WIDGET: usize = 114;
const ADD_WIDGET: usize = 115;
const CONFIGURE_EFFECT: usize = 116;
const CONFIGURE_WIDGET: usize = 117;
const ACTIVITY_LOG: usize = 118;
const RESIZED: usize = 119;
const REMOVE_WIDGET: usize = 127;
const LOG_LINES: usize = 128;
const RIGHT_ALIGNED_STATIC: WINDOW_STYLE = WINDOW_STYLE(2);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

pub fn run() -> Result<()> {
    let Some(_instance_lock) = Instance::acquire()? else {
        return open_running_instance();
    };
    unsafe {
        let _ = SetProcessDPIAware();
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let icon = LoadIconW(None, IDI_APPLICATION)?;
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        if taskbar_created == 0 {
            return Err(Error::from_thread());
        }
        TASKBAR_CREATED.store(taskbar_created, Ordering::Relaxed);
        register_class(WNDCLASSW {
            lpfnWndProc: Some(settings_proc),
            hInstance: instance,
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as usize as _),
            lpszClassName: SETTINGS_CLASS,
            ..Default::default()
        })?;
        register_class(WNDCLASSW {
            lpfnWndProc: Some(surface_proc),
            hInstance: instance,
            lpszClassName: SURFACE_CLASS,
            ..Default::default()
        })?;

        let mut app = App::new(instance, icon)?;
        let window = app.window;
        app.playback = Some(Playback::start(window, PLAYBACK_UPDATE)?);
        match Monitor::start(window, PERFORMANCE_UPDATE) {
            Ok(monitor) => app.monitor = Some(monitor),
            Err(error) => {
                let _ = SetWindowTextW(app.performance_text, w!("App resource use · unavailable"));
                app.log
                    .add(format!("Could not start resource sampling: {error}"));
            }
        }
        app.add_tray_icon()?;
        app.log.add("Ready. Start renders on the checked displays.");
        let app = app.bind();
        app.borrow().open_settings();

        let mut message = MSG::default();
        loop {
            match GetMessageW(&mut message, None, 0, 0).0 {
                -1 => return Err(Error::from_thread()),
                0 => return Ok(()),
                _ => {}
            }
            if message.hwnd == window {
                match message.message {
                    TRAY_EVENT => {
                        let mut app = app.borrow_mut();
                        if !app.handle_tray_event(message.wParam, message.lParam) {
                            return Ok(());
                        }
                        app.update_playback();
                        app.update_performance();
                        continue;
                    }
                    PLAYBACK_UPDATE => {
                        app.borrow_mut().update_playback();
                        continue;
                    }
                    PERFORMANCE_UPDATE => {
                        app.borrow().update_performance();
                        continue;
                    }
                    _ => {}
                }
            }
            let keyboard_window = app
                .borrow()
                .editor
                .as_ref()
                .map_or(window, |config| config.editor.window);
            if keyboard_window != window
                && message.message == WM_KEYDOWN
                && message.wParam.0 == VK_ESCAPE.0 as usize
                && !app
                    .borrow()
                    .editor
                    .as_ref()
                    .is_some_and(|config| config.editor.type_dropdown_open())
            {
                app.borrow_mut()
                    .handle_command(EDIT_CANCEL, LPARAM(keyboard_window.0 as isize));
            } else if !IsWindowVisible(keyboard_window).as_bool()
                || !IsDialogMessageW(keyboard_window, &message).as_bool()
            {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            } else if keyboard_window == window
                && message.message == WM_KEYDOWN
                && message.wParam.0 == VK_TAB.0 as usize
            {
                app.borrow_mut().scroll_to_focus();
            }
        }
    }
}

struct Instance(HANDLE);

impl Instance {
    fn acquire() -> Result<Option<Self>> {
        unsafe {
            let handle = CreateMutexW(None, false, INSTANCE_NAME)?;
            let already_running = GetLastError() == ERROR_ALREADY_EXISTS;
            let instance = Self(handle);
            Ok((!already_running).then_some(instance))
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn open_running_instance() -> Result<()> {
    for _ in 0..50 {
        unsafe {
            if let Ok(window) = FindWindowW(SETTINGS_CLASS, PCWSTR::null()) {
                let mut process = 0;
                GetWindowThreadProcessId(window, Some(&mut process));
                if process != 0 {
                    let _ = AllowSetForegroundWindow(process);
                    if PostMessageW(Some(window), APP_COMMAND, WPARAM(OPEN_SETTINGS), LPARAM(0))
                        .is_ok()
                    {
                        return Ok(());
                    }
                }
            }
        }
        // The first process may still be creating its settings window.
        thread::sleep(Duration::from_millis(20));
    }
    Err(Error::new(
        E_FAIL,
        "Live Wallpaper is already running, but its settings window did not respond.",
    ))
}

struct App {
    window: HWND,
    start_stop: HWND,
    pause_resume: HWND,
    hide_wallpaper: HWND,
    reload: HWND,
    effect: HWND,
    configure_effect: HWND,
    widget: HWND,
    widget_action: HWND,
    configure_widget: HWND,
    screen: HWND,
    enable_screen: HWND,
    map: HWND,
    workspace: HWND,
    rows: Vec<(HWND, [i32; 4])>,
    scroll: i32,
    dpi: i32,
    log_expanded: bool,
    effects_root: PathBuf,
    effects: Vec<Effect>,
    effects_generation: u64,
    widgets: Vec<Widget>,
    status: HWND,
    performance_text: HWND,
    pass_shares: Rc<RenderShares>,
    displays: Vec<Display>,
    active_display: Option<String>,
    selected_widget: Option<MapSelection>,
    settings: Settings,
    editor: Option<Configuration>,
    log: LogPanel,
    tray: NOTIFYICONDATAW,
    playback: Option<Playback>,
    playback_status: Status,
    monitor: Option<Monitor>,
}

enum Draft {
    Effect {
        folder: PathBuf,
        options: EffectOptions,
        parameters: Values,
        edits: BTreeMap<PathBuf, (EffectOptions, Values)>,
    },
    Widget {
        original: PathBuf,
        target: MapSelection,
        options: WidgetOptions,
        parameters: Values,
        edits: BTreeMap<PathBuf, Values>,
    },
}

impl Draft {
    fn folder(&self) -> &PathBuf {
        match self {
            Self::Effect { folder, .. } => folder,
            Self::Widget { target, .. } => &target.widget,
        }
    }

    fn parameters(&self) -> Values {
        match self {
            Self::Effect { parameters, .. } | Self::Widget { parameters, .. } => *parameters,
        }
    }

    fn fields(&self, schema: &[Parameter], [width, height]: [u32; 2]) -> Vec<Field> {
        let mut fields = match self {
            Self::Effect { options, .. } => vec![
                Field::range("Speed (%)", options.speed as i32, 0, 300, true),
                Field::range("Brightness (%)", options.brightness as i32, 0, 200, true),
                Field::range("Saturation (%)", options.saturation as i32, 0, 200, true),
            ],
            Self::Widget { options, .. } => {
                let extent = |limit, current| match current {
                    crate::settings::EdgeOffset::Near(distance)
                    | crate::settings::EdgeOffset::Far(distance) => u32::max(limit, distance),
                };
                vec![
                    Field::offset(
                        "X (px)",
                        options.offset[0],
                        extent(width, options.offset[0]),
                    ),
                    Field::offset(
                        "Y (px)",
                        options.offset[1],
                        extent(height, options.offset[1]),
                    ),
                    Field::range(
                        "Width (px)",
                        options.size[0] as i32,
                        1,
                        width.max(options.size[0]) as i32,
                        false,
                    ),
                    Field::range(
                        "Height (px)",
                        options.size[1] as i32,
                        1,
                        height.max(options.size[1]) as i32,
                        false,
                    ),
                ]
            }
        };
        fields.extend(Field::custom(schema, self.parameters()));
        fields
    }

    fn update(&mut self, values: &[InputValue]) -> bool {
        use InputValue::{Number, Offset};
        let custom = |tail: &[InputValue], mut next: Values| {
            for (slot, field) in next.iter_mut().zip(tail) {
                if let Number(value) = *field {
                    *slot = value;
                }
            }
            next
        };
        match (self, values) {
            (
                Self::Effect {
                    options,
                    parameters,
                    ..
                },
                [
                    Number(speed),
                    Number(brightness),
                    Number(saturation),
                    tail @ ..,
                ],
            ) => {
                let next = EffectOptions {
                    speed: *speed as u32,
                    brightness: *brightness as u32,
                    saturation: *saturation as u32,
                };
                let values = custom(tail, *parameters);
                let changed = *options != next || *parameters != values;
                (*options, *parameters) = (next, values);
                changed
            }
            (
                Self::Widget {
                    options,
                    parameters,
                    ..
                },
                [Offset(x), Offset(y), Number(w), Number(h), tail @ ..],
            ) => {
                let next = WidgetOptions {
                    offset: [*x, *y],
                    size: [*w as u32, *h as u32],
                    ..*options
                };
                let values = custom(tail, *parameters);
                let changed = *options != next || *parameters != values;
                (*options, *parameters) = (next, values);
                changed
            }
            _ => false,
        }
    }
}

fn parameter_schema<'a>(
    effects: &'a [Effect],
    widgets: &'a [Widget],
    path: &std::path::Path,
) -> &'a [Parameter] {
    effects
        .iter()
        .find(|effect| effect.folder == path)
        .map(|effect| effect.parameters.as_slice())
        .or_else(|| {
            widgets
                .iter()
                .find(|widget| widget.folder == path)
                .map(|widget| widget.parameters.as_slice())
        })
        .unwrap_or_default()
}

struct Configuration {
    editor: Editor,
    screen: String,
    started_preview: bool,
    choices: Vec<PathBuf>,
    draft: Draft,
}

struct LogPanel {
    window: HWND,
    opened_at: Instant,
    lines: VecDeque<String>,
}

impl LogPanel {
    fn add(&mut self, message: impl AsRef<str>) {
        if self.lines.len() == LOG_LINES {
            self.lines.pop_front();
        }
        let seconds = self.opened_at.elapsed().as_secs_f32();
        self.lines
            .push_back(format!("[{seconds:7.3}s] {}\r\n", message.as_ref()));
        let contents: String = self.lines.iter().map(String::as_str).collect();
        unsafe {
            let _ = SetWindowTextW(
                self.window,
                &HSTRING::from(contents.trim_end_matches(['\r', '\n'])),
            );
        }
        self.scroll_to_end();
    }

    fn scroll_to_end(&self) {
        unsafe {
            let lines = SendMessageW(self.window, EM_GETLINECOUNT, None, None).0;
            SendMessageW(self.window, EM_LINESCROLL, None, Some(LPARAM(lines)));
        }
    }

    fn minimum_height(&self) -> i32 {
        unsafe {
            let dc = GetDC(Some(self.window));
            let previous = SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
            let mut metrics = TEXTMETRICW::default();
            let _ = GetTextMetricsW(dc, &mut metrics);
            SelectObject(dc, previous);
            ReleaseDC(Some(self.window), dc);
            3 * (metrics.tmHeight + metrics.tmExternalLeading).max(16) + 8
        }
    }
}

impl App {
    fn bind(self) -> Box<RefCell<Self>> {
        let window = self.window;
        let app = Box::new(RefCell::new(self));
        // Native controls can dispatch messages inside their own tracking loops.
        unsafe {
            SetWindowLongPtrW(
                window,
                GWLP_USERDATA,
                (&*app as *const RefCell<Self>) as isize,
            );
        }
        app
    }

    unsafe fn new(instance: HINSTANCE, icon: HICON) -> Result<Self> {
        let effects_root =
            effects::root().map_err(|error| Error::new(E_FAIL, error.to_string()))?;
        unsafe {
            if !InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_BAR_CLASSES,
            })
            .as_bool()
            {
                return Err(Error::from_thread());
            }
            let classes: [(PCWSTR, WNDPROC, WNDCLASS_STYLES); 3] = [
                (MAP_CLASS, Some(map_proc), CS_DBLCLKS),
                (
                    WORKSPACE_CLASS,
                    Some(workspace_proc),
                    WNDCLASS_STYLES::default(),
                ),
                (EDITOR_CLASS, Some(editor_proc), WNDCLASS_STYLES::default()),
            ];
            for (name, proc, style) in classes {
                if GetClassInfoW(Some(instance), name, &mut WNDCLASSW::default()).is_err() {
                    register_class(WNDCLASSW {
                        style,
                        lpfnWndProc: proc,
                        hInstance: instance,
                        hCursor: LoadCursorW(None, IDC_ARROW)?,
                        hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as usize as _),
                        lpszClassName: name,
                        ..Default::default()
                    })?;
                }
            }
            let dpi = GetDpiForSystem() as i32;
            let scale = |value| (value * dpi + 48) / 96;
            let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
            let ex_style = WS_EX_CONTROLPARENT;
            let mut bounds = RECT {
                right: scale(720),
                bottom: scale(667),
                ..Default::default()
            };
            AdjustWindowRectEx(&mut bounds, style, false, ex_style)?;
            let window = CreateWindowExW(
                ex_style,
                SETTINGS_CLASS,
                TITLE,
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                None,
                None,
                Some(instance),
                None,
            )?;
            let button = |label, id| control(window, w!("BUTTON"), label, WS_TABSTOP, id);
            let start_stop = button(w!("Start"), START_STOP)?;
            let pause_resume = button(w!("Pause"), PAUSE_RESUME)?;
            let reload = button(w!("Reload Files"), RELOAD_FILES)?;
            let check = WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32);
            let hide_wallpaper = control(
                window,
                w!("BUTTON"),
                w!("Hide Windows wallpaper while playing"),
                check,
                HIDE_WALLPAPER,
            )?;
            let status = control(
                window,
                w!("STATIC"),
                w!("Stopped"),
                WINDOW_STYLE::default(),
                0,
            )?;
            let workspace = CreateWindowExW(
                WS_EX_CONTROLPARENT,
                WORKSPACE_CLASS,
                w!("Wallpaper workspace"),
                WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                0,
                0,
                1,
                1,
                Some(window),
                None,
                Some(instance),
                None,
            )?;
            let mut rows = Vec::new();
            let mut row = |class, label, style, id, rect| -> Result<HWND> {
                let child = control(workspace, class, label, style, id)?;
                rows.push((child, rect));
                Ok(child)
            };
            let plain = WINDOW_STYLE::default();
            let combo = WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32);
            row(w!("STATIC"), w!("Display"), plain, 0, [16, 11, 105, 22])?;
            let screen = row(w!("COMBOBOX"), w!(""), combo, SCREEN, [125, 7, -16, 240])?;
            let enable_screen = row(
                w!("BUTTON"),
                w!("Play wallpaper on this display"),
                check,
                ENABLE_SCREEN,
                [125, 39, -16, 24],
            )?;
            let map = row(
                MAP_CLASS,
                w!("Connected displays and widgets"),
                WS_BORDER,
                0,
                [16, 73, -16, 236],
            )?;
            row(
                w!("STATIC"),
                w!(
                    "CPU and GPU percentages are shares across all displays. Double-click to configure. Drag widgets to snap them into place."
                ),
                plain,
                0,
                [16, 317, -16, 32],
            )?;
            row(w!("STATIC"), w!("Effect"), plain, 0, [16, 360, 105, 22])?;
            let effect = row(w!("COMBOBOX"), w!(""), combo, EFFECT, [125, 355, -153, 240])?;
            let configure_effect = row(
                w!("BUTTON"),
                w!("Configure effect…"),
                WS_TABSTOP,
                CONFIGURE_EFFECT,
                [-145, 354, 129, 28],
            )?;
            row(w!("STATIC"), w!("Widget"), plain, 0, [16, 399, 105, 22])?;
            let widget = row(w!("COMBOBOX"), w!(""), combo, WIDGET, [125, 394, -153, 220])?;
            let configure_widget = row(
                w!("BUTTON"),
                w!("Configure widget…"),
                WS_TABSTOP,
                CONFIGURE_WIDGET,
                [-145, 393, 129, 28],
            )?;
            let widget_action = row(
                w!("BUTTON"),
                w!("Add widget"),
                WS_TABSTOP,
                ADD_WIDGET,
                [125, 428, 129, 28],
            )?;
            let performance_text = control(
                window,
                w!("STATIC"),
                w!("App resource use · 10-minute average\r\nCollecting the first sample…"),
                RIGHT_ALIGNED_STATIC,
                0,
            )?;
            let log_window = control(
                window,
                w!("EDIT"),
                w!(""),
                WS_BORDER
                    | WS_TABSTOP
                    | WS_VSCROLL
                    | WINDOW_STYLE((ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32),
                ACTIVITY_LOG,
            )?;
            set_checked(hide_wallpaper, true);
            let mut tray = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: window,
                uID: TRAY_ICON,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
                uCallbackMessage: TRAY_CALLBACK,
                hIcon: icon,
                ..Default::default()
            };
            for (out, character) in tray.szTip.iter_mut().zip("Live Wallpaper".encode_utf16()) {
                *out = character;
            }
            let mut log = LogPanel {
                window: log_window,
                opened_at: Instant::now(),
                lines: VecDeque::new(),
            };
            let settings = Settings::load(&effects_root).unwrap_or_else(|error| {
                log.add(format!("Could not read saved settings: {error}"));
                Settings::default()
            });
            let mut app = Self {
                window,
                start_stop,
                pause_resume,
                hide_wallpaper,
                reload,
                effect,
                configure_effect,
                widget,
                widget_action,
                configure_widget,
                screen,
                enable_screen,
                map,
                workspace,
                rows,
                scroll: 0,
                dpi,
                log_expanded: false,
                effects_root,
                effects: Vec::new(),
                effects_generation: 0,
                widgets: Vec::new(),
                status,
                performance_text,
                pass_shares: Rc::default(),
                displays: Vec::new(),
                active_display: None,
                selected_widget: None,
                settings,
                editor: None,
                log,
                tray,
                playback: None,
                playback_status: Status::Stopped,
                monitor: None,
            };
            app.refresh_displays();
            app.reload_files()?;
            app.layout();
            Ok(app)
        }
    }

    fn add_tray_icon(&mut self) -> Result<()> {
        unsafe {
            if !Shell_NotifyIconW(NIM_ADD, &self.tray).as_bool() {
                return Err(Error::new(E_FAIL, "Windows could not add the tray icon."));
            }
            self.tray.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            if !Shell_NotifyIconW(NIM_SETVERSION, &self.tray).as_bool() {
                return Err(Error::new(
                    E_FAIL,
                    "Windows could not initialize the tray menu.",
                ));
            }
        }
        Ok(())
    }

    fn open_settings(&self) {
        unsafe {
            if let Some(config) = &self.editor {
                let _ = SetForegroundWindow(config.editor.window);
                return;
            }
            let _ = ShowWindow(self.window, SW_RESTORE);
            let _ = SetForegroundWindow(self.window);
        }
    }

    fn handle_tray_event(&mut self, position: WPARAM, event: LPARAM) -> bool {
        match event.0 as u32 & 0xffff {
            WM_CONTEXTMENU => {
                let x = position.0 as i16 as i32;
                let y = (position.0 >> 16) as i16 as i32;
                match unsafe { self.tray_menu(x, y) } {
                    Ok(EXIT) => return false,
                    Ok(OPEN_SETTINGS) => self.open_settings(),
                    Ok(_) => {}
                    Err(error) => show_error(Some(self.window), &error),
                }
            }
            NIN_SELECT | NIN_KEYSELECT => self.open_settings(),
            _ => {}
        }
        true
    }

    unsafe fn tray_menu(&self, x: i32, y: i32) -> Result<usize> {
        unsafe {
            let menu = CreatePopupMenu()?;
            let result = (|| {
                AppendMenuW(menu, MF_STRING, OPEN_SETTINGS, w!("Open Settings"))?;
                AppendMenuW(menu, MF_STRING, EXIT, w!("Exit"))?;
                let _ = SetForegroundWindow(self.window);
                let choice = TrackPopupMenu(
                    menu,
                    TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                    x,
                    y,
                    None,
                    self.window,
                    None,
                );
                let _ = PostMessageW(Some(self.window), WM_NULL, WPARAM(0), LPARAM(0));
                Ok(choice.0 as usize)
            })();
            let _ = DestroyMenu(menu);
            result
        }
    }

    fn handle_command(&mut self, command: usize, data: LPARAM) {
        let result = match command {
            START_STOP if self.playback_status != Status::Stopped => self.send(Command::Stop),
            START_STOP => self.start(),
            OPEN_SETTINGS => {
                self.open_settings();
                self.layout();
                Ok(())
            }
            PAUSE_RESUME => self.send(Command::TogglePause),
            HIDE_WALLPAPER => self.send(Command::HideWallpaper(self.wallpaper_hidden())),
            EFFECT => self.assign_effect(),
            WIDGET => {
                self.selected_widget = self
                    .active_display
                    .clone()
                    .zip(
                        selection(self.widget)
                            .and_then(|index| index.checked_sub(1))
                            .and_then(|index| self.widgets.get(index)),
                    )
                    .map(|(display, widget)| MapSelection {
                        display,
                        widget: widget.folder.clone(),
                    });
                self.refresh_workspace();
                Ok(())
            }
            SCREEN => {
                self.active_display = selection(self.screen)
                    .and_then(|index| self.displays.get(index))
                    .map(|display| display.device.clone());
                self.selected_widget = None;
                self.refresh_workspace();
                Ok(())
            }
            ENABLE_SCREEN => {
                if let Some(display) = &self.active_display {
                    self.settings
                        .screens
                        .entry(display.clone())
                        .or_default()
                        .enabled = Some(checked(self.enable_screen));
                }
                self.commit_workspace()
            }
            ADD_WIDGET | REMOVE_WIDGET => self.set_widget_enabled(command == ADD_WIDGET),
            MAP_CHANGED => self.handle_map_events(),
            DESELECT_WIDGET => {
                self.selected_widget = None;
                self.refresh_workspace();
                Ok(())
            }
            CONFIGURE_EFFECT | CONFIGURE_WIDGET => self.open_editor(command == CONFIGURE_WIDGET),
            EDIT_CHANGED | EDIT_TYPE_CHANGED | EDIT_SAVE | EDIT_CANCEL => {
                self.handle_editor(command, data)
            }
            RELOAD_FILES => self.reload_files(),
            ACTIVITY_LOG => {
                let expanded = data.0 != 0;
                if expanded != self.log_expanded {
                    self.log_expanded = expanded;
                    self.layout();
                    if !expanded {
                        self.log.scroll_to_end();
                    }
                }
                Ok(())
            }
            RESIZED => {
                self.layout();
                Ok(())
            }
            WORKSPACE_SCROLL => {
                self.scroll_workspace(data);
                Ok(())
            }
            DESKTOP_CHANGED => {
                self.log.add("Display configuration changed.");
                self.refresh_displays();
                self.refresh_workspace();
                self.sync_screens()
            }
            TRAY_RECREATED => {
                self.log.add("Explorer recreated the tray.");
                self.send(Command::Stop).and_then(|()| self.add_tray_icon())
            }
            _ => return,
        };
        if let Err(error) = result {
            self.log.add(format!("Error: {error}"));
            let owner = self
                .editor
                .as_ref()
                .map_or(self.window, |config| config.editor.window);
            show_error(Some(owner), &error);
        }
    }

    fn scale(&self, value: i32) -> i32 {
        (value * self.dpi + 48) / 96
    }

    fn layout(&mut self) {
        let mut bounds = RECT::default();
        unsafe {
            let _ = GetClientRect(self.window, &mut bounds);
        }
        let width = bounds.right;
        let height = bounds.bottom;
        if width == 0 || height == 0 {
            return;
        }
        let s = |value| self.scale(value);
        let minimum_log_height = self.log.minimum_height();
        let log_height = if self.log_expanded {
            minimum_log_height.max((height / 3).min(s(290)))
        } else {
            minimum_log_height
        };
        let log_y = height - log_height;
        let workspace_y = s(80);
        place_children(&[
            (self.start_stop, [s(16), s(12), s(89), s(30)]),
            (self.pause_resume, [s(113), s(12), s(89), s(30)]),
            (self.reload, [s(210), s(12), s(107), s(30)]),
            (self.status, [s(16), s(49), s(72), s(20)]),
            (self.hide_wallpaper, [s(91), s(45), s(226), s(24)]),
            (
                self.performance_text,
                [s(331), s(14), width - s(347), s(66)],
            ),
            (self.log.window, [0, log_y, width, log_height]),
            (self.workspace, [0, workspace_y, width, log_y - workspace_y]),
        ]);
        self.layout_workspace();
        repaint_children(self.window);
    }

    fn layout_workspace(&mut self) {
        let mut bounds = RECT::default();
        unsafe {
            let _ = GetClientRect(self.workspace, &mut bounds);
        }
        let workspace_height = bounds.bottom;
        let content_height = self.scale(467);
        self.scroll = self
            .scroll
            .clamp(0, (content_height - workspace_height).max(0));
        unsafe {
            let scroll = SCROLLINFO {
                cbSize: size_of::<SCROLLINFO>() as u32,
                fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
                nMin: 0,
                nMax: content_height - 1,
                nPage: workspace_height as u32,
                nPos: self.scroll,
                ..Default::default()
            };
            SetScrollInfo(self.workspace, SB_VERT, &scroll, false);
            let _ = GetClientRect(self.workspace, &mut bounds);
        }
        let positions: Vec<_> = self
            .rows
            .iter()
            .map(|&(window, [x, y, w, h])| {
                let left = if x < 0 {
                    bounds.right - self.scale(-x)
                } else {
                    self.scale(x)
                };
                let width = if w < 0 {
                    bounds.right - left - self.scale(-w)
                } else {
                    self.scale(w)
                };
                (
                    window,
                    [left, self.scale(y) - self.scroll, width, self.scale(h)],
                )
            })
            .collect();
        place_children(&positions);
    }

    fn scroll_workspace(&mut self, data: LPARAM) {
        let mut info = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_ALL,
            ..Default::default()
        };
        if unsafe { GetScrollInfo(self.workspace, SB_VERT, &mut info) }.is_err() {
            return;
        }
        let change = self.scale(42);
        let scroll = match SCROLLBAR_COMMAND(data.0 as i32 & 0xffff) {
            SB_LINEUP => self.scroll - change,
            SB_LINEDOWN => self.scroll + change,
            SB_PAGEUP => self.scroll - info.nPage as i32,
            SB_PAGEDOWN => self.scroll + info.nPage as i32,
            SB_TOP => 0,
            SB_BOTTOM => info.nMax,
            SB_THUMBTRACK | SB_THUMBPOSITION => ((data.0 >> 16) & 0xffff) as i32,
            SCROLLBAR_COMMAND(0xffff) => {
                self.scroll - ((data.0 >> 16) as i16 as i32) * change / 120
            }
            _ => return,
        }
        .clamp(0, (info.nMax + 1 - info.nPage as i32).max(0));
        self.set_scroll(scroll);
    }

    fn set_scroll(&mut self, scroll: i32) {
        if self.scroll != scroll {
            self.scroll = scroll;
            self.layout_workspace();
            repaint_children(self.workspace);
        }
    }

    fn scroll_to_focus(&mut self) {
        let focused = unsafe { GetFocus() };
        if let Some((_, [_, y, _, _])) = self.rows.iter().find(|(window, _)| *window == focused) {
            let mut bounds = RECT::default();
            let _ = unsafe { GetClientRect(self.workspace, &mut bounds) };
            let top = self.scale(*y);
            let bottom = top + self.scale(30);
            let scroll = self.scroll.max(bottom - bounds.bottom).min(top);
            self.set_scroll(scroll);
        }
    }

    fn display_enabled(&self, display: &Display) -> bool {
        self.settings
            .screens
            .get(&display.device)
            .and_then(|screen| screen.enabled)
            .unwrap_or(display.primary)
    }

    fn active_screen(&self) -> Option<&Display> {
        self.displays
            .iter()
            .find(|display| self.active_display.as_ref() == Some(&display.device))
    }

    fn assigned_effect(&self, display: &Display) -> Option<&Effect> {
        if let Some(config) = &self.editor
            && config.screen == display.device
            && let Draft::Effect { folder, .. } = &config.draft
        {
            return self.effects.iter().find(|effect| &effect.folder == folder);
        }
        self.settings
            .screens
            .get(&display.device)
            .and_then(|screen| {
                self.effects
                    .iter()
                    .find(|effect| asset_id(&self.effects_root, &effect.folder) == screen.effect)
            })
            .or(self.effects.first())
    }

    fn effect_options(&self, display: &Display, id: &str) -> EffectOptions {
        if let Some(config) = &self.editor
            && config.screen == display.device
            && let Draft::Effect {
                folder, options, ..
            } = &config.draft
            && asset_id(&self.effects_root, folder) == id
        {
            return *options;
        }
        self.saved_effect_options(&display.device, id)
    }

    fn saved_effect_options(&self, device: &str, id: &str) -> EffectOptions {
        self.settings
            .screens
            .get(device)
            .and_then(|screen| screen.effects.get(id))
            .copied()
            .unwrap_or_default()
    }

    fn widget_options(&self, display: &Display, widget: &Widget) -> WidgetOptions {
        let saved = self.saved_widget_options(display, widget);
        if let Some(config) = &self.editor
            && config.screen == display.device
            && let Draft::Widget {
                original,
                target,
                options,
                ..
            } = &config.draft
        {
            if target.widget == widget.folder {
                return WidgetOptions {
                    enabled: true,
                    ..*options
                };
            }
            if *original == widget.folder {
                return WidgetOptions {
                    enabled: false,
                    ..saved
                };
            }
        }
        saved
    }

    fn saved_widget_options(&self, display: &Display, widget: &Widget) -> WidgetOptions {
        let id = asset_id(&self.effects_root, &widget.folder);
        let saved = self
            .settings
            .screens
            .get(&display.device)
            .and_then(|screen| screen.widgets.get(&id));
        let enabled = saved.map_or(widget.enabled_by_default, |saved| saved.enabled);
        saved
            .filter(|saved| !saved.size.contains(&0))
            .copied()
            .unwrap_or_else(|| {
                WidgetOptions::from_rect(
                    enabled,
                    widget
                        .bounds(
                            display.size().map(|dimension| dimension as f32),
                            display.dpi as f32 / 96.0,
                        )
                        .map(|coordinate| coordinate as u32),
                    display.size(),
                )
            })
    }

    fn saved_parameters(
        &self,
        device: &str,
        path: &std::path::Path,
        schema: &[Parameter],
    ) -> Values {
        let id = asset_id(&self.effects_root, path);
        parameters::resolve(
            schema,
            self.settings
                .screens
                .get(device)
                .and_then(|screen| screen.parameters.get(&id)),
        )
    }

    fn placed_widgets(&self, display: &Display) -> Vec<PlacedWidget> {
        self.widgets
            .iter()
            .map(|widget| PlacedWidget {
                widget: widget.clone(),
                options: self.widget_options(display, widget),
                parameters: match self
                    .editor
                    .as_ref()
                    .filter(|editor| editor.screen == display.device)
                    .map(|editor| &editor.draft)
                {
                    Some(Draft::Widget {
                        target, parameters, ..
                    }) if target.widget == widget.folder => *parameters,
                    _ => self.saved_parameters(&display.device, &widget.folder, &widget.parameters),
                },
            })
            .collect()
    }

    fn renders_on(&self, display: &Display) -> bool {
        if let Some(config) = &self.editor {
            if config.screen == display.device {
                return true;
            }
            if config.started_preview {
                return false;
            }
        }
        self.display_enabled(display)
    }

    fn screens(&self) -> Vec<Screen> {
        self.displays
            .iter()
            .filter_map(|display| {
                if !self.renders_on(display) {
                    return None;
                }
                let effect = self.assigned_effect(display)?;
                Some(Screen {
                    display: display.clone(),
                    effect: effect.clone(),
                    options: self
                        .effect_options(display, &asset_id(&self.effects_root, &effect.folder)),
                    parameters: match self
                        .editor
                        .as_ref()
                        .filter(|editor| editor.screen == display.device)
                        .map(|editor| &editor.draft)
                    {
                        Some(Draft::Effect { parameters, .. }) => *parameters,
                        _ => self.saved_parameters(
                            &display.device,
                            &effect.folder,
                            &effect.parameters,
                        ),
                    },
                    widgets: self.placed_widgets(display),
                })
            })
            .collect()
    }

    fn update_map(&self) {
        let screens: Vec<_> = self
            .displays
            .iter()
            .map(|display| {
                let effect = self.assigned_effect(display);
                MapScreen {
                    display: display.clone(),
                    enabled: self.renders_on(display),
                    effect: effect.map_or(String::new(), |effect| effect.name.clone()),
                    effect_folder: effect.map(|effect| effect.folder.clone()),
                    widgets: self.placed_widgets(display),
                }
            })
            .collect();
        let selection = match self.editor.as_ref().map(|config| &config.draft) {
            Some(Draft::Widget { target, .. }) => Some(target.clone()),
            _ => self.selected_widget.clone(),
        };
        let passes = screens
            .iter()
            .filter(|screen| screen.enabled && screen.effect_folder.is_some())
            .flat_map(|screen| {
                screen
                    .effect_folder
                    .iter()
                    .chain(
                        screen
                            .widgets
                            .iter()
                            .filter(|widget| widget.options.enabled)
                            .map(|widget| &widget.widget.folder),
                    )
                    .map(|asset| (screen.display.device.as_str(), asset.as_path()))
            });
        let shares = (self.playback_status != Status::Stopped && self.pass_shares.matches(passes))
            .then(|| Rc::clone(&self.pass_shares));
        update_map(
            self.map,
            screens,
            self.active_display.clone(),
            selection,
            shares,
        );
    }

    fn refresh_displays(&mut self) {
        self.displays = displays::connected();
        if self.active_screen().is_none() {
            self.active_display = self
                .displays
                .iter()
                .find(|display| display.primary)
                .or(self.displays.first())
                .map(|display| display.device.clone());
            self.selected_widget = None;
        }
        fill_combo(self.screen, self.displays.iter().map(Display::label));
    }

    fn refresh_workspace(&self) {
        let active = self.active_screen();
        select(
            self.screen,
            self.displays
                .iter()
                .position(|display| Some(display) == active),
        );
        set_checked(
            self.enable_screen,
            active.is_some_and(|display| self.display_enabled(display)),
        );
        let effect = active.and_then(|display| self.assigned_effect(display));
        select(
            self.effect,
            self.effects.iter().position(|item| Some(item) == effect),
        );
        let widget = self.selected_widget.as_ref().and_then(|target| {
            self.widgets
                .iter()
                .position(|widget| widget.folder == target.widget)
        });
        select(self.widget, Some(widget.map_or(0, |index| index + 1)));
        let widget_visible = active.zip(widget).is_some_and(|(display, index)| {
            self.widget_options(display, &self.widgets[index]).enabled
        });
        let (label, command) = if widget_visible {
            (w!("Remove widget"), REMOVE_WIDGET)
        } else {
            (w!("Add widget"), ADD_WIDGET)
        };
        unsafe {
            let _ = EnableWindow(self.enable_screen, active.is_some());
            let _ = EnableWindow(self.effect, effect.is_some());
            let _ = EnableWindow(self.configure_effect, effect.is_some());
            let _ = EnableWindow(self.widget, active.is_some() && !self.widgets.is_empty());
            // The button sends the action it displayed, even if two clicks are queued together.
            SetWindowLongPtrW(self.widget_action, GWLP_ID, command as isize);
            let _ = SetWindowTextW(self.widget_action, label);
            let _ = EnableWindow(self.widget_action, active.is_some() && widget.is_some());
            let _ = EnableWindow(
                self.configure_widget,
                active.is_some() && widget.is_some() && effect.is_some(),
            );
        }
        self.update_map();
        self.refresh_controls();
    }

    fn reload_files(&mut self) -> Result<()> {
        self.effects_generation += 1;
        let (effects, messages) = effects::scan(&self.effects_root, self.effects_generation);
        self.effects = effects;
        fill_combo(
            self.effect,
            self.effects.iter().map(|effect| effect.name.clone()),
        );
        for message in messages {
            self.log.add(message);
        }
        let (widgets, messages) = widgets::scan(&self.effects_root);
        self.widgets = widgets;
        fill_combo(
            self.widget,
            std::iter::once("Select a widget…".into())
                .chain(self.widgets.iter().map(|widget| widget.name.clone())),
        );
        if self.selected_widget.as_ref().is_some_and(|selected| {
            self.widgets
                .iter()
                .all(|widget| widget.folder != selected.widget)
        }) {
            self.selected_widget = None;
        }
        for message in messages {
            self.log.add(message);
        }
        self.log.add(format!(
            "Found {} effects and {} widgets.",
            self.effects.len(),
            self.widgets.len()
        ));
        self.refresh_workspace();
        if self.playback_status != Status::Stopped {
            self.send(Command::Widgets(self.widgets.clone()))?;
            self.sync_screens()?;
        }
        Ok(())
    }

    fn assign_effect(&mut self) -> Result<()> {
        if let Some((display, effect)) = self
            .active_screen()
            .zip(selection(self.effect).and_then(|index| self.effects.get(index)))
        {
            let id = asset_id(&self.effects_root, &effect.folder);
            let message = format!("{} assigned to {}.", effect.name, display.name());
            let description = effect.description.clone();
            self.settings
                .screens
                .entry(display.device.clone())
                .or_default()
                .effect = id;
            self.log.add(message);
            if let Some(description) = description {
                self.log.add(description);
            }
        }
        self.commit_workspace()
    }

    fn set_widget_enabled(&mut self, enabled: bool) -> Result<()> {
        let Some((display, widget)) = self.active_screen().and_then(|display| {
            let selected = self
                .selected_widget
                .as_ref()
                .filter(|selected| selected.display == display.device)?;
            self.widgets
                .iter()
                .find(|widget| widget.folder == selected.widget)
                .map(|widget| (display, widget))
        }) else {
            return Ok(());
        };
        if self.saved_widget_options(display, widget).enabled == enabled {
            return Ok(());
        }
        let screen = display.device.clone();
        let id = asset_id(&self.effects_root, &widget.folder);
        let previous = self.settings.clone();
        self.settings
            .screens
            .entry(screen)
            .or_default()
            .widgets
            .entry(id)
            .or_insert(WidgetOptions::manifest_default(enabled))
            .enabled = enabled;
        if let Err(error) = self.save_settings() {
            self.settings = previous;
            return Err(error);
        }
        self.refresh_workspace();
        self.sync_screens()
    }

    fn handle_map_events(&mut self) -> Result<()> {
        let events = map_events();
        if events.is_empty() {
            return Ok(());
        }
        let mut moved = false;
        let mut commit = false;
        let mut configure = None;
        for event in events {
            match event {
                MapEvent::Select { display, widget } => {
                    if display.is_some() {
                        self.active_display = display;
                    }
                    self.selected_widget = widget;
                }
                MapEvent::Move { target, options } => {
                    let id = asset_id(&self.effects_root, &target.widget);
                    self.settings
                        .screens
                        .entry(target.display)
                        .or_default()
                        .widgets
                        .insert(id, options);
                    moved = true;
                }
                MapEvent::Configure { display, widget } => {
                    self.active_display = Some(display);
                    configure = Some(widget.is_some());
                    self.selected_widget = widget;
                }
                MapEvent::Commit => commit = true,
            }
        }
        self.refresh_workspace();
        if moved {
            self.sync_screens()?;
        }
        if commit {
            self.save_settings()?;
        }
        if let Some(widget) = configure {
            self.open_editor(widget)?;
        }
        Ok(())
    }

    fn commit_workspace(&mut self) -> Result<()> {
        self.refresh_workspace();
        self.sync_screens()?;
        self.save_settings()
    }

    fn save_settings(&self) -> Result<()> {
        self.settings.save(&self.effects_root).map_err(|error| {
            Error::new(
                E_FAIL,
                format!("Could not save wallpaper-settings.ini: {error}"),
            )
        })
    }

    fn open_editor(&mut self, widget: bool) -> Result<()> {
        if self.editor.is_some() {
            return Ok(());
        }
        let Some(display) = self.active_screen() else {
            return Ok(());
        };
        let Some(effect) = self.assigned_effect(display) else {
            return Ok(());
        };
        let hint = if self.playback_status == Status::Paused {
            "Preview updates on the paused desktop. Save keeps the changes. Cancel restores the previous settings."
        } else {
            "Changes appear live on the desktop. Save keeps them. Cancel restores the previous settings."
        };
        let started_preview = self.playback_status == Status::Stopped;
        let screen = display.device.clone();
        let (label, draft, schema, choices, names) = if widget {
            let Some(target) = self.selected_widget.clone() else {
                return Ok(());
            };
            let Some(widget) = self
                .widgets
                .iter()
                .find(|widget| widget.folder == target.widget)
            else {
                return Ok(());
            };
            let options = self.saved_widget_options(display, widget);
            // Each widget folder has one placement per display.
            let (choices, names): (Vec<_>, Vec<_>) = self
                .widgets
                .iter()
                .filter(|candidate| {
                    candidate.folder == widget.folder
                        || !self.saved_widget_options(display, candidate).enabled
                })
                .map(|candidate| (candidate.folder.clone(), candidate.name.clone()))
                .unzip();
            (
                "Widget",
                Draft::Widget {
                    original: target.widget.clone(),
                    target,
                    options,
                    parameters: self.saved_parameters(&screen, &widget.folder, &widget.parameters),
                    edits: BTreeMap::new(),
                },
                &widget.parameters,
                choices,
                names,
            )
        } else {
            let id = asset_id(&self.effects_root, &effect.folder);
            let (choices, names): (Vec<_>, Vec<_>) = self
                .effects
                .iter()
                .map(|effect| (effect.folder.clone(), effect.name.clone()))
                .unzip();
            (
                "Effect",
                Draft::Effect {
                    folder: effect.folder.clone(),
                    options: self.saved_effect_options(&screen, &id),
                    parameters: self.saved_parameters(&screen, &effect.folder, &effect.parameters),
                    edits: BTreeMap::new(),
                },
                &effect.parameters,
                choices,
                names,
            )
        };
        let selected = choices
            .iter()
            .position(|folder| folder == draft.folder())
            .unwrap_or_default();
        let fields = draft.fields(schema, display.size());
        let title = format!("Configure {} — {}", label.to_lowercase(), display.name());
        let kind = EditorType {
            label,
            choices: &names,
            selected,
        };
        let editor = Editor::new(self.window, &title, hint, kind, &fields, self.dpi)?;
        self.editor = Some(Configuration {
            editor,
            screen,
            started_preview,
            draft,
            choices,
        });
        if let Err(error) = self.preview_editor() {
            self.editor = None;
            self.refresh_workspace();
            return Err(error);
        }
        Ok(())
    }

    fn preview_editor(&mut self) -> Result<()> {
        self.update_map();
        if self.playback_status == Status::Stopped {
            self.start()
        } else {
            self.sync_screens()
        }
    }

    fn change_editor_type(&mut self) -> Result<()> {
        let Some(config) = &self.editor else {
            return Ok(());
        };
        let Some(folder) = config
            .editor
            .selected_type()
            .and_then(|index| config.choices.get(index))
            .cloned()
        else {
            return Ok(());
        };
        if config.draft.folder() == &folder {
            return Ok(());
        }
        let size = self
            .displays
            .iter()
            .find(|display| display.device == config.screen)
            .map(Display::size)
            .unwrap_or([1, 1]);
        let schema = parameter_schema(&self.effects, &self.widgets, &folder);
        let saved =
            self.saved_effect_options(&config.screen, &asset_id(&self.effects_root, &folder));
        let saved_parameters = self.saved_parameters(&config.screen, &folder, schema);
        let config = self.editor.as_mut().expect("editor is open");
        // Use the last valid values even if the control message for an edit is still queued.
        if let Some(values) = config.editor.values() {
            config.draft.update(&values);
        }
        match &mut config.draft {
            Draft::Effect {
                folder: current,
                options,
                parameters,
                edits,
            } => {
                edits.insert(
                    std::mem::replace(current, folder.clone()),
                    (*options, *parameters),
                );
                (*options, *parameters) = edits
                    .get(&folder)
                    .copied()
                    .unwrap_or((saved, saved_parameters));
            }
            Draft::Widget {
                target,
                parameters,
                edits,
                ..
            } => {
                edits.insert(
                    std::mem::replace(&mut target.widget, folder.clone()),
                    *parameters,
                );
                *parameters = edits.get(&folder).copied().unwrap_or(saved_parameters);
            }
        }
        config
            .editor
            .set_fields(&config.draft.fields(schema, size))?;
        self.preview_editor()
    }

    fn handle_editor(&mut self, command: usize, data: LPARAM) -> Result<()> {
        let Some(config) = &mut self.editor else {
            return Ok(());
        };
        if config.editor.window.0 as isize != data.0 {
            return Ok(());
        }
        if command == EDIT_TYPE_CHANGED {
            return self.change_editor_type();
        }
        let started_preview = config.started_preview;
        if command != EDIT_CANCEL {
            let Some(values) = config.editor.values() else {
                return Ok(());
            };
            let changed = config.draft.update(&values);
            if command == EDIT_CHANGED {
                return if changed {
                    self.preview_editor()
                } else {
                    Ok(())
                };
            }
        }
        if command == EDIT_SAVE {
            let previous = self.settings.clone();
            let screen = self
                .settings
                .screens
                .entry(config.screen.clone())
                .or_default();
            let folder = config.draft.folder();
            let id = asset_id(&self.effects_root, folder);
            let schema = parameter_schema(&self.effects, &self.widgets, folder);
            if !schema.is_empty() {
                screen
                    .parameters
                    .entry(id.clone())
                    .or_default()
                    .extend(parameters::overrides(schema, config.draft.parameters()));
            }
            let mut selection = None;
            match &config.draft {
                Draft::Effect { options, .. } => {
                    screen.effect = id.clone();
                    screen.effects.insert(id, *options);
                }
                Draft::Widget {
                    original,
                    target,
                    options,
                    ..
                } => {
                    if *original != target.widget {
                        screen
                            .widgets
                            .entry(asset_id(&self.effects_root, original))
                            .or_insert(WidgetOptions::manifest_default(false))
                            .enabled = false;
                    }
                    screen.widgets.insert(id, *options);
                    selection = Some(target.clone());
                }
            }
            if let Err(error) = self.save_settings() {
                self.settings = previous;
                return Err(error);
            }
            if let Some(selection) = selection {
                self.selected_widget = Some(selection);
            }
            self.log.add("Saved configuration.");
        }
        self.editor = None;
        self.refresh_workspace();
        if started_preview {
            self.send(Command::Stop)
        } else {
            self.sync_screens()
        }
    }

    fn wallpaper_hidden(&self) -> bool {
        checked(self.hide_wallpaper)
    }

    fn start(&mut self) -> Result<()> {
        let screens = self.screens();
        if screens.is_empty() {
            return Ok(());
        }
        self.send(Command::Start {
            screens,
            widgets: self.widgets.clone(),
            hide_wallpaper: self.wallpaper_hidden(),
        })?;
        self.playback_status = Status::Starting;
        self.refresh_controls();
        Ok(())
    }

    fn sync_screens(&self) -> Result<()> {
        if self.playback_status != Status::Stopped {
            self.send(Command::Screens(self.screens()))?;
        }
        Ok(())
    }

    fn send(&self, command: Command) -> Result<()> {
        self.playback
            .as_ref()
            .ok_or_else(|| Error::new(E_FAIL, "The renderer is unavailable."))?
            .send(command)
    }

    fn update_playback(&mut self) {
        if let Some(playback) = &self.playback {
            let mut changed = false;
            for event in playback.events.try_iter() {
                match event {
                    Event::Status(status) => {
                        self.playback_status = status;
                        if status == Status::Stopped {
                            self.pass_shares = Rc::default();
                        }
                        changed = true;
                    }
                    Event::Log(message) => self.log.add(message),
                    Event::Passes(samples) => {
                        self.pass_shares = Rc::new(RenderShares::from_samples(samples));
                        changed = true;
                    }
                }
            }
            if changed {
                self.refresh_controls();
                self.update_map();
            }
        }
    }

    fn update_performance(&self) {
        if let Some(monitor) = &self.monitor
            && let Some(summary) = monitor.readings.try_iter().last()
        {
            let _ =
                unsafe { SetWindowTextW(self.performance_text, &HSTRING::from(summary.label())) };
        }
    }

    fn refresh_controls(&self) {
        let (start, pause, status) = match self.playback_status {
            Status::Stopped => (w!("Start"), w!("Pause"), w!("Stopped")),
            Status::Starting => (w!("Stop"), w!("Pause"), w!("Starting…")),
            Status::Playing => (w!("Stop"), w!("Pause"), w!("Playing")),
            Status::Paused => (w!("Stop"), w!("Resume"), w!("Paused")),
        };
        unsafe {
            let _ = SetWindowTextW(self.start_stop, start);
            let _ = SetWindowTextW(self.pause_resume, pause);
            let _ = EnableWindow(
                self.start_stop,
                self.playback_status != Status::Stopped
                    || (!self.effects.is_empty()
                        && self
                            .displays
                            .iter()
                            .any(|display| self.display_enabled(display))),
            );
            let _ = EnableWindow(
                self.pause_resume,
                matches!(self.playback_status, Status::Playing | Status::Paused),
            );
            let _ = SetWindowTextW(self.status, status);
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.window, GWLP_USERDATA, 0);
        }
        self.editor = None;
        self.monitor = None;
        self.playback = None;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.tray);
            let _ = DestroyWindow(self.window);
        }
    }
}

fn checked(window: HWND) -> bool {
    unsafe { SendMessageW(window, BM_GETCHECK, None, None).0 == BST_CHECKED.0 as isize }
}

fn set_checked(window: HWND, checked: bool) {
    let state = if checked { BST_CHECKED } else { BST_UNCHECKED };
    unsafe {
        SendMessageW(window, BM_SETCHECK, Some(WPARAM(state.0 as usize)), None);
    }
}

fn fill_combo(window: HWND, labels: impl IntoIterator<Item = String>) {
    unsafe {
        SendMessageW(window, CB_RESETCONTENT, None, None);
        for label in labels {
            let label = HSTRING::from(label);
            SendMessageW(
                window,
                CB_ADDSTRING,
                None,
                Some(LPARAM(label.as_ptr() as isize)),
            );
        }
    }
}

fn selection(window: HWND) -> Option<usize> {
    usize::try_from(unsafe { SendMessageW(window, CB_GETCURSEL, None, None) }.0).ok()
}

fn select(window: HWND, index: Option<usize>) {
    if selection(window) != index {
        unsafe {
            SendMessageW(
                window,
                CB_SETCURSEL,
                Some(WPARAM(index.unwrap_or(usize::MAX))),
                None,
            );
        }
    }
}

pub fn show_error(owner: Option<HWND>, error: &Error) {
    unsafe {
        MessageBoxW(
            owner,
            &HSTRING::from(error.to_string()),
            TITLE,
            MB_OK | MB_ICONERROR,
        );
    }
}

unsafe fn register_class(class: WNDCLASSW) -> Result<()> {
    if unsafe { RegisterClassW(&class) } == 0 {
        Err(Error::from_thread())
    } else {
        Ok(())
    }
}

unsafe extern "system" fn settings_proc(
    window: HWND,
    message: u32,
    word: WPARAM,
    long: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_CLOSE => {
                let _ = ShowWindow(window, SW_HIDE);
            }
            WM_SYSCOMMAND if word.0 & 0xfff0 == SC_MINIMIZE as usize => {
                let _ = ShowWindow(window, SW_HIDE);
            }
            APP_COMMAND if word.0 == EXIT => PostQuitMessage(0),
            APP_COMMAND => dispatch_command(window, word.0, long),
            WM_COMMAND => {
                let id = word.0 & 0xffff;
                let notification = word.0 >> 16;
                if id == ACTIVITY_LOG && matches!(notification as u32, EN_SETFOCUS | EN_KILLFOCUS) {
                    post(
                        window,
                        ACTIVITY_LOG,
                        LPARAM(isize::from(notification == EN_SETFOCUS as usize)),
                    );
                } else if (matches!(id, SCREEN | EFFECT | WIDGET)
                    && notification == CBN_SELCHANGE as usize)
                    || (matches!(
                        id,
                        START_STOP
                            | PAUSE_RESUME
                            | HIDE_WALLPAPER
                            | RELOAD_FILES
                            | ENABLE_SCREEN
                            | ADD_WIDGET
                            | REMOVE_WIDGET
                            | CONFIGURE_EFFECT
                            | CONFIGURE_WIDGET
                    ) && notification == BN_CLICKED as usize)
                {
                    post(window, id, LPARAM(0));
                }
            }
            WM_SIZE if word.0 != SIZE_MINIMIZED as usize => {
                dispatch_command(window, RESIZED, LPARAM(0))
            }
            WM_GETMINMAXINFO => {
                let limits = &mut *(long.0 as *mut MINMAXINFO);
                let dpi = GetDpiForSystem() as i32;
                limits.ptMinTrackSize.x = 554 * dpi / 96;
                limits.ptMinTrackSize.y = 345 * dpi / 96;
            }
            WM_MOUSEWHEEL => {
                let delta = (word.0 >> 16) as i16;
                post(
                    window,
                    WORKSPACE_SCROLL,
                    LPARAM(isize::from(delta) << 16 | 0xffff),
                );
            }
            WM_LBUTTONDOWN => {
                let _ = SetFocus(Some(window));
                post(window, DESELECT_WIDGET, LPARAM(0));
            }
            TRAY_CALLBACK => {
                let _ = PostMessageW(Some(window), TRAY_EVENT, word, long);
            }
            WM_DISPLAYCHANGE => {
                let _ = PostMessageW(
                    Some(window),
                    APP_COMMAND,
                    WPARAM(DESKTOP_CHANGED),
                    LPARAM(0),
                );
            }
            WM_EXITSIZEMOVE => {
                let _ = PostMessageW(Some(window), PLAYBACK_UPDATE, WPARAM(0), LPARAM(0));
                let _ = PostMessageW(Some(window), PERFORMANCE_UPDATE, WPARAM(0), LPARAM(0));
            }
            WM_DESTROY => PostQuitMessage(0),
            _ if message != 0 && message == TASKBAR_CREATED.load(Ordering::Relaxed) => {
                let _ = PostMessageW(Some(window), APP_COMMAND, WPARAM(TRAY_RECREATED), LPARAM(0));
            }
            _ => return DefWindowProcW(window, message, word, long),
        }
        LRESULT(0)
    }
}

fn dispatch_command(window: HWND, command: usize, data: LPARAM) {
    let app = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *const RefCell<App>;
    if let Some(app) = unsafe { app.as_ref() }
        && let Ok(mut app) = app.try_borrow_mut()
    {
        app.handle_command(command, data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Controls::EM_GETFIRSTVISIBLELINE;

    unsafe fn create_settings() -> App {
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
            if GetClassInfoW(Some(instance), SETTINGS_CLASS, &mut WNDCLASSW::default()).is_err() {
                register_class(WNDCLASSW {
                    lpfnWndProc: Some(settings_proc),
                    hInstance: instance,
                    lpszClassName: SETTINGS_CLASS,
                    ..Default::default()
                })
                .unwrap();
            }
            App::new(instance, LoadIconW(None, IDI_APPLICATION).unwrap()).unwrap()
        }
    }

    fn rect(window: HWND) -> RECT {
        let mut bounds = RECT::default();
        unsafe {
            GetWindowRect(window, &mut bounds).unwrap();
        }
        bounds
    }

    fn dispatch_posted_commands(window: HWND) {
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(
                &mut message,
                Some(window),
                APP_COMMAND,
                APP_COMMAND,
                PM_REMOVE,
            )
            .as_bool()
            {
                DispatchMessageW(&message);
            }
        }
    }

    #[test]
    #[ignore = "requires a Windows desktop for native controls"]
    fn activity_log_scrolls_back_through_recent_messages() {
        unsafe {
            let app = create_settings().bind();
            let (window, edit) = {
                let app = app.borrow();
                (app.window, app.log.window)
            };
            let collapsed = rect(edit);
            assert_eq!(
                collapsed.bottom - collapsed.top,
                app.borrow().log.minimum_height()
            );
            app.borrow().open_settings();
            let _ = SetFocus(Some(edit));
            dispatch_posted_commands(window);
            let expanded = rect(edit);
            assert!(expanded.bottom - expanded.top > collapsed.bottom - collapsed.top);
            let start = app.borrow().start_stop;
            let _ = SetFocus(Some(start));
            dispatch_posted_commands(window);
            assert_eq!(rect(edit), collapsed);
            let mut app = app.borrow_mut();
            for line in 1..=LOG_LINES + 2 {
                app.log.add(format!("Diagnostic line {line}"));
            }
            let edit = app.log.window;
            let style = GetWindowLongPtrW(edit, GWL_STYLE) as u32;
            assert_ne!(style & WS_VSCROLL.0, 0);
            assert_ne!(style & ES_READONLY as u32, 0);
            assert_eq!(app.log.lines.len(), LOG_LINES);
            assert!(SendMessageW(edit, EM_GETLINECOUNT, None, None).0 >= LOG_LINES as isize);
            let scrolled = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, None, None).0;
            assert!(scrolled > 0);
            SendMessageW(edit, EM_LINESCROLL, None, Some(LPARAM(-scrolled)));
            assert_eq!(SendMessageW(edit, EM_GETFIRSTVISIBLELINE, None, None).0, 0);
        }
    }

    #[test]
    #[ignore = "requires a Windows desktop for native controls"]
    fn workspace_scrolls_before_release_and_selects_displays() {
        unsafe {
            let mut app = create_settings();
            let first = app.displays[0].clone();
            let mut second = first.clone();
            second.device = "test-secondary".into();
            second.number = "2".into();
            second.primary = false;
            second.bounds.left += first.size()[0] as i32;
            second.bounds.right += first.size()[0] as i32;
            app.displays = vec![first, second.clone()];
            fill_combo(app.screen, app.displays.iter().map(Display::label));
            app.refresh_workspace();
            let (window, workspace, map, log, picker, performance) = (
                app.window,
                app.workspace,
                app.map,
                app.log.window,
                app.screen,
                app.performance_text,
            );
            let app = app.bind();
            let _ = ShowWindow(window, SW_SHOW);
            let before_width = rect(map).right - rect(map).left;
            let frame = rect(window);
            let compact_height = app.borrow().scale(395);
            place(
                window,
                20,
                20,
                frame.right - frame.left + 100,
                compact_height,
            );
            assert!(rect(map).right - rect(map).left > before_width);
            assert_eq!(rect(workspace).bottom, rect(log).top);
            assert_eq!(rect(workspace).left, rect(log).left);
            assert_eq!(rect(workspace).right, rect(log).right);
            let before = rect(map);
            let header = rect(performance);
            SendMessageW(
                workspace,
                WM_VSCROLL,
                Some(WPARAM(SB_THUMBTRACK.0 as usize | (47 << 16))),
                None,
            );
            assert_eq!(rect(map).top, before.top - 47);
            assert_eq!(rect(performance), header);
            select(picker, Some(1));
            SendMessageW(
                workspace,
                WM_COMMAND,
                Some(WPARAM(SCREEN | ((CBN_SELCHANGE as usize) << 16))),
                Some(LPARAM(picker.0 as isize)),
            );
            dispatch_posted_commands(window);
            assert_eq!(
                app.borrow().active_display.as_deref(),
                Some(second.device.as_str())
            );
        }
    }

    #[test]
    #[ignore = "requires a visible Windows desktop for screen pixel comparisons"]
    fn workspace_repaints_the_display_map_after_layout_changes() {
        unsafe {
            let _ = SetProcessDPIAware();
            let mut app = create_settings();
            app.settings = Settings::default();
            app.refresh_workspace();
            let (window, workspace, log) = (app.window, app.workspace, app.log.window);
            let app = app.bind();
            let _ = ShowWindow(window, SW_SHOW);
            SetWindowPos(window, Some(HWND_TOPMOST), 32, 32, 0, 0, SWP_NOSIZE).unwrap();
            // Wait for the top-level window's opening animation before comparing screen pixels.
            thread::sleep(Duration::from_millis(350));
            repaint_children(window);
            let frame = rect(window);
            let width = frame.right - frame.left;
            let height = frame.bottom - frame.top;
            let start = app.borrow().start_stop;
            for (w, h, focused) in [
                (width, height, log),
                (width - 58, height - 139, log),
                (width + 31, height - 47, start),
            ] {
                place(window, frame.left, frame.top, w, h);
                let _ = SetFocus(Some(focused));
                dispatch_posted_commands(window);
                for command in [
                    SB_TOP.0 as usize,
                    SB_THUMBTRACK.0 as usize | (53 << 16),
                    SB_BOTTOM.0 as usize,
                ] {
                    SendMessageW(workspace, WM_VSCROLL, Some(WPARAM(command)), None);
                    let actual = capture_display_map_pixels(workspace);
                    repaint_children(workspace);
                    let reference = capture_display_map_pixels(workspace);
                    assert!(
                        reference.iter().any(|&is_map_fill| is_map_fill),
                        "no display map visible at {w} × {h} and scroll command {command}"
                    );
                    let changed = actual
                        .iter()
                        .zip(&reference)
                        .filter(|(a, b)| a != b)
                        .count();
                    assert_eq!(
                        changed, 0,
                        "map pixels changed after a forced repaint at {w} × {h} and scroll command {command}"
                    );
                }
            }
        }
    }

    fn capture_display_map_pixels(window: HWND) -> Vec<bool> {
        use windows::Win32::{
            Foundation::POINT,
            Graphics::{Dwm::DwmFlush, Gdi::*},
        };

        unsafe {
            // The screen DC reflects the desktop compositor's latest completed presentation.
            thread::sleep(Duration::from_millis(70));
            DwmFlush().unwrap();
            let mut rect = RECT::default();
            GetClientRect(window, &mut rect).unwrap();
            let (w, h) = (rect.right, rect.bottom);
            let mut origin = POINT::default();
            assert!(ClientToScreen(window, &mut origin).as_bool());
            let screen = GetDC(None);
            let capture = CreateCompatibleDC(Some(screen));
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap =
                CreateDIBSection(Some(capture), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let old = SelectObject(capture, bitmap.into());
            BitBlt(
                capture,
                0,
                0,
                w,
                h,
                Some(screen),
                origin.x,
                origin.y,
                SRCCOPY,
            )
            .unwrap();
            let _ = GdiFlush();
            let pixels = std::slice::from_raw_parts(bits.cast::<u32>(), (w * h) as usize);
            // Match the tile's solid fill, leaving text and focus rings out.
            let fill = pixels
                .iter()
                .map(|pixel| pixel & 0x00ff_ffff == 0x0020_3855)
                .collect();
            SelectObject(capture, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(capture);
            ReleaseDC(None, screen);
            fill
        }
    }

    #[test]
    #[ignore = "requires a Windows desktop for native controls"]
    fn effect_editor_previews_cancels_and_saves() {
        unsafe {
            let mut app = create_settings();
            let root = app
                .effects_root
                .join("target")
                .join(format!("settings-test-{}", std::process::id()));
            std::fs::create_dir_all(&root).unwrap();
            app.effects_root = root.clone();
            app.settings = Settings::default();
            app.playback = Some(Playback::start(app.window, PLAYBACK_UPDATE).unwrap());
            // A paused renderer accepts preview updates independently of a live desktop surface.
            app.playback_status = Status::Paused;
            let display = app.active_screen().unwrap().clone();
            let original = app.assigned_effect(&display).unwrap().folder.clone();
            let alternate = app
                .effects
                .iter()
                .position(|effect| effect.folder != original)
                .unwrap();
            let alternate_folder = app.effects[alternate].folder.clone();
            let id = asset_id(&app.effects_root, &alternate_folder);
            let edit = |app: &mut App| {
                app.open_editor(false).unwrap();
                let editor = app.editor.as_ref().unwrap().editor.window;
                let kind = GetDlgItem(Some(editor), EDIT_TYPE as i32).unwrap();
                select(kind, Some(alternate));
                app.handle_editor(EDIT_TYPE_CHANGED, LPARAM(editor.0 as isize))
                    .unwrap();
                assert_eq!(
                    app.assigned_effect(&display).unwrap().folder,
                    alternate_folder
                );
                let speed = GetDlgItem(Some(editor), 500).unwrap();
                set_text(speed, "175");
                app.handle_editor(EDIT_CHANGED, LPARAM(editor.0 as isize))
                    .unwrap();
                assert_eq!(app.effect_options(&display, &id).speed, 175);
                assert!(!root.join("wallpaper-settings.ini").exists());
                editor
            };
            let editor = edit(&mut app);
            app.handle_editor(EDIT_CANCEL, LPARAM(editor.0 as isize))
                .unwrap();
            assert_eq!(app.assigned_effect(&display).unwrap().folder, original);
            assert_eq!(app.effect_options(&display, &id).speed, 100);
            let editor = edit(&mut app);
            app.handle_editor(EDIT_SAVE, LPARAM(editor.0 as isize))
                .unwrap();
            assert_eq!(app.effect_options(&display, &id).speed, 175);
            let loaded = Settings::load(&root).unwrap();
            assert_eq!(loaded.screens[&display.device].effect, id);
            assert_eq!(loaded.screens[&display.device].effects[&id].speed, 175);
            // Verify a second save replaces the same portable config file.
            app.save_settings().unwrap();
            std::fs::remove_file(root.join("wallpaper-settings.ini")).unwrap();
            std::fs::remove_dir(root).unwrap();
        }
    }

    #[test]
    #[ignore = "requires a Windows desktop for native controls"]
    fn widget_picker_removes_and_restores_a_widget_on_the_chosen_display() {
        unsafe {
            let mut app = create_settings();
            let root = app
                .effects_root
                .join("target")
                .join(format!("remove-widget-test-{}", std::process::id()));
            std::fs::create_dir_all(&root).unwrap();
            app.effects_root = root.clone();
            app.settings = Settings::default();
            let first = app.active_screen().unwrap().clone();
            let mut second = first.clone();
            second.device = "new-test-monitor".into();
            second.number = "2".into();
            second.primary = false;
            app.displays = vec![first.clone(), second.clone()];
            app.settings
                .screens
                .entry(second.device.clone())
                .or_default()
                .enabled = Some(true);
            fill_combo(app.screen, app.displays.iter().map(Display::label));
            let index = app
                .widgets
                .iter()
                .position(|widget| widget.folder.ends_with("clock"))
                .unwrap();
            let clock = app.widgets[index].clone();
            let id = asset_id(&root, &clock.folder);
            let custom = WidgetOptions {
                enabled: true,
                offset: [
                    crate::settings::EdgeOffset::Far(8),
                    crate::settings::EdgeOffset::Near(12),
                ],
                size: [255, 90],
            };
            let second_settings = app.settings.screens.get_mut(&second.device).unwrap();
            second_settings.widgets.insert(id.clone(), custom);
            second_settings
                .parameters
                .entry(id.clone())
                .or_default()
                .insert("seconds".into(), 0);
            let (window, workspace, display_picker, widget_picker, action) = (
                app.window,
                app.workspace,
                app.screen,
                app.widget,
                app.widget_action,
            );
            let app = app.bind();
            let _ = ShowWindow(window, SW_SHOW);
            let change_selection = |picker, id, index| {
                select(picker, Some(index));
                SendMessageW(
                    workspace,
                    WM_COMMAND,
                    Some(WPARAM(id | ((CBN_SELCHANGE as usize) << 16))),
                    Some(LPARAM(picker.0 as isize)),
                );
                dispatch_posted_commands(window);
            };
            change_selection(display_picker, SCREEN, 1);
            change_selection(widget_picker, WIDGET, index + 1);
            assert_eq!(GetDlgCtrlID(action), REMOVE_WIDGET as i32);
            SendMessageW(action, BM_CLICK, None, None);
            dispatch_posted_commands(window);
            assert!(app.borrow().saved_widget_options(&first, &clock).enabled);
            assert!(!app.borrow().saved_widget_options(&second, &clock).enabled);
            let saved = Settings::load(&root).unwrap();
            assert_eq!(
                saved.screens[&second.device].widgets[&id],
                WidgetOptions {
                    enabled: false,
                    ..custom
                }
            );
            assert_eq!(GetDlgCtrlID(action), ADD_WIDGET as i32);
            SendMessageW(action, BM_CLICK, None, None);
            dispatch_posted_commands(window);
            assert_eq!(app.borrow().saved_widget_options(&second, &clock), custom);
            assert_eq!(
                Settings::load(&root).unwrap().screens[&second.device].parameters[&id]["seconds"],
                0
            );
            std::fs::remove_file(root.join("wallpaper-settings.ini")).unwrap();
            std::fs::remove_dir(root).unwrap();
        }
    }

    #[test]
    #[ignore = "requires a Windows desktop for native controls"]
    fn double_click_opens_the_correct_editor_and_saves_widget_replacement() {
        unsafe {
            let mut app = create_settings();
            let root = app
                .effects_root
                .join("target")
                .join(format!("widget-test-{}", std::process::id()));
            std::fs::create_dir_all(&root).unwrap();
            app.effects_root = root.clone();
            app.settings = Settings::default();
            let display = app.active_screen().unwrap().clone();
            app.displays = vec![display.clone()];
            let original = app.widgets[0].clone();
            let mut alternate = original.clone();
            alternate.name = "Alternate widget".into();
            alternate.folder.set_file_name("alternate-test-widget");
            alternate.enabled_by_default = false;
            app.widgets = vec![original.clone(), alternate.clone()];
            let (window, map) = (app.window, app.map);
            app.playback = Some(Playback::start(window, PLAYBACK_UPDATE).unwrap());
            app.playback_status = Status::Paused;
            app.refresh_workspace();
            let placement = app
                .saved_widget_options(&display, &original)
                .fitted(display.size());
            let app = app.bind();
            let mut viewport = RECT::default();
            GetClientRect(map, &mut viewport).unwrap();
            let [w, h] = display.size().map(f64::from);
            let (vw, vh) = (f64::from(viewport.right), f64::from(viewport.bottom));
            let scale = ((vw - 20.0) / w).min((vh - 20.0) / h);
            let dbl_click = |x: f64, y: f64| {
                let px = ((vw - w * scale) / 2.0 + x * scale).round() as isize;
                let py = ((vh - h * scale) / 2.0 + y * scale).round() as isize;
                SendMessageW(map, WM_LBUTTONDBLCLK, None, Some(LPARAM((py << 16) | px)));
                dispatch_posted_commands(window);
                app.borrow().editor.as_ref().unwrap().editor.window
            };
            let editor = dbl_click(w / 2.0, h / 2.0);
            assert!(matches!(
                app.borrow().editor.as_ref().unwrap().draft,
                Draft::Effect { .. }
            ));
            SendMessageW(editor, WM_CLOSE, None, None);
            dispatch_posted_commands(window);

            let [x, y, width, height] = placement.map(f64::from);
            let open_widget = || dbl_click(x + width / 2.0, y + height / 2.0);
            let replace = |editor| {
                let picker = GetDlgItem(Some(editor), EDIT_TYPE as i32).unwrap();
                select(picker, Some(1));
                SendMessageW(
                    editor,
                    WM_COMMAND,
                    Some(WPARAM(EDIT_TYPE | ((CBN_SELCHANGE as usize) << 16))),
                    Some(LPARAM(picker.0 as isize)),
                );
                dispatch_posted_commands(window);
                let app = app.borrow();
                assert!(!app.widget_options(&display, &original).enabled);
                assert!(app.widget_options(&display, &alternate).enabled);
            };
            let editor = open_widget();
            replace(editor);
            SendMessageW(editor, WM_CLOSE, None, None);
            dispatch_posted_commands(window);
            assert!(app.borrow().widget_options(&display, &original).enabled);
            assert!(!app.borrow().widget_options(&display, &alternate).enabled);

            let editor = open_widget();
            replace(editor);
            let left = GetDlgItem(Some(editor), 500).unwrap();
            set_text(left, "-42");
            set_text(GetDlgItem(Some(editor), 501).unwrap(), "-0");
            select(GetDlgItem(Some(editor), 504).unwrap(), Some(1));
            SendMessageW(
                GetDlgItem(Some(editor), 505).unwrap(),
                BM_SETCHECK,
                Some(WPARAM(0)),
                None,
            );
            SendMessageW(editor, WM_COMMAND, Some(WPARAM(IDOK.0 as usize)), None);
            dispatch_posted_commands(window);
            assert!(app.borrow().editor.is_none());
            let loaded = Settings::load(&root).unwrap();
            let saved = &loaded.screens[&display.device].widgets;
            assert!(!saved[&asset_id(&root, &original.folder)].enabled);
            let replacement = saved[&asset_id(&root, &alternate.folder)];
            assert!(replacement.enabled);
            assert_eq!(
                replacement.offset,
                [
                    crate::settings::EdgeOffset::Far(42),
                    crate::settings::EdgeOffset::Far(0)
                ]
            );
            let custom =
                &loaded.screens[&display.device].parameters[&asset_id(&root, &alternate.folder)];
            assert_eq!(custom["format"], 1);
            assert_eq!(custom["seconds"], 0);
            std::fs::remove_file(root.join("wallpaper-settings.ini")).unwrap();
            std::fs::remove_dir(root).unwrap();
        }
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop and a Direct3D device"]
    fn rendering_continues_in_the_native_window_move_loop() {
        unsafe {
            let _ = SetProcessDPIAware();
            let instance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
            if GetClassInfoW(Some(instance), SURFACE_CLASS, &mut WNDCLASSW::default()).is_err() {
                register_class(WNDCLASSW {
                    lpfnWndProc: Some(surface_proc),
                    hInstance: instance,
                    lpszClassName: SURFACE_CLASS,
                    ..Default::default()
                })
                .unwrap();
            }
            let mut app = create_settings();
            let window = app.window;
            app.playback = Some(Playback::start(window, PLAYBACK_UPDATE).unwrap());
            app.open_settings();
            app.start().expect("start wallpaper playback");
            let events = &app.playback.as_ref().unwrap().events;
            while !matches!(
                events
                    .recv_timeout(Duration::from_secs(3))
                    .expect("renderer started"),
                Event::Status(Status::Playing)
            ) {}
            let handle = window.0 as usize;
            let cancel = thread::spawn(move || {
                thread::sleep(Duration::from_millis(1800));
                PostMessageW(
                    Some(HWND(handle as *mut _)),
                    WM_CANCELMODE,
                    WPARAM(0),
                    LPARAM(0),
                )
            });
            SendMessageW(window, WM_SYSCOMMAND, Some(WPARAM(SC_MOVE as usize)), None);
            cancel.join().unwrap().unwrap();
            assert!(
                events.try_iter().any(|event| matches!(event, Event::Log(message) if message.contains("60 animation frames"))),
                "frames must be presented before the move loop returns"
            );
        }
    }
}
