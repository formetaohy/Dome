use crate::event::{Event, Gesture, GestureKind, Ime, TouchPhase};
use crate::wake::{Wake, Waker};
use crate::window::{Window, WindowConfig};
use dome_time::Span;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, Force, MouseScrollDelta, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::PhysicalKey;

const LINE_PIXELS: f32 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Continuous,
    Idle,
    Wait(Duration),
    Exit,
}

pub trait Handler: 'static {
    fn opened(&mut self, window: &Window, waker: Waker) -> Result<(), String>;

    fn frame(&mut self, window: &Window, span: Span) -> Flow;

    fn event(&mut self, _window: &Window, _event: Event) {}

    fn closing(&mut self, _window: &Window) -> bool {
        true
    }

    fn suspended(&mut self, _window: &Window) {}

    fn closed(&mut self) {}
}

pub fn run<H: Handler>(config: WindowConfig, handler: H) -> Result<H, String> {
    let event_loop = EventLoop::<Wake>::with_user_event()
        .build()
        .map_err(|error| format!("the platform opens a window event loop: {error}"))?;
    let waker = Waker::new(event_loop.create_proxy());
    let mut host = Host {
        config,
        handler,
        waker,
        window: None,
        last: None,
        timer: false,
        finished: false,
        failure: None,
    };
    event_loop
        .run_app(&mut host)
        .map_err(|error| format!("the platform runs a window event loop: {error}"))?;
    match host.failure {
        Some(failure) => Err(failure),
        None => Ok(host.handler),
    }
}

struct Host<H: Handler> {
    config: WindowConfig,
    handler: H,
    waker: Waker,
    window: Option<Window>,
    last: Option<Instant>,
    timer: bool,
    finished: bool,
    failure: Option<String>,
}

impl<H: Handler> Host<H> {
    fn finish(&mut self) {
        if std::mem::replace(&mut self.finished, true) {
            return;
        }
        self.window = None;
        self.handler.closed();
    }

    fn close(&mut self, event_loop: &ActiveEventLoop) {
        self.finish();
        event_loop.exit();
    }

    fn redraw(&self) {
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }

    fn hold(&mut self, event_loop: &ActiveEventLoop, flow: Flow) {
        self.timer = false;
        match flow {
            Flow::Exit => self.close(event_loop),
            Flow::Idle => event_loop.set_control_flow(ControlFlow::Wait),
            Flow::Continuous => {
                event_loop.set_control_flow(ControlFlow::Poll);
                self.redraw();
            }
            Flow::Wait(duration) if duration.is_zero() => {
                event_loop.set_control_flow(ControlFlow::Poll);
                self.redraw();
            }
            Flow::Wait(duration) => {
                self.timer = true;
                event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + duration));
            }
        }
    }

    fn accepts_frames(&self) -> bool {
        let Some(window) = self.window.as_ref() else {
            return false;
        };
        window.spans_surface()
    }
}

impl<H: Handler> ApplicationHandler<Wake> for Host<H> {
    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: StartCause) {
        if !matches!(cause, StartCause::ResumeTimeReached { .. }) {
            return;
        }
        if std::mem::take(&mut self.timer) {
            self.redraw();
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
            return;
        }
        let mut attributes = winit::window::Window::default_attributes()
            .with_title(&self.config.title)
            .with_inner_size(LogicalSize::new(
                f64::from(self.config.width),
                f64::from(self.config.height),
            ));
        if let Some((width, height)) = self.config.minimum_size {
            assert!(
                width > 0 && height > 0,
                "a minimum window size spans a surface"
            );
            attributes = attributes
                .with_min_inner_size(LogicalSize::new(f64::from(width), f64::from(height)));
        }
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Window::new(window),
            Err(error) => {
                self.failure = Some(format!("the platform creates a window: {error}"));
                event_loop.exit();
                return;
            }
        };
        if let Err(error) = self.handler.opened(&window, self.waker.clone()) {
            self.failure = Some(error);
            event_loop.exit();
            return;
        }
        self.last = None;
        self.timer = false;
        window.request_redraw();
        self.window = Some(window);
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: Wake) {
        self.redraw();
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window: winit::window::WindowId,
        event: WindowEvent,
    ) {
        if let WindowEvent::CloseRequested = event {
            let closing = self
                .window
                .as_ref()
                .is_none_or(|window| self.handler.closing(window));
            if closing {
                self.close(event_loop);
            } else {
                self.redraw();
            }
            return;
        }
        if let WindowEvent::Destroyed = event {
            self.close(event_loop);
            return;
        }
        if self.window.is_none() {
            return;
        }
        if let WindowEvent::RedrawRequested = event {
            if !self.accepts_frames() {
                self.last = None;
                self.hold(event_loop, Flow::Idle);
                return;
            }
            let span = self
                .last
                .map_or(Span::Restart, |last| Span::of(Some(last.elapsed())));
            self.last = Some(Instant::now());
            let flow = {
                let window = self
                    .window
                    .as_ref()
                    .expect("a redraw names the window it draws");
                self.handler.frame(window, span)
            };
            self.hold(event_loop, flow);
            return;
        }
        if matches!(event, WindowEvent::Focused(true)) {
            self.last = None;
        }
        let Some(event) = translate(&event) else {
            return;
        };
        {
            let window = self
                .window
                .as_ref()
                .expect("a window event names the window it reports");
            self.handler.event(window, event);
        }
        self.redraw();
    }

    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        self.last = None;
        self.timer = false;
        event_loop.set_control_flow(ControlFlow::Wait);
        let Some(window) = self.window.take() else {
            return;
        };
        self.handler.suspended(&window);
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.finish();
    }
}

