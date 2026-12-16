use crate::event::{Event, Gesture, Ime, KeyCode, ModifiersState, MouseButton, TouchPhase};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointerSource {
    #[default]
    Mouse,
    Touch(u64),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pointer {
    pub source: PointerSource,
    pub pressed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preedit {
    pub text: String,
    pub cursor: Option<(usize, usize)>,
}

impl Preedit {
    pub fn validate(&self, what: &str) -> Result<(), String> {
        let Some((start, end)) = self.cursor else {
            return Ok(());
        };
        if start > end || end > self.text.len() {
            return Err(format!(
                "{what} holds the preedit cursor {start}..{end} of {} bytes",
                self.text.len()
            ));
        }
        if !self.text.is_char_boundary(start) || !self.text.is_char_boundary(end) {
            return Err(format!(
                "{what} holds the preedit cursor {start}..{end} inside a character"
            ));
        }
        Ok(())
    }
}

pub fn modifiers_of(bits: u32) -> Option<ModifiersState> {
    ModifiersState::from_bits(bits)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameEdges {
    pub keys_pressed: Vec<KeyCode>,
    pub keys_released: Vec<KeyCode>,
    pub buttons_pressed: Vec<MouseButton>,
    pub buttons_released: Vec<MouseButton>,
    pub text: String,
    pub cursor_delta: [f32; 2],
    pub scroll: [f32; 2],
    pub scroll_phase: Option<TouchPhase>,
    pub gestures: Vec<Gesture>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputState {
    pub keys: Vec<KeyCode>,
    pub buttons: Vec<MouseButton>,
    pub cursor: Option<[f32; 2]>,
    pub pointer: Pointer,
    pub touches: Vec<(u64, [f32; 2])>,
    pub modifiers: u32,
    pub focused: bool,
    pub preedit: Option<Preedit>,
}

#[derive(Debug, Default)]
pub struct Input {
    keys: BTreeSet<KeyCode>,
    buttons: BTreeSet<MouseButton>,
    cursor: Option<[f32; 2]>,
    pointer: Pointer,
    touches: BTreeMap<u64, [f32; 2]>,
    modifiers: ModifiersState,
    focused: bool,
    preedit: Option<Preedit>,
    edges: FrameEdges,
}

impl Input {
    pub fn from_state(state: InputState) -> Self {
        Self {
            keys: state.keys.into_iter().collect(),
            buttons: state.buttons.into_iter().collect(),
            cursor: state.cursor,
            pointer: state.pointer,
            touches: state.touches.into_iter().collect(),
            modifiers: ModifiersState::from_bits(state.modifiers).unwrap_or_else(|| {
                panic!(
                    "an input state holds the unknown modifier bits {}",
                    state.modifiers
                )
            }),
            focused: state.focused,
            preedit: state.preedit,
            edges: FrameEdges::default(),
        }
    }

    pub fn state(&self) -> InputState {
        InputState {
            keys: self.keys.iter().copied().collect(),
            buttons: self.buttons.iter().copied().collect(),
            cursor: self.cursor,
            pointer: self.pointer,
            touches: self
                .touches
                .iter()
                .map(|(id, position)| (*id, *position))
                .collect(),
            modifiers: self.modifiers.bits(),
            focused: self.focused,
            preedit: self.preedit.clone(),
        }
    }

    pub fn edges(&self) -> &FrameEdges {
        &self.edges
    }

    pub fn take_edges(&mut self) -> FrameEdges {
        std::mem::take(&mut self.edges)
    }

    pub fn resume(&mut self) {
        let held = std::mem::take(&mut self.edges);
        self.edges = FrameEdges {
            keys_released: held.keys_released,
            buttons_released: held.buttons_released,
            ..FrameEdges::default()
        };
    }

    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Key {
                code,
                pressed,
                repeat,
                synthetic,
                text,
            } => {
                if pressed
                    && !synthetic
                    && let Some(text) = text
                {
                    self.push_text(&text);
                }
                if let Some(code) = code {
                    if pressed {
                        let fresh = self.keys.insert(code);
                        if !synthetic && (fresh || !repeat) {
                            self.edges.keys_pressed.push(code);
                        }
                    } else {
                        let held = self.keys.remove(&code);
                        if held && !synthetic {
                            self.edges.keys_released.push(code);
                        }
                    }
                }
            }
            Event::Ime(Ime::Preedit { text, cursor }) => {
                self.preedit = (!text.is_empty()).then_some(Preedit { text, cursor });
            }
            Event::Ime(Ime::Commit(text)) => {
                self.push_text(&text);
                self.preedit = None;
            }
            Event::Ime(Ime::Enabled) => {}
            Event::Ime(Ime::Disabled) => self.preedit = None,
            Event::Button { button, pressed } => {
                if pressed {
                    if self.buttons.insert(button) {
                        self.edges.buttons_pressed.push(button);
                    }
                    if button == MouseButton::Left {
                        self.pointer = Pointer {
                            source: PointerSource::Mouse,
                            pressed: true,
                        };
                    }
                } else if self.buttons.remove(&button) {
                    self.edges.buttons_released.push(button);
                    if button == MouseButton::Left && self.pointer.source == PointerSource::Mouse {
                        self.pointer = Pointer {
                            source: PointerSource::Mouse,
                            pressed: false,
                        };
                    }
                }
            }
            Event::CursorMoved { x, y } => {
                self.travel([x, y]);
                if !self.pointer.pressed {
                    self.pointer.source = PointerSource::Mouse;
                }
            }
            Event::CursorLeft => self.cursor = None,
            Event::Wheel { delta, phase } => {
                self.edges.scroll[0] += delta[0];
                self.edges.scroll[1] += delta[1];
                self.edges.scroll_phase = Some(phase);
            }
            Event::Modifiers(modifiers) => self.modifiers = modifiers,
            Event::Focused(focused) => {
                self.focused = focused;
                if !focused {
                    self.edges
                        .keys_released
                        .extend(std::mem::take(&mut self.keys));
                    self.edges
                        .buttons_released
                        .extend(std::mem::take(&mut self.buttons));
                    self.cursor = None;
                    self.pointer = Pointer::default();
                    self.touches.clear();
                    self.modifiers = ModifiersState::empty();
                    self.preedit = None;
                }
            }
            Event::Touch {
                id,
                phase,
                position,
                ..
            } => match phase {
                TouchPhase::Started => {
                    self.touches.insert(id, position);
                    if !self.pointer.pressed {
                        self.pointer = Pointer {
                            source: PointerSource::Touch(id),
                            pressed: true,
                        };
                        self.cursor = Some(position);
                    }
                }
                TouchPhase::Moved => {
                    let previous = self.touches.insert(id, position);
                    if self.pointer.source == PointerSource::Touch(id) {
                        if let Some(previous) = previous {
                            self.edges.cursor_delta[0] += position[0] - previous[0];
                            self.edges.cursor_delta[1] += position[1] - previous[1];
                        }
                        self.cursor = Some(position);
                    }
                }
                TouchPhase::Ended | TouchPhase::Cancelled => {
                    self.touches.remove(&id);
                    if self.pointer.source == PointerSource::Touch(id) {
                        self.pointer = Pointer {
                            source: PointerSource::Touch(id),
                            pressed: false,
                        };
                        self.cursor = None;
                    }
                }
            },
            Event::Gesture(gesture) => self.edges.gestures.push(gesture),
            Event::Resized { .. } | Event::ScaleFactorChanged { .. } | Event::Occluded(_) => {}
        }
    }

    fn travel(&mut self, position: [f32; 2]) {
        if let Some(previous) = self.cursor {
            self.edges.cursor_delta[0] += position[0] - previous[0];
            self.edges.cursor_delta[1] += position[1] - previous[1];
        }
        self.cursor = Some(position);
    }

    fn push_text(&mut self, text: &str) {
        self.edges.text.push_str(text);
    }

    pub fn keys(&self) -> impl Iterator<Item = KeyCode> + '_ {
        self.keys.iter().copied()
    }

    pub fn buttons(&self) -> impl Iterator<Item = MouseButton> + '_ {
        self.buttons.iter().copied()
    }

    pub fn touches(&self) -> impl Iterator<Item = (u64, [f32; 2])> + '_ {
        self.touches.iter().map(|(id, position)| (*id, *position))
    }

    pub fn key_down(&self, key: KeyCode) -> bool {
        self.keys.contains(&key)
    }

    pub fn button_down(&self, button: MouseButton) -> bool {
        self.buttons.contains(&button)
    }

    pub fn cursor(&self) -> Option<[f32; 2]> {
        self.cursor
    }

    pub fn pointer(&self) -> Pointer {
        self.pointer
    }

    pub fn modifiers(&self) -> ModifiersState {
        self.modifiers
    }

    pub fn preedit(&self) -> Option<&Preedit> {
        self.preedit.as_ref()
    }

    pub fn focused(&self) -> bool {
        self.focused
    }
}

const BUTTONS: [(&str, MouseButton); 5] = [
    ("Left", MouseButton::Left),
    ("Right", MouseButton::Right),
    ("Middle", MouseButton::Middle),
    ("Back", MouseButton::Back),
    ("Forward", MouseButton::Forward),
];

const fn button_names() -> [&'static str; 5] {
    let mut names = [""; 5];
    let mut index = 0;
    while index < 5 {
        names[index] = BUTTONS[index].0;
        index += 1;
    }
    names
}

pub const BUTTON_NAMES: &[&str] = &button_names();

pub fn button_name(button: MouseButton) -> String {
    if let Some((name, _)) = BUTTONS.iter().find(|(_, held)| *held == button) {
        return String::from(*name);
    }
    match button {
        MouseButton::Other(code) => format!("Other({code})"),
        other => panic!("the mouse button {other:?} holds no name"),
    }
}

pub fn button_code(name: &str) -> Option<MouseButton> {
    if let Some((_, button)) = BUTTONS.iter().find(|(held, _)| *held == name) {
        return Some(*button);
    }
    let code = name.strip_prefix("Other(")?.strip_suffix(')')?;
    Some(MouseButton::Other(code.parse().ok()?))
}
