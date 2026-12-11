use dome_ecs::{Entity, World};
use dome_math::Transform;
use dome_physics::RigidBody;
use dome_toml::{Fields, Toml, floats};
use dome_window::{
    FrameEdges, Gesture, GestureKind, InputState, KeyCode, MouseButton, Pointer, PointerSource,
    Preedit, TouchPhase, button_code, button_name, key_code, key_name,
};
use std::path::Path;

const FORMAT: &str = "dome_journal";
const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const PRIME: u64 = 0x0000_0100_0000_01b3;

#[derive(Clone, Debug, PartialEq)]
pub struct JournalStep {
    pub input: InputState,
    pub edges: FrameEdges,
    pub digest: u64,
}

pub struct Journal {
    fixed_nanos: u64,
    steps: Vec<JournalStep>,
}

impl Journal {
    pub fn new(fixed: std::time::Duration) -> Self {
        assert!(
            fixed > std::time::Duration::ZERO,
            "a journal of no fixed step replays no frame",
        );
        Self {
            fixed_nanos: u64::try_from(fixed.as_nanos())
                .expect("a fixed step spans fewer than four billion seconds"),
            steps: Vec::new(),
        }
    }

    pub fn fixed_nanos(&self) -> u64 {
        self.fixed_nanos
    }

    pub fn steps(&self) -> &[JournalStep] {
        &self.steps
    }

    pub fn push(&mut self, step: JournalStep) {
        self.steps.push(step);
    }

    pub fn write(&self, path: &Path) -> Result<(), String> {
        let steps = self
            .steps
            .iter()
            .map(|step| Toml::object(step_fields(step)))
            .collect::<Vec<_>>();
        let document = Toml::object([
            ("format", Toml::string(FORMAT)),
            ("fixed_nanos", Toml::whole(self.fixed_nanos)),
            ("steps", Toml::array(steps)),
        ]);
        std::fs::write(path, document.write())
            .map_err(|error| format!("the journal {} writes no text: {error}", path.display()))
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("the journal {} reads no text: {error}", path.display()))?;
        let what = format!("the journal {}", path.display());
        let mut fields = Fields::of(Toml::parse(&text, &what)?, what)?;
        let format = fields
            .need("format")?
            .string_value("the format of a journal")?;
        if format != FORMAT {
            return Err(format!(
                "the journal {} holds the format {format}, not {FORMAT}",
                path.display(),
            ));
        }
        let fixed_nanos = fields
            .need("fixed_nanos")?
            .u64_value("the fixed step of a journal")?;
        let steps = fields
            .need("steps")?
            .array_items("the steps of a journal")?
            .into_iter()
            .enumerate()
            .map(|(index, step)| {
                let what = format!("step {index} of the journal {}", path.display());
                step_of(step, &what)
            })
            .collect::<Result<Vec<_>, String>>()?;
        fields.done()?;
        Ok(Self { fixed_nanos, steps })
    }
}

fn step_fields(step: &JournalStep) -> Vec<(&'static str, Toml)> {
    let input = &step.input;
    let edges = &step.edges;
    vec![
        ("keys", keys_of(&input.keys)),
        ("buttons", buttons_of(&input.buttons)),
        ("cursor", cursor_of(input.cursor)),
        ("pointer", Toml::string(pointer_name(input.pointer.source))),
        ("pointer_pressed", Toml::boolean(input.pointer.pressed)),
        ("touches", touches_of(&input.touches)),
        ("modifiers", Toml::whole(u64::from(input.modifiers))),
        ("focused", Toml::boolean(input.focused)),
        (
            "preedit",
            Toml::string(
                input
                    .preedit
                    .as_ref()
                    .map_or("", |preedit| preedit.text.as_str()),
            ),
        ),
        (
            "preedit_cursor",
            span_of(input.preedit.as_ref().and_then(|preedit| preedit.cursor)),
        ),
        ("pressed", keys_of(&edges.keys_pressed)),
        ("released", keys_of(&edges.keys_released)),
        ("buttons_pressed", buttons_of(&edges.buttons_pressed)),
        ("buttons_released", buttons_of(&edges.buttons_released)),
        ("text", Toml::string(edges.text.as_str())),
        ("cursor_delta", pair(edges.cursor_delta)),
        ("scroll", pair(edges.scroll)),
        (
            "scroll_phase",
            Toml::string(edges.scroll_phase.map_or("", phase_name)),
        ),
        ("gestures", gestures_of(&edges.gestures)),
        ("digest", Toml::string(format!("{:016x}", step.digest))),
    ]
}

