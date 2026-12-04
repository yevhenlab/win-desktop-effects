use std::{
    rc::Rc,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{
            CloseHandle, E_FAIL, HANDLE, HWND, LPARAM, WAIT_FAILED, WAIT_OBJECT_0, WPARAM,
        },
        System::Threading::{
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CancelWaitableTimer, CreateEventW,
            CreateWaitableTimerExW, INFINITE, SetEvent, SetWaitableTimer, TIMER_ALL_ACCESS,
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
            WindowsAndMessaging::*,
        },
    },
    core::{Error, PCWSTR, Result},
};

use crate::{
    desktop::DesktopSurface,
    displays::Display,
    effects::Effect,
    parameters::Values,
    profiling::PassSample,
    renderer::{PlacedWidget, Presentation, RenderDevice, Renderer},
    settings::EffectOptions,
    widgets::Widget,
};

pub enum Command {
    Start {
        screens: Vec<Screen>,
        widgets: Vec<Widget>,
        hide_wallpaper: bool,
    },
    Stop,
    TogglePause,
    Screens(Vec<Screen>),
    Widgets(Vec<Widget>),
    HideWallpaper(bool),
    Shutdown,
}

pub struct Screen {
    pub display: Display,
    pub effect: Effect,
    pub options: EffectOptions,
    pub parameters: Values,
    pub widgets: Vec<PlacedWidget>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Stopped,
    Starting,
    Playing,
    Paused,
}

pub enum Event {
    Status(Status),
    Log(String),
    Passes(Vec<PassSample>),
}

pub struct Playback {
    commands: Sender<Command>,
    pub events: Receiver<Event>,
    wake: Arc<WaitHandle>,
    thread: Option<JoinHandle<()>>,
}

impl Playback {
    pub fn start(window: HWND, message: u32) -> Result<Self> {
        let wake = Arc::new(WaitHandle::new(unsafe {
            CreateEventW(None, false, false, PCWSTR::null())?
        }));
        let thread_wake = Arc::clone(&wake);
        let (commands, incoming) = mpsc::channel();
        let (outgoing, events) = mpsc::channel();
        let window = window.0 as usize;
        let thread = thread::Builder::new()
            .name("wallpaper-renderer".into())
            .spawn(move || {
                let publish = |event| {
                    if outgoing.send(event).is_ok() {
                        let _ = unsafe {
                            PostMessageW(
                                Some(HWND(window as *mut _)),
                                message,
                                WPARAM(0),
                                LPARAM(0),
                            )
                        };
                    }
                };
                if let Err(error) = render_loop(&thread_wake, incoming, &publish) {
                    publish(Event::Log(format!("Renderer stopped: {error}")));
                    publish(Event::Status(Status::Stopped));
                }
            })
            .map_err(|error| Error::new(E_FAIL, error.to_string()))?;
        Ok(Self {
            commands,
            events,
            wake,
            thread: Some(thread),
        })
    }

    pub fn send(&self, command: Command) -> Result<()> {
        self.commands
            .send(command)
            .map_err(|_| Error::new(E_FAIL, "The rendering thread has exited."))?;
        unsafe { SetEvent(self.wake.handle()) }
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        let _ = self.send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

// A Win32 kernel handle can be waited on and signaled from different threads.
struct WaitHandle(usize);

impl WaitHandle {
    fn new(handle: HANDLE) -> Self {
        Self(handle.0 as usize)
    }
    fn handle(&self) -> HANDLE {
        HANDLE(self.0 as *mut _)
    }
}

impl Drop for WaitHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.handle()) };
    }
}

struct Output {
    display: Display,
    effect: Effect,
    speed: u32,
    time: f64,
    last_elapsed: Duration,
    renderer: Renderer,
    _surface: DesktopSurface,
    presentation: Option<Presentation>,
}

struct Scene {
    outputs: Vec<Output>,
    device: Rc<RenderDevice>,
    hide_wallpaper: bool,
    elapsed: Duration,
    since: Option<Instant>,
    accepted_frames: u64,
}