fn translate(event: &WindowEvent) -> Option<Event> {
    match event {
        WindowEvent::Resized(size) => Some(Event::Resized {
            width: size.width,
            height: size.height,
        }),
        WindowEvent::ScaleFactorChanged { scale_factor, .. } => Some(Event::ScaleFactorChanged {
            scale_factor: *scale_factor,
        }),
        WindowEvent::Focused(focused) => Some(Event::Focused(*focused)),
        WindowEvent::Occluded(occluded) => Some(Event::Occluded(*occluded)),
        WindowEvent::KeyboardInput {
            event,
            is_synthetic,
            ..
        } => Some(Event::Key {
            code: match event.physical_key {
                PhysicalKey::Code(code) => Some(code),
                PhysicalKey::Unidentified(_) => None,
            },
            pressed: event.state == ElementState::Pressed,
            repeat: event.repeat,
            synthetic: *is_synthetic,
            text: event.text.as_ref().map(ToString::to_string),
        }),
        WindowEvent::Ime(ime) => Some(Event::Ime(match ime {
            winit::event::Ime::Preedit(text, cursor) => Ime::Preedit {
                text: text.clone(),
                cursor: *cursor,
            },
            winit::event::Ime::Commit(text) => Ime::Commit(text.clone()),
            winit::event::Ime::Enabled => Ime::Enabled,
            winit::event::Ime::Disabled => Ime::Disabled,
        })),
        WindowEvent::MouseInput { state, button, .. } => Some(Event::Button {
            button: *button,
            pressed: *state == ElementState::Pressed,
        }),
        WindowEvent::CursorMoved { position, .. } => Some(Event::CursorMoved {
            x: position.x as f32,
            y: position.y as f32,
        }),
        WindowEvent::CursorLeft { .. } => Some(Event::CursorLeft),
        WindowEvent::MouseWheel { delta, phase, .. } => Some(Event::Wheel {
            delta: scroll_of(delta),
            phase: *phase,
        }),
        WindowEvent::ModifiersChanged(modifiers) => Some(Event::Modifiers(modifiers.state())),
        WindowEvent::Touch(touch) => Some(Event::Touch {
            id: touch.id,
            phase: touch.phase,
            position: [touch.location.x as f32, touch.location.y as f32],
            force: touch.force.map(force_of),
        }),
        WindowEvent::PinchGesture { delta, phase, .. } => Some(Event::Gesture(Gesture {
            kind: GestureKind::Pinch,
            delta: [*delta as f32, 0.0],
            phase: *phase,
        })),
        WindowEvent::PanGesture { delta, phase, .. } => Some(Event::Gesture(Gesture {
            kind: GestureKind::Pan,
            delta: [delta.x, delta.y],
            phase: *phase,
        })),
        WindowEvent::RotationGesture { delta, phase, .. } => Some(Event::Gesture(Gesture {
            kind: GestureKind::Rotation,
            delta: [*delta, 0.0],
            phase: *phase,
        })),
        WindowEvent::DoubleTapGesture { .. } => Some(Event::Gesture(Gesture {
            kind: GestureKind::DoubleTap,
            delta: [0.0; 2],
            phase: TouchPhase::Started,
        })),
        _ => None,
    }
}

fn scroll_of(delta: &MouseScrollDelta) -> [f32; 2] {
    match delta {
        MouseScrollDelta::LineDelta(x, y) => [x * LINE_PIXELS, y * LINE_PIXELS],
        MouseScrollDelta::PixelDelta(position) => [position.x as f32, position.y as f32],
    }
}

fn force_of(force: Force) -> f32 {
    match force {
        Force::Calibrated {
            force,
            max_possible_force,
            ..
        } => {
            assert!(
                max_possible_force > 0.0,
                "a touch device reaches a force above zero"
            );
            (force / max_possible_force) as f32
        }
        Force::Normalized(force) => force as f32,
    }
}