fn step_of(value: Toml, what: &str) -> Result<JournalStep, String> {
    let mut fields = Fields::of(value, what)?;
    let keys = read_keys(fields.need("keys")?, what)?;
    let buttons = read_buttons(fields.need("buttons")?, what)?;
    let cursor = read_cursor(fields.need("cursor")?, what)?;
    let pointer = Pointer {
        source: pointer_of(fields.need("pointer")?.string_value(what)?.as_str(), what)?,
        pressed: fields.need("pointer_pressed")?.boolean_value(what)?,
    };
    let touches = read_touches(fields.need("touches")?, what)?;
    let modifiers = u32::try_from(fields.need("modifiers")?.u64_value(what)?)
        .map_err(|_| format!("{what} holds modifiers beyond a word"))?;
    let focused = fields.need("focused")?.boolean_value(what)?;
    let preedit_text = fields.need("preedit")?.string_value(what)?;
    let preedit_cursor = read_span(fields.need("preedit_cursor")?, what)?;
    let preedit = if preedit_text.is_empty() {
        if preedit_cursor.is_some() {
            return Err(format!(
                "{what} holds a preedit cursor without preedit text"
            ));
        }
        None
    } else {
        Some(Preedit {
            text: preedit_text,
            cursor: preedit_cursor,
        })
    };
    let keys_pressed = read_keys(fields.need("pressed")?, what)?;
    let keys_released = read_keys(fields.need("released")?, what)?;
    let buttons_pressed = read_buttons(fields.need("buttons_pressed")?, what)?;
    let buttons_released = read_buttons(fields.need("buttons_released")?, what)?;
    let text = fields.need("text")?.string_value(what)?;
    let cursor_delta = floats(fields.need("cursor_delta")?, what)?;
    let scroll = floats(fields.need("scroll")?, what)?;
    let scroll_phase = match fields.need("scroll_phase")?.string_value(what)?.as_str() {
        "" => None,
        name => Some(
            phase_of(name).ok_or_else(|| format!("{what} names the unknown touch phase {name}"))?,
        ),
    };
    let gestures = read_gestures(fields.need("gestures")?, what)?;
    let digest = u64::from_str_radix(fields.need("digest")?.string_value(what)?.as_str(), 16)
        .map_err(|_| format!("{what} holds no hexadecimal digest"))?;
    fields.done()?;
    Ok(JournalStep {
        input: InputState {
            keys,
            buttons,
            cursor,
            pointer,
            touches,
            modifiers,
            focused,
            preedit,
        },
        edges: FrameEdges {
            keys_pressed,
            keys_released,
            buttons_pressed,
            buttons_released,
            text,
            cursor_delta,
            scroll,
            scroll_phase,
            gestures,
        },
        digest,
    })
}

fn keys_of(keys: &[KeyCode]) -> Toml {
    Toml::array(
        keys.iter()
            .map(|key| Toml::string(key_name(*key)))
            .collect(),
    )
}

fn buttons_of(buttons: &[MouseButton]) -> Toml {
    Toml::array(
        buttons
            .iter()
            .map(|button| Toml::string(button_name(*button)))
            .collect(),
    )
}

fn cursor_of(cursor: Option<[f32; 2]>) -> Toml {
    match cursor {
        Some(cursor) => pair(cursor),
        None => Toml::array(Vec::new()),
    }
}

fn span_of(span: Option<(usize, usize)>) -> Toml {
    match span {
        Some((start, end)) => Toml::array(vec![
            Toml::whole(u64::try_from(start).expect("a preedit cursor fits a journal integer")),
            Toml::whole(u64::try_from(end).expect("a preedit cursor fits a journal integer")),
        ]),
        None => Toml::array(Vec::new()),
    }
}