impl Scene {
    fn new(
        screens: Vec<Screen>,
        widgets: Vec<Widget>,
        hide_wallpaper: bool,
        publish: &impl Fn(Event),
    ) -> Result<Self> {
        let device = RenderDevice::new()?;
        for message in device.load_widgets(widgets) {
            publish(Event::Log(message));
        }
        publish(Event::Log(
            "Direct3D 11 and DirectComposition are ready.".into(),
        ));
        let mut scene = Self {
            outputs: Vec::new(),
            device,
            hide_wallpaper,
            elapsed: Duration::ZERO,
            since: Some(Instant::now()),
            accepted_frames: 0,
        };
        scene.set_screens(screens, publish)?;
        Ok(scene)
    }

    fn set_screens(&mut self, screens: Vec<Screen>, publish: &impl Fn(Event)) -> Result<()> {
        let elapsed = self.elapsed();
        self.outputs.retain(|output| {
            screens
                .iter()
                .any(|screen| screen.display == output.display)
        });
        for Screen {
            display,
            effect,
            options,
            parameters,
            widgets,
        } in screens
        {
            let existing = self
                .outputs
                .iter_mut()
                .find(|output| output.display == display);
            if let Err(error) = self.device.prepare(&effect) {
                publish(Event::Log(format!(
                    "{} could not load {}: {error}",
                    display.name(),
                    effect.name
                )));
                continue;
            }
            if let Some(output) = existing {
                output.advance(elapsed);
                if output.effect.folder != effect.folder {
                    output.time = 0.0;
                    publish(Event::Log(format!(
                        "{} is playing {}.",
                        display.name(),
                        effect.name
                    )));
                }
                output.renderer.configure(options, parameters, widgets)?;
                output.effect = effect;
                output.speed = options.speed;
                continue;
            }
            let surface = DesktopSurface::new(&display)?;
            let mut renderer = Renderer::for_display(
                Rc::clone(&self.device),
                surface.hwnd(),
                surface.width,
                surface.height,
            )?;
            renderer.configure(options, parameters, widgets)?;
            if !self.hide_wallpaper {
                renderer.set_wallpaper_hidden(false)?;
            }
            surface.show()?;
            publish(Event::Log(format!(
                "{} is playing {}. {}",
                display.label(),
                effect.name,
                surface.description()
            )));
            self.outputs.push(Output {
                display,
                effect,
                speed: options.speed,
                time: 0.0,
                last_elapsed: elapsed,
                renderer,
                _surface: surface,
                presentation: None,
            });
        }
        self.device
            .keep_effects(|effect| self.outputs.iter().any(|output| &output.effect == effect));
        Ok(())
    }

    fn elapsed(&self) -> Duration {
        self.elapsed + self.since.map_or(Duration::ZERO, |start| start.elapsed())
    }

    fn is_animating(&self) -> bool {
        self.since.is_some() && self.outputs.iter().any(|output| output.speed != 0)
    }

    fn draw(&mut self, publish: &impl Fn(Event)) -> Result<()> {
        if let Some(samples) = self.device.begin_profile() {
            publish(Event::Passes(samples));
        }
        let elapsed = self.elapsed();
        let mut accepted = false;
        for output in &mut self.outputs {
            output.advance(elapsed);
            let presentation = output.renderer.draw_on_screen(
                output.time as f32,
                &output.effect,
                Some(&output.display.device),
            )?;
            if Some(presentation) != output.presentation {
                publish(Event::Log(format!(
                    "{}: {}",
                    output.display.name(),
                    presentation.description()
                )));
                output.presentation = Some(presentation);
            }
            accepted |= presentation == Presentation::Accepted;
        }
        self.device.end_profile();
        if accepted {
            self.accepted_frames += 1;
            if self.accepted_frames == 60 {
                publish(Event::Log("DXGI has accepted 60 animation frames.".into()));
            }
        }
        Ok(())
    }
}

impl Output {
    fn advance(&mut self, elapsed: Duration) {
        self.time +=
            elapsed.saturating_sub(self.last_elapsed).as_secs_f64() * f64::from(self.speed) / 100.0;
        self.last_elapsed = elapsed;
    }
}

