pub use winit::event::{MouseButton, TouchPhase};
pub use winit::keyboard::{KeyCode, ModifiersState};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ime {
    Preedit {
        text: String,
        cursor: Option<(usize, usize)>,
    },
    Commit(String),
    Enabled,
    Disabled,
}

pub const GESTURE_KIND_NAMES: &[&str] = &["Pinch", "Pan", "Rotation", "DoubleTap"];
pub const TOUCH_PHASE_NAMES: &[&str] = &["Started", "Moved", "Ended", "Cancelled"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GestureKind {
    Pinch,
    Pan,
    Rotation,
    DoubleTap,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gesture {
    pub kind: GestureKind,
    pub delta: [f32; 2],
    pub phase: TouchPhase,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Resized {
        width: u32,
        height: u32,
    },
    ScaleFactorChanged {
        scale_factor: f64,
    },
    Focused(bool),
    Occluded(bool),
    Key {
        code: Option<KeyCode>,
        pressed: bool,
        repeat: bool,
        synthetic: bool,
        text: Option<String>,
    },
    Ime(Ime),
    Button {
        button: MouseButton,
        pressed: bool,
    },
    CursorMoved {
        x: f32,
        y: f32,
    },
    CursorLeft,
    Wheel {
        delta: [f32; 2],
        phase: TouchPhase,
    },
    Modifiers(ModifiersState),
    Touch {
        id: u64,
        phase: TouchPhase,
        position: [f32; 2],
        force: Option<f32>,
    },
    Gesture(Gesture),
}
