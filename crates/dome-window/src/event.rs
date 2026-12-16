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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GestureKind {
    Pinch,
    Pan,
    Rotation,
    DoubleTap,
}

impl GestureKind {
    pub const ALL: [Self; 4] = [Self::Pinch, Self::Pan, Self::Rotation, Self::DoubleTap];
    pub const NAMES: &'static [&'static str] = &Self::names();

    const fn names() -> [&'static str; 4] {
        let all = Self::ALL;
        let mut names = [""; 4];
        let mut index = 0;
        while index < 4 {
            names[index] = all[index].name();
            index += 1;
        }
        names
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Pinch => "Pinch",
            Self::Pan => "Pan",
            Self::Rotation => "Rotation",
            Self::DoubleTap => "DoubleTap",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|held| held.name() == name)
    }
}

pub const GESTURE_KIND_NAMES: &[&str] = GestureKind::NAMES;

const TOUCH_PHASES: [(&str, TouchPhase); 4] = [
    ("Started", TouchPhase::Started),
    ("Moved", TouchPhase::Moved),
    ("Ended", TouchPhase::Ended),
    ("Cancelled", TouchPhase::Cancelled),
];

const fn phase_names() -> [&'static str; 4] {
    let mut names = [""; 4];
    let mut index = 0;
    while index < 4 {
        names[index] = TOUCH_PHASES[index].0;
        index += 1;
    }
    names
}

pub const TOUCH_PHASE_NAMES: &[&str] = &phase_names();

pub fn touch_phase_name(phase: TouchPhase) -> &'static str {
    TOUCH_PHASES
        .iter()
        .find(|(_, held)| *held == phase)
        .map(|(name, _)| *name)
        .expect("a touch phase maps to its name")
}

pub fn touch_phase_of(name: &str) -> Option<TouchPhase> {
    TOUCH_PHASES
        .iter()
        .find(|(held, _)| *held == name)
        .map(|(_, phase)| *phase)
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