fn render_loop(
    wake: &WaitHandle,
    incoming: Receiver<Command>,
    publish: &impl Fn(Event),
) -> Result<()> {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let timer = WaitHandle::new(unsafe {
        CreateWaitableTimerExW(
            None,
            PCWSTR::null(),
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            TIMER_ALL_ACCESS.0,
        )?
    });
    let handles = [wake.handle(), timer.handle()];
    let mut scene: Option<Scene> = None;
    let mut period = None;
    let mut message = MSG::default();
    loop {
        let wait = unsafe {
            MsgWaitForMultipleObjectsEx(
                Some(&handles[..if period.is_some() { 2 } else { 1 }]),
                INFINITE,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        if wait == WAIT_FAILED {
            return Err(Error::from_thread());
        }
        if wait == WAIT_OBJECT_0 {
            let mut commands = incoming.try_iter().peekable();
            while let Some(command) = commands.next() {
                if matches!(command, Command::Shutdown) {
                    return Ok(());
                }
                // Pointer and slider events can arrive faster than the wallpaper presents.
                if matches!(command, Command::Screens(_))
                    && matches!(commands.peek(), Some(Command::Screens(_)))
                {
                    continue;
                }
                if let Err(error) = apply(command, &mut scene, publish) {
                    scene = None;
                    publish(Event::Log(format!("Playback error: {error}")));
                    publish(Event::Status(Status::Stopped));
                }
            }
        } else if period.is_some() && wait.0 == WAIT_OBJECT_0.0 + 1 {
            if let Some(Err(error)) = scene.as_mut().map(|scene| scene.draw(publish)) {
                publish(Event::Log(format!("Frame presentation failed: {error}")));
                scene = None;
                publish(Event::Status(Status::Stopped));
            }
        } else {
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    if message.message == WM_QUIT {
                        return Ok(());
                    }
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
        let next_period = scene.as_ref().and_then(|scene| {
            if scene.is_animating() {
                Some(16)
            } else {
                scene
                    .outputs
                    .iter()
                    .any(|output| output.renderer.has_widgets())
                    .then_some(1000)
            }
        });
        if next_period != period {
            if let Some(milliseconds) = next_period {
                unsafe {
                    SetWaitableTimer(timer.handle(), &-160_000, milliseconds, None, None, false)?;
                }
            } else {
                let _ = unsafe { CancelWaitableTimer(timer.handle()) };
            }
            period = next_period;
        }
    }
}

fn apply(command: Command, scene: &mut Option<Scene>, publish: &impl Fn(Event)) -> Result<()> {
    if matches!(&command, Command::Stop)
        || matches!(&command, Command::Screens(screens) if screens.is_empty())
    {
        if scene.take().is_some() {
            publish(Event::Log(
                "Stopped and removed the rendering windows.".into(),
            ));
        }
        publish(Event::Status(Status::Stopped));
        return Ok(());
    }
    match command {
        Command::Start {
            screens,
            widgets,
            hide_wallpaper,
        } if !screens.is_empty() => {
            let mut next = Scene::new(screens, widgets, hide_wallpaper, publish)?;
            if next.outputs.is_empty() {
                publish(Event::Status(Status::Stopped));
                return Ok(());
            }
            next.draw(publish)?;
            *scene = Some(next);
            publish(Event::Status(Status::Playing));
        }
        Command::TogglePause => {
            if let Some(scene) = scene {
                if let Some(started) = scene.since.take() {
                    scene.elapsed += started.elapsed();
                    publish(Event::Status(Status::Paused));
                    publish(Event::Log("Paused on the last frame.".into()));
                } else {
                    scene.since = Some(Instant::now());
                    publish(Event::Status(Status::Playing));
                    publish(Event::Log("Resumed playback.".into()));
                }
            }
        }
        Command::Screens(screens) => {
            if let Some(scene) = scene {
                scene.set_screens(screens, publish)?;
                if !scene.is_animating() {
                    scene.draw(publish)?;
                }
            }
        }
        Command::Widgets(widgets) => {
            if let Some(scene) = scene {
                for message in scene.device.load_widgets(widgets) {
                    publish(Event::Log(message));
                }
                scene.draw(publish)?;
            }
        }
        Command::HideWallpaper(hidden) => {
            if let Some(scene) = scene {
                scene.hide_wallpaper = hidden;
                for output in &scene.outputs {
                    output.renderer.set_wallpaper_hidden(hidden)?;
                }
            }
        }
        Command::Start { .. } | Command::Shutdown | Command::Stop => {}
    }
    Ok(())
}