fn touches_of(touches: &[(u64, [f32; 2])]) -> Toml {
    Toml::array(
        touches
            .iter()
            .map(|(id, position)| {
                Toml::object([
                    ("id", Toml::whole(*id)),
                    ("x", position[0].into()),
                    ("y", position[1].into()),
                ])
            })
            .collect(),
    )
}

fn gestures_of(gestures: &[Gesture]) -> Toml {
    Toml::array(
        gestures
            .iter()
            .map(|gesture| {
                Toml::object([
                    ("kind", Toml::string(gesture_kind_name(gesture.kind))),
                    ("delta", pair(gesture.delta)),
                    ("phase", Toml::string(phase_name(gesture.phase))),
                ])
            })
            .collect(),
    )
}

fn pair(values: [f32; 2]) -> Toml {
    Toml::array(vec![values[0].into(), values[1].into()])
}

fn read_keys(value: Toml, what: &str) -> Result<Vec<KeyCode>, String> {
    value
        .array_items(what)?
        .into_iter()
        .map(|key| {
            let name = key.string_value(what)?;
            key_code(&name).ok_or_else(|| format!("{what} names the unknown key {name}"))
        })
        .collect()
}

fn read_buttons(value: Toml, what: &str) -> Result<Vec<MouseButton>, String> {
    value
        .array_items(what)?
        .into_iter()
        .map(|button| {
            let name = button.string_value(what)?;
            button_code(&name).ok_or_else(|| format!("{what} names the unknown button {name}"))
        })
        .collect()
}

fn read_cursor(value: Toml, what: &str) -> Result<Option<[f32; 2]>, String> {
    let items = value.array_items(what)?;
    match items.len() {
        0 => Ok(None),
        2 => Ok(Some(read_pair(items, what)?)),
        count => Err(format!(
            "{what} holds {count} cursor numbers where none or two stand",
        )),
    }
}

fn read_span(value: Toml, what: &str) -> Result<Option<(usize, usize)>, String> {
    let items = value.array_items(what)?;
    match items.len() {
        0 => Ok(None),
        2 => {
            let mut items = items.into_iter();
            let start = items
                .next()
                .expect("a counted span holds its first number")
                .u64_value(what)?;
            let end = items
                .next()
                .expect("a counted span holds its second number")
                .u64_value(what)?;
            let start = usize::try_from(start)
                .map_err(|_| format!("{what} holds a preedit cursor beyond this machine"))?;
            let end = usize::try_from(end)
                .map_err(|_| format!("{what} holds a preedit cursor beyond this machine"))?;
            Ok(Some((start, end)))
        }
        count => Err(format!(
            "{what} holds {count} preedit cursor numbers where none or two stand",
        )),
    }
}

fn read_touches(value: Toml, what: &str) -> Result<Vec<(u64, [f32; 2])>, String> {
    value
        .array_items(what)?
        .into_iter()
        .map(|touch| {
            let mut fields = Fields::of(touch, what)?;
            let id = fields.need("id")?.u64_value(what)?;
            let x = fields.need("x")?.f32_value(what)?;
            let y = fields.need("y")?.f32_value(what)?;
            fields.done()?;
            Ok((id, [x, y]))
        })
        .collect()
}

fn read_gestures(value: Toml, what: &str) -> Result<Vec<Gesture>, String> {
    value
        .array_items(what)?
        .into_iter()
        .map(|gesture| {
            let mut fields = Fields::of(gesture, what)?;
            let kind = fields.need("kind")?.string_value(what)?;
            let kind = gesture_kind_of(&kind)
                .ok_or_else(|| format!("{what} names the unknown gesture {kind}"))?;
            let delta = read_pair(fields.need("delta")?.array_items(what)?, what)?;
            let phase = fields.need("phase")?.string_value(what)?;
            let phase = phase_of(&phase)
                .ok_or_else(|| format!("{what} names the unknown touch phase {phase}"))?;
            fields.done()?;
            Ok(Gesture { kind, delta, phase })
        })
        .collect()
}

