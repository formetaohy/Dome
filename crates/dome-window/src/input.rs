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

impl dome_ecs::State for PointerSource {
    fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
        match self {
            Self::Mouse => {
                state.feed_u32(0);
            }
            Self::Touch(id) => {
                state.feed_u32(1);
                state.feed_u64(*id);
            }
        }
    }
}

impl dome_ecs::State for Pointer {
    fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
        self.source.feed_state(state);
        state.feed_bool(self.pressed);
    }
}

impl dome_ecs::State for Preedit {
    fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
        state.feed_text(&self.text);
        self.cursor.feed_state(state);
    }
}

impl dome_ecs::State for FrameEdges {
    fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
        state.feed_u64(self.keys_pressed.len() as u64);
        for key in &self.keys_pressed {
            state.feed_text(crate::key::key_name(*key));
        }
        state.feed_u64(self.keys_released.len() as u64);
        for key in &self.keys_released {
            state.feed_text(crate::key::key_name(*key));
        }
        state.feed_u64(self.buttons_pressed.len() as u64);
        for button in &self.buttons_pressed {
            state.feed_text(button_name(*button).as_str());
        }
        state.feed_u64(self.buttons_released.len() as u64);
        for button in &self.buttons_released {
            state.feed_text(button_name(*button).as_str());
        }
        state.feed_text(&self.text);
        state.feed_f32(self.cursor_delta[0]);
        state.feed_f32(self.cursor_delta[1]);
        state.feed_f32(self.scroll[0]);
        state.feed_f32(self.scroll[1]);
        match self.scroll_phase {
            Some(phase) => {
                state.feed_bool(true);
                state.feed_text(crate::event::touch_phase_name(phase));
            }
            None => state.feed_bool(false),
        }
        state.feed_u64(self.gestures.len() as u64);
        for gesture in &self.gestures {
            state.feed_text(gesture.kind.name());
            state.feed_f32(gesture.delta[0]);
            state.feed_f32(gesture.delta[1]);
            state.feed_text(crate::event::touch_phase_name(gesture.phase));
        }
    }
}

impl dome_ecs::State for InputState {
    fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
        state.feed_u64(self.keys.len() as u64);
        for key in &self.keys {
            state.feed_text(crate::key::key_name(*key));
        }
        state.feed_u64(self.buttons.len() as u64);
        for button in &self.buttons {
            state.feed_text(button_name(*button).as_str());
        }
        self.cursor.feed_state(state);
        self.pointer.feed_state(state);
        state.feed_u64(self.touches.len() as u64);
        for (id, position) in &self.touches {
            state.feed_u64(*id);
            state.feed_f32(position[0]);
            state.feed_f32(position[1]);
        }
        state.feed_u32(self.modifiers);
        state.feed_bool(self.focused);
        self.preedit.feed_state(state);
    }
}

impl dome_ecs::State for Input {
    fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
        self.state().feed_state(state);
        self.edges.feed_state(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Gesture, GestureKind};

    fn digest<T: dome_ecs::State>(value: &T) -> u64 {
        let mut state = dome_ecs::StateHasher::new();
        value.feed_state(&mut state);
        state.finish()
    }

    fn assert_field<T: dome_ecs::State + Clone>(
        name: &str,
        sample: impl Fn() -> T,
        change: impl Fn(&mut T),
    ) {
        let base = sample();
        let mut held = sample();
        change(&mut held);
        assert_ne!(digest(&base), digest(&held), "{name}");
    }

    #[test]
    fn every_window_input_field_reaches_the_digest() {
        assert_field(
            "pointer_source",
            || PointerSource::Mouse,
            |held| *held = PointerSource::Touch(7),
        );
        assert_field(
            "pointer",
            || Pointer {
                source: PointerSource::Mouse,
                pressed: false,
            },
            |held| held.pressed = true,
        );
        assert_field(
            "pointer.source",
            || Pointer {
                source: PointerSource::Mouse,
                pressed: false,
            },
            |held| held.source = PointerSource::Touch(3),
        );
        assert_field(
            "preedit",
            || Preedit {
                text: String::from("a"),
                cursor: None,
            },
            |held| held.cursor = Some((0, 1)),
        );
        assert_field(
            "preedit.text",
            || Preedit {
                text: String::from("a"),
                cursor: None,
            },
            |held| held.text = String::from("b"),
        );
        assert_field("edges.keys_pressed", FrameEdges::default, |held| {
            held.keys_pressed.push(KeyCode::KeyA)
        });
        assert_field("edges.keys_released", FrameEdges::default, |held| {
            held.keys_released.push(KeyCode::KeyA)
        });
        assert_field("edges.buttons_pressed", FrameEdges::default, |held| {
            held.buttons_pressed.push(MouseButton::Left)
        });
        assert_field("edges.buttons_released", FrameEdges::default, |held| {
            held.buttons_released.push(MouseButton::Left)
        });
        assert_field("edges.text", FrameEdges::default, |held| {
            held.text.push('x')
        });
        assert_field("edges.cursor_delta", FrameEdges::default, |held| {
            held.cursor_delta[0] = 1.0
        });
        assert_field("edges.scroll", FrameEdges::default, |held| {
            held.scroll[1] = 1.0
        });
        assert_field("edges.scroll_phase", FrameEdges::default, |held| {
            held.scroll_phase = Some(TouchPhase::Started)
        });
        assert_field("edges.gestures", FrameEdges::default, |held| {
            held.gestures.push(Gesture {
                kind: GestureKind::Pinch,
                delta: [1.0, 0.0],
                phase: TouchPhase::Moved,
            })
        });
        assert_field("state.keys", InputState::default, |held| {
            held.keys.push(KeyCode::KeyA)
        });
        assert_field("state.buttons", InputState::default, |held| {
            held.buttons.push(MouseButton::Left)
        });
        assert_field("state.cursor", InputState::default, |held| {
            held.cursor = Some([1.0, 2.0])
        });
        assert_field("state.pointer", InputState::default, |held| {
            held.pointer.pressed = true
        });
        assert_field("state.touches", InputState::default, |held| {
            held.touches.push((1, [2.0, 3.0]))
        });
        assert_field("state.modifiers", InputState::default, |held| {
            held.modifiers = 1
        });
        assert_field("state.focused", InputState::default, |held| {
            held.focused = true
        });
        assert_field("state.preedit", InputState::default, |held| {
            held.preedit = Some(Preedit {
                text: String::from("a"),
                cursor: None,
            })
        });
        let mut input = Input::default();
        let rest = digest(&input);
        input.handle(Event::Key {
            code: Some(KeyCode::KeyA),
            pressed: true,
            repeat: false,
            synthetic: false,
            text: Some(String::from("a")),
        });
        assert_ne!(rest, digest(&input));
    }
}