fn read_pair(items: Vec<Toml>, what: &str) -> Result<[f32; 2], String> {
    let mut items = items.into_iter();
    let first = items
        .next()
        .expect("a counted pair holds its first number")
        .f32_value(what)?;
    let second = items
        .next()
        .expect("a counted pair holds its second number")
        .f32_value(what)?;
    Ok([first, second])
}

fn pointer_name(source: PointerSource) -> String {
    match source {
        PointerSource::Mouse => String::from("Mouse"),
        PointerSource::Touch(id) => format!("Touch({id})"),
    }
}

fn pointer_of(name: &str, what: &str) -> Result<PointerSource, String> {
    if name == "Mouse" {
        return Ok(PointerSource::Mouse);
    }
    let Some(id) = name
        .strip_prefix("Touch(")
        .and_then(|held| held.strip_suffix(')'))
    else {
        return Err(format!("{what} names the unknown pointer {name}"));
    };
    let id = id
        .parse()
        .map_err(|_| format!("{what} names the unknown pointer {name}"))?;
    Ok(PointerSource::Touch(id))
}

fn gesture_kind_name(kind: GestureKind) -> &'static str {
    match kind {
        GestureKind::Pinch => "Pinch",
        GestureKind::Pan => "Pan",
        GestureKind::Rotation => "Rotation",
        GestureKind::DoubleTap => "DoubleTap",
    }
}

fn gesture_kind_of(name: &str) -> Option<GestureKind> {
    Some(match name {
        "Pinch" => GestureKind::Pinch,
        "Pan" => GestureKind::Pan,
        "Rotation" => GestureKind::Rotation,
        "DoubleTap" => GestureKind::DoubleTap,
        _ => return None,
    })
}

fn phase_name(phase: TouchPhase) -> &'static str {
    match phase {
        TouchPhase::Started => "Started",
        TouchPhase::Moved => "Moved",
        TouchPhase::Ended => "Ended",
        TouchPhase::Cancelled => "Cancelled",
    }
}

fn phase_of(name: &str) -> Option<TouchPhase> {
    Some(match name {
        "Started" => TouchPhase::Started,
        "Moved" => TouchPhase::Moved,
        "Ended" => TouchPhase::Ended,
        "Cancelled" => TouchPhase::Cancelled,
        _ => return None,
    })
}

pub fn state_digest(world: &World) -> u64 {
    let mut hash = OFFSET;
    let mut transforms = world.iter::<Transform>().collect::<Vec<_>>();
    transforms.sort_unstable_by_key(|(entity, _)| *entity);
    for (entity, transform) in transforms {
        feed_entity(&mut hash, entity);
        feed_transform(&mut hash, transform);
    }
    let mut bodies = world.iter::<RigidBody>().collect::<Vec<_>>();
    bodies.sort_unstable_by_key(|(entity, _)| *entity);
    for (entity, body) in bodies {
        feed_entity(&mut hash, entity);
        for value in [
            body.linear_velocity().x,
            body.linear_velocity().y,
            body.linear_velocity().z,
            body.angular_velocity().x,
            body.angular_velocity().y,
            body.angular_velocity().z,
        ] {
            feed_f32(&mut hash, value);
        }
        feed_u32(&mut hash, u32::from(body.is_sleeping()));
    }
    hash
}

fn feed_entity(hash: &mut u64, entity: Entity) {
    feed_u32(hash, entity.index());
    feed_u64(hash, entity.generation());
}

fn feed_transform(hash: &mut u64, transform: &Transform) {
    for value in [
        transform.translation.x,
        transform.translation.y,
        transform.translation.z,
        transform.rotation.x,
        transform.rotation.y,
        transform.rotation.z,
        transform.rotation.w,
        transform.scale.x,
        transform.scale.y,
        transform.scale.z,
    ] {
        feed_f32(hash, value);
    }
}

fn feed_f32(hash: &mut u64, value: f32) {
    feed(hash, &value.to_bits().to_le_bytes());
}

fn feed_u32(hash: &mut u64, value: u32) {
    feed(hash, &value.to_le_bytes());
}

fn feed_u64(hash: &mut u64, value: u64) {
    feed(hash, &value.to_le_bytes());
}

fn feed(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(PRIME);
    }
}
