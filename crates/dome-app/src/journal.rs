use dome_ecs::{StateHasher, World};
use dome_scene::{
    FieldMetadata, FieldRange, FieldType, LengthRange, ObjectFields, ObjectSpec, VectorSize,
    described_object,
};
use dome_schema::SchemaFragment;
use dome_toml::{Toml, floats};
use dome_window::{
    FrameEdges, Gesture, GestureKind, InputState, KeyCode, MouseButton, Pointer, PointerSource,
    Preedit, button_code, button_name, key_code, key_name, modifiers_of, touch_phase_name,
    touch_phase_of,
};
use std::path::Path;

const FORMAT: &str = "dome_journal";

static JOURNAL_ENUMS: &[dome_scene::EnumDomain] = &[
    dome_scene::EnumDomain {
        name: "gesture_kind",
        values: dome_window::GESTURE_KIND_NAMES,
    },
    dome_scene::EnumDomain {
        name: "key",
        values: dome_window::KEY_NAMES,
    },
    dome_scene::EnumDomain {
        name: "mouse_button",
        values: dome_window::BUTTON_NAMES,
    },
    dome_scene::EnumDomain {
        name: "touch_phase",
        values: dome_window::TOUCH_PHASE_NAMES,
    },
];

const fn field(
    name: &'static str,
    kind: FieldType,
    range: Option<FieldRange>,
    domain: Option<&'static str>,
) -> FieldMetadata<'static> {
    FieldMetadata {
        name,
        kind,
        range,
        domain,
        references: &[],
        allow_empty: false,
    }
}

const fn text(name: &'static str) -> FieldMetadata<'static> {
    field(name, FieldType::Text, None, None)
}

const fn empty_allowed_text(name: &'static str) -> FieldMetadata<'static> {
    FieldMetadata {
        name,
        kind: FieldType::Text,
        range: None,
        domain: None,
        references: &[],
        allow_empty: true,
    }
}

const fn domain_text(name: &'static str, domain: &'static str) -> FieldMetadata<'static> {
    field(name, FieldType::Text, None, Some(domain))
}

const fn optional_domain_text(name: &'static str, domain: &'static str) -> FieldMetadata<'static> {
    FieldMetadata {
        name,
        kind: FieldType::Text,
        range: None,
        domain: Some(domain),
        references: &[],
        allow_empty: true,
    }
}

const fn texts(name: &'static str, domain: Option<&'static str>) -> FieldMetadata<'static> {
    field(name, FieldType::Texts(LengthRange::any()), None, domain)
}

const fn number(name: &'static str) -> FieldMetadata<'static> {
    field(name, FieldType::Number, Some(FieldRange::finite()), None)
}

const fn vector(name: &'static str) -> FieldMetadata<'static> {
    field(
        name,
        FieldType::Vector(VectorSize::Two),
        Some(FieldRange::finite()),
        None,
    )
}

const OBJECTS: FieldType = FieldType::Objects(LengthRange::any());
const PAIR: FieldType = FieldType::Numbers(LengthRange::at_most(2).multiple_of(2));

const ROOT_META: [FieldMetadata<'static>; 3] = [
    text("format"),
    field(
        "fixed_nanos",
        FieldType::Whole,
        Some(FieldRange::positive()),
        None,
    ),
    field("steps", OBJECTS, None, None),
];

const STEP_META: [FieldMetadata<'static>; 20] = [
    texts("keys", Some("key")),
    texts("buttons", Some("mouse_button")),
    field("cursor", PAIR, Some(FieldRange::finite()), None),
    text("pointer"),
    field("pointer_pressed", FieldType::Bool, None, None),
    field("touches", OBJECTS, None, None),
    field(
        "modifiers",
        FieldType::Whole,
        Some(FieldRange::non_negative()),
        None,
    ),
    field("focused", FieldType::Bool, None, None),
    empty_allowed_text("preedit"),
    field(
        "preedit_cursor",
        PAIR,
        Some(FieldRange::non_negative()),
        None,
    ),
    texts("pressed", Some("key")),
    texts("released", Some("key")),
    texts("buttons_pressed", Some("mouse_button")),
    texts("buttons_released", Some("mouse_button")),
    empty_allowed_text("text"),
    vector("cursor_delta"),
    vector("scroll"),
    optional_domain_text("scroll_phase", "touch_phase"),
    field("gestures", OBJECTS, None, None),
    text("digest"),
];

const TOUCH_META: [FieldMetadata<'static>; 3] = [
    field(
        "id",
        FieldType::Whole,
        Some(FieldRange::non_negative()),
        None,
    ),
    number("x"),
    number("y"),
];

const GESTURE_META: [FieldMetadata<'static>; 3] = [
    domain_text("kind", "gesture_kind"),
    vector("delta"),
    domain_text("phase", "touch_phase"),
];

const fn names<const N: usize>(fields: &[FieldMetadata<'static>; N]) -> [&'static str; N] {
    let mut names = [""; N];
    let mut index = 0;
    while index < N {
        names[index] = fields[index].name;
        index += 1;
    }
    names
}

const ROOT_FIELDS: &[&str] = &names(&ROOT_META);
const STEP_FIELDS: &[&str] = &names(&STEP_META);
const TOUCH_FIELDS: &[&str] = &names(&TOUCH_META);
const GESTURE_FIELDS: &[&str] = &names(&GESTURE_META);

fn empty_object() -> Toml {
    Toml::object(std::iter::empty::<(&str, Toml)>())
}

static ROOT_SPEC: ObjectSpec = ObjectSpec {
    fields: &ROOT_META,
    required: ROOT_FIELDS,
    defaults: empty_object,
    domains: JOURNAL_ENUMS,
    format: Some(FORMAT),
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static STEP_SPEC: ObjectSpec = ObjectSpec {
    fields: &STEP_META,
    required: STEP_FIELDS,
    defaults: empty_object,
    domains: JOURNAL_ENUMS,
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static TOUCH_SPEC: ObjectSpec = ObjectSpec {
    fields: &TOUCH_META,
    required: TOUCH_FIELDS,
    defaults: empty_object,
    domains: JOURNAL_ENUMS,
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static GESTURE_SPEC: ObjectSpec = ObjectSpec {
    fields: &GESTURE_META,
    required: GESTURE_FIELDS,
    defaults: empty_object,
    domains: JOURNAL_ENUMS,
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

pub fn journal_schema() -> SchemaFragment {
    let value = dome_scene::format_object(
        ROOT_SPEC
            .format
            .expect("the journal root spec declares its format"),
        &ROOT_SPEC,
        &["journal.step", "journal.touch", "journal.gesture"],
    );
    let empty_defaults = || Toml::object(std::iter::empty::<(&str, Toml)>());
    SchemaFragment::new(
        "journal",
        value,
        vec![
            described_object("journal.step", &STEP_META, STEP_FIELDS, empty_defaults()),
            described_object("journal.touch", &TOUCH_META, TOUCH_FIELDS, empty_defaults()),
            described_object(
                "journal.gesture",
                &GESTURE_META,
                GESTURE_FIELDS,
                empty_defaults(),
            ),
        ],
    )
    .with_enums(JOURNAL_ENUMS)
}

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
        let document = Toml::parse(&text, &what)?;
        let mut fields = ObjectFields::of(&ROOT_SPEC, document, &what)?;
        let format = fields
            .take("format")?
            .string_value("the format of a journal")?;
        let expected = ROOT_SPEC
            .format
            .expect("the journal root spec declares its format");
        if format != expected {
            return Err(format!(
                "the journal {} holds the format {format}, not {expected}",
                path.display(),
            ));
        }
        let fixed_nanos = fields
            .take("fixed_nanos")?
            .u64_value("the fixed step of a journal")?;
        let steps = fields
            .take("steps")?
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
    let fields = vec![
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
            Toml::string(edges.scroll_phase.map_or("", touch_phase_name)),
        ),
        ("gestures", gestures_of(&edges.gestures)),
        ("digest", Toml::string(format!("{:016x}", step.digest))),
    ];
    debug_assert_eq!(
        fields.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        STEP_FIELDS,
    );
    fields
}

fn step_of(value: Toml, what: &str) -> Result<JournalStep, String> {
    let mut fields = ObjectFields::of(&STEP_SPEC, value, what)?;
    let keys = read_keys(fields.take("keys")?, what)?;
    let buttons = read_buttons(fields.take("buttons")?, what)?;
    let cursor = read_cursor(fields.take("cursor")?, what)?;
    let pointer = Pointer {
        source: pointer_of(fields.take("pointer")?.string_value(what)?.as_str(), what)?,
        pressed: fields.take("pointer_pressed")?.boolean_value(what)?,
    };
    let touches = read_touches(fields.take("touches")?, what)?;
    let raw_modifiers = fields.take("modifiers")?.u64_value(what)?;
    let modifier_bits = u32::try_from(raw_modifiers)
        .map_err(|_| format!("{what} holds modifiers beyond a word"))?;
    let modifiers = modifiers_of(modifier_bits)
        .ok_or_else(|| format!("{what} holds modifiers of unknown bits {modifier_bits}"))?
        .bits();
    let focused = fields.take("focused")?.boolean_value(what)?;
    let preedit_text = fields.take("preedit")?.string_value(what)?;
    let preedit_cursor = read_span(fields.take("preedit_cursor")?, what)?;
    let preedit = if preedit_text.is_empty() {
        if preedit_cursor.is_some() {
            return Err(format!(
                "{what} holds a preedit cursor without preedit text"
            ));
        }
        None
    } else {
        let held = Preedit {
            text: preedit_text,
            cursor: preedit_cursor,
        };
        held.validate(what)?;
        Some(held)
    };
    let keys_pressed = read_keys(fields.take("pressed")?, what)?;
    let keys_released = read_keys(fields.take("released")?, what)?;
    let buttons_pressed = read_buttons(fields.take("buttons_pressed")?, what)?;
    let buttons_released = read_buttons(fields.take("buttons_released")?, what)?;
    let text = fields.take("text")?.string_value(what)?;
    let cursor_delta = floats(fields.take("cursor_delta")?, what)?;
    let scroll = floats(fields.take("scroll")?, what)?;
    let scroll_phase = dome_scene::parse_optional_enum_field(
        &STEP_META,
        JOURNAL_ENUMS,
        "scroll_phase",
        fields.take("scroll_phase")?,
        what,
        touch_phase_of,
    )?;
    let gestures = read_gestures(fields.take("gestures")?, what)?;
    let digest = u64::from_str_radix(fields.take("digest")?.string_value(what)?.as_str(), 16)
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
                    ("kind", Toml::string(gesture.kind.name())),
                    ("delta", pair(gesture.delta)),
                    ("phase", Toml::string(touch_phase_name(gesture.phase))),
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
            Ok(key_code(&name).unwrap_or_else(|| {
                panic!("the schema domain key lists {name} which its parser rejects")
            }))
        })
        .collect()
}

fn read_buttons(value: Toml, what: &str) -> Result<Vec<MouseButton>, String> {
    value
        .array_items(what)?
        .into_iter()
        .map(|button| {
            let name = button.string_value(what)?;
            Ok(button_code(&name).unwrap_or_else(|| {
                panic!("the schema domain mouse_button lists {name} which its parser rejects")
            }))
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
        .enumerate()
        .map(|(at, touch)| {
            let what = format!("touch {at} of {what}");
            let mut fields = ObjectFields::of(&TOUCH_SPEC, touch, &what)?;
            let id = fields.take("id")?.u64_value(&what)?;
            let x = fields.take("x")?.f32_value(&what)?;
            let y = fields.take("y")?.f32_value(&what)?;
            fields.done()?;
            Ok((id, [x, y]))
        })
        .collect()
}

fn read_gestures(value: Toml, what: &str) -> Result<Vec<Gesture>, String> {
    value
        .array_items(what)?
        .into_iter()
        .enumerate()
        .map(|(at, gesture)| {
            let what = format!("gesture {at} of {what}");
            let mut fields = ObjectFields::of(&GESTURE_SPEC, gesture, &what)?;
            let kind = dome_scene::parse_enum_field(
                &GESTURE_META,
                JOURNAL_ENUMS,
                "kind",
                fields.take("kind")?,
                &what,
                GestureKind::of,
            )?;
            let delta = read_pair(fields.take("delta")?.array_items(&what)?, &what)?;
            let phase = dome_scene::parse_enum_field(
                &GESTURE_META,
                JOURNAL_ENUMS,
                "phase",
                fields.take("phase")?,
                &what,
                touch_phase_of,
            )?;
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

pub fn state_digest(world: &World) -> u64 {
    let mut state = StateHasher::new();
    world.feed_state(&mut state);
    state.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_window::TouchPhase;

    fn list(value: Toml) -> Vec<String> {
        value
            .array_items("a list")
            .unwrap()
            .into_iter()
            .map(|item| item.string_value("a list item").unwrap())
            .collect()
    }

    fn object_fields(object: Toml) -> Vec<(String, Toml)> {
        object.object_fields("an object").unwrap()
    }

    fn field(fields: &[(String, Toml)], name: &str) -> Toml {
        fields
            .iter()
            .find(|(key, _)| key == name)
            .unwrap_or_else(|| panic!("the object holds {name}"))
            .1
            .clone()
    }

    #[test]
    fn journal_metadata_drives_parsing_validation() {
        let step = JournalStep {
            input: InputState {
                keys: vec![KeyCode::KeyA, KeyCode::Space],
                cursor: Some([1.0, 2.0]),
                touches: vec![(3, [4.0, 5.0])],
                ..InputState::default()
            },
            edges: FrameEdges {
                gestures: vec![Gesture {
                    kind: GestureKind::DoubleTap,
                    delta: [0.5, 0.0],
                    phase: TouchPhase::Ended,
                }],
                scroll_phase: None,
                ..FrameEdges::default()
            },
            digest: 7,
        };
        let written = Toml::object(step_fields(&step));
        dome_scene::check_object_fields(&STEP_META, &written, JOURNAL_ENUMS, "the step")
            .expect("the written step satisfies its metadata");
        let parsed = step_of(written, "the step").expect("the step parses");
        assert_eq!(parsed, step);
        assert_eq!(
            dome_scene::parse_optional_enum_field(
                &STEP_META,
                JOURNAL_ENUMS,
                "scroll_phase",
                Toml::string(""),
                "the step",
                touch_phase_of,
            )
            .unwrap(),
            None
        );
        assert_eq!(
            dome_scene::parse_optional_enum_field(
                &STEP_META,
                JOURNAL_ENUMS,
                "scroll_phase",
                Toml::string("Moved"),
                "the step",
                touch_phase_of,
            )
            .unwrap(),
            Some(TouchPhase::Moved)
        );
        assert!(
            dome_scene::parse_optional_enum_field(
                &STEP_META,
                JOURNAL_ENUMS,
                "scroll_phase",
                Toml::string("Unknown"),
                "the step",
                touch_phase_of,
            )
            .is_err()
        );
        let bad = Toml::object([("keys", Toml::array(vec![Toml::string("NotAKey")]))]);
        let error = dome_scene::check_object_fields(&STEP_META, &bad, JOURNAL_ENUMS, "the step")
            .expect_err("the key domain rejects an unknown key");
        assert!(error.contains("NotAKey"), "{error}");
        let bad = Toml::object([("id", Toml::string("x"))]);
        dome_scene::check_object_fields(&TOUCH_META, &bad, JOURNAL_ENUMS, "the touch")
            .expect_err("the touch metadata rejects a text id");
        let bad = Toml::object([
            ("kind", Toml::string("Twist")),
            ("delta", Toml::array(vec![Toml::from(0.0), Toml::from(0.0)])),
            ("phase", Toml::string("Moved")),
        ]);
        let error =
            dome_scene::check_object_fields(&GESTURE_META, &bad, JOURNAL_ENUMS, "the gesture")
                .expect_err("the gesture domain rejects an unknown kind");
        assert!(error.contains("Twist"), "{error}");
        let bad = Toml::object([
            ("id", Toml::whole(1)),
            ("x", Toml::from(0.0)),
            ("y", Toml::from(0.0)),
        ]);
        dome_scene::check_object_fields(&TOUCH_META, &bad, JOURNAL_ENUMS, "the touch")
            .expect("touch metadata accepts whole id and finite coordinates");
        let mut journal = Journal::new(std::time::Duration::from_nanos(16_666_667));
        journal.push(step);
        let path = std::env::temp_dir().join(format!("dome-journal-{}.toml", std::process::id()));
        journal.write(&path).expect("the journal writes");
        let loaded = Journal::load(&path).expect("the journal loads");
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.fixed_nanos(), journal.fixed_nanos());
        assert_eq!(loaded.steps(), journal.steps());
    }

    #[test]
    fn journal_schema_declares_string_domains() {
        let fragment = journal_schema();
        let domains = fragment
            .enums
            .iter()
            .map(|domain| (domain.name, domain.values))
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(domains.get("key").copied(), Some(dome_window::KEY_NAMES));
        assert_eq!(
            domains.get("mouse_button").copied(),
            Some(dome_window::BUTTON_NAMES)
        );
        assert_eq!(
            domains.get("gesture_kind").copied(),
            Some(dome_window::GESTURE_KIND_NAMES)
        );
        assert_eq!(
            domains.get("touch_phase").copied(),
            Some(dome_window::TOUCH_PHASE_NAMES)
        );
        for name in dome_window::KEY_NAMES {
            assert!(key_code(name).is_some(), "{name}");
        }
        for name in dome_window::BUTTON_NAMES {
            assert!(button_code(name).is_some(), "{name}");
        }
        for name in dome_window::GESTURE_KIND_NAMES {
            assert!(GestureKind::of(name).is_some(), "{name}");
        }
        for name in dome_window::TOUCH_PHASE_NAMES {
            assert!(touch_phase_of(name).is_some(), "{name}");
        }
        let objects = fragment
            .objects
            .into_iter()
            .map(|object| {
                let held = object_fields(object);
                (field(&held, "name").string_value("name").unwrap(), held)
            })
            .collect::<Vec<_>>();
        let enums_of = |name: &str| {
            let (_, held) = objects
                .iter()
                .find(|(held, _)| held == name)
                .unwrap_or_else(|| panic!("the schema describes {name}"));
            let enums = field(held, "enums").object_fields("journal enums").unwrap();
            enums
                .into_iter()
                .map(|(field, domain)| (field, domain.string_value("domain").unwrap()))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let step = enums_of("journal.step");
        assert_eq!(step.get("keys").map(String::as_str), Some("key"));
        assert_eq!(step.get("pressed").map(String::as_str), Some("key"));
        assert_eq!(step.get("released").map(String::as_str), Some("key"));
        assert_eq!(
            step.get("buttons").map(String::as_str),
            Some("mouse_button")
        );
        assert_eq!(
            step.get("buttons_pressed").map(String::as_str),
            Some("mouse_button")
        );
        assert_eq!(
            step.get("buttons_released").map(String::as_str),
            Some("mouse_button")
        );
        assert_eq!(
            step.get("scroll_phase").map(String::as_str),
            Some("touch_phase")
        );
        let gesture = enums_of("journal.gesture");
        assert_eq!(
            gesture.get("kind").map(String::as_str),
            Some("gesture_kind")
        );
        assert_eq!(
            gesture.get("phase").map(String::as_str),
            Some("touch_phase")
        );
    }

    #[test]
    fn journal_schema_matches_the_written_document_fields() {
        let step = JournalStep {
            input: InputState {
                touches: vec![(7, [1.5, 2.5])],
                ..InputState::default()
            },
            edges: FrameEdges {
                gestures: vec![Gesture {
                    kind: GestureKind::Pinch,
                    delta: [0.25, 0.0],
                    phase: TouchPhase::Moved,
                }],
                ..FrameEdges::default()
            },
            digest: 42,
        };
        let written = object_fields(Toml::object(step_fields(&step)));
        assert_eq!(
            written
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            STEP_FIELDS
        );
        let touches = field(&written, "touches").array_items("touches").unwrap();
        let touch = object_fields(touches[0].clone());
        assert_eq!(
            touch
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            TOUCH_FIELDS
        );
        let gestures = field(&written, "gestures").array_items("gestures").unwrap();
        let gesture = object_fields(gestures[0].clone());
        assert_eq!(
            gesture
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            GESTURE_FIELDS
        );
        let document = Toml::object([
            ("format", Toml::string(FORMAT)),
            ("fixed_nanos", Toml::whole(16)),
            ("steps", Toml::array(Vec::new())),
        ]);
        let root = object_fields(document);
        assert_eq!(
            root.iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ROOT_FIELDS
        );
        let fragment = journal_schema();
        assert_eq!(fragment.name, "journal");
        let schema = object_fields(fragment.value);
        assert_eq!(
            field(&schema, "format").string_value("format").unwrap(),
            FORMAT
        );
        assert_eq!(list(field(&schema, "fields")), ROOT_FIELDS);
        assert_eq!(list(field(&schema, "required_fields")), ROOT_FIELDS);
        assert!(
            field(&schema, "defaults")
                .object_fields("defaults")
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            list(field(&schema, "objects")),
            ["journal.step", "journal.touch", "journal.gesture"]
        );
        let objects = fragment
            .objects
            .into_iter()
            .map(|object| {
                let held = object_fields(object);
                (field(&held, "name").string_value("name").unwrap(), held)
            })
            .collect::<Vec<_>>();
        let step_object = &objects
            .iter()
            .find(|(name, _)| name == "journal.step")
            .expect("the schema describes a journal step")
            .1;
        assert_eq!(list(field(step_object, "fields")), STEP_FIELDS);
        assert_eq!(list(field(step_object, "required_fields")), STEP_FIELDS);
    }

    #[test]
    fn journal_schema_declares_typed_objects() {
        let fragment = journal_schema();
        let root = object_fields(fragment.value);
        let types = field(&root, "types").object_fields("root types").unwrap();
        let kind = |fields: &[(String, Toml)], name: &str| {
            fields
                .iter()
                .find(|(key, _)| key == name)
                .unwrap()
                .1
                .clone()
                .string_value("type")
                .unwrap()
        };
        assert_eq!(kind(&types, "format"), "text");
        assert_eq!(kind(&types, "fixed_nanos"), "whole");
        assert_eq!(kind(&types, "steps"), "objects");
        let ranges = field(&root, "ranges").object_fields("root ranges").unwrap();
        let fixed = ranges
            .iter()
            .find(|(key, _)| key == "fixed_nanos")
            .unwrap()
            .1
            .clone()
            .object_fields("range")
            .unwrap();
        assert_eq!(
            fixed
                .iter()
                .find(|(key, _)| key == "min")
                .unwrap()
                .1
                .clone()
                .f32_value("min")
                .unwrap(),
            0.0
        );
        let objects = fragment
            .objects
            .into_iter()
            .map(|object| {
                let held = object_fields(object);
                (field(&held, "name").string_value("name").unwrap(), held)
            })
            .collect::<Vec<_>>();
        let object = |name: &str| {
            objects
                .iter()
                .find(|(held, _)| held == name)
                .unwrap_or_else(|| panic!("the schema describes {name}"))
                .1
                .clone()
        };
        let step = object("journal.step");
        let step_types = field(&step, "types").object_fields("step types").unwrap();
        assert_eq!(kind(&step_types, "cursor"), "numbers");
        assert_eq!(kind(&step_types, "cursor_delta"), "vector");
        assert_eq!(kind(&step_types, "touches"), "objects");
        let dimensions = field(&step, "dimensions")
            .object_fields("step dimensions")
            .unwrap();
        let dimension = |fields: &[(String, Toml)], name: &str| {
            fields
                .iter()
                .find(|(key, _)| key == name)
                .unwrap()
                .1
                .clone()
                .u64_value("dimension")
                .unwrap()
        };
        assert_eq!(dimension(&dimensions, "cursor_delta"), 2);
        assert_eq!(dimension(&dimensions, "scroll"), 2);
        let lengths = field(&step, "lengths")
            .object_fields("step lengths")
            .unwrap();
        let cursor = lengths
            .iter()
            .find(|(key, _)| key == "cursor")
            .unwrap()
            .1
            .clone()
            .object_fields("bounds")
            .unwrap();
        assert_eq!(
            cursor
                .iter()
                .find(|(key, _)| key == "max")
                .unwrap()
                .1
                .clone()
                .u64_value("max")
                .unwrap(),
            2
        );
        assert_eq!(
            cursor
                .iter()
                .find(|(key, _)| key == "multiple_of")
                .unwrap()
                .1
                .clone()
                .u64_value("multiple")
                .unwrap(),
            2
        );
        let touch = object("journal.touch");
        let touch_types = field(&touch, "types").object_fields("touch types").unwrap();
        assert_eq!(kind(&touch_types, "id"), "whole");
        assert_eq!(kind(&touch_types, "x"), "number");
        let gesture = object("journal.gesture");
        let gesture_dimensions = field(&gesture, "dimensions")
            .object_fields("gesture dimensions")
            .unwrap();
        assert_eq!(dimension(&gesture_dimensions, "delta"), 2);
        let gesture_enums = field(&gesture, "enums")
            .object_fields("gesture enums")
            .unwrap();
        assert_eq!(
            gesture_enums
                .iter()
                .find(|(key, _)| key == "phase")
                .unwrap()
                .1
                .clone()
                .string_value("phase")
                .unwrap(),
            "touch_phase"
        );
        let allow_empty = field(&step, "allow_empty")
            .object_fields("step allow empty")
            .unwrap();
        assert_eq!(
            allow_empty
                .iter()
                .map(|(key, _)| key.as_str())
                .collect::<Vec<_>>(),
            ["preedit", "text", "scroll_phase"]
        );
        for (_, held) in &allow_empty {
            assert!(held.clone().boolean_value("allow empty").unwrap());
        }
    }

    fn preedit_step(preedit: Option<Preedit>, modifiers: u32) -> JournalStep {
        JournalStep {
            input: InputState {
                modifiers,
                preedit,
                ..InputState::default()
            },
            edges: FrameEdges::default(),
            digest: 0,
        }
    }

    #[test]
    fn journal_roundtrips_utf8_preedit_and_modifier_bits() {
        let modifiers =
            dome_window::ModifiersState::SHIFT.bits() | dome_window::ModifiersState::CONTROL.bits();
        let step = preedit_step(
            Some(Preedit {
                text: String::from("héllo"),
                cursor: Some((1, 3)),
            }),
            modifiers,
        );
        let written = Toml::object(step_fields(&step));
        let parsed = step_of(written, "the step").expect("the valid preedit parses");
        assert_eq!(parsed, step);
    }

    #[test]
    fn journal_rejects_unknown_modifiers() {
        for modifiers in [dome_window::ModifiersState::all().bits() | 1, u32::MAX] {
            let step = preedit_step(None, modifiers);
            let error = step_of(Toml::object(step_fields(&step)), "the step")
                .expect_err("unknown modifier bits fail");
            assert!(error.contains("modifiers"), "{error}");
        }
        let mut fields = step_fields(&preedit_step(None, 0));
        for (name, value) in &mut fields {
            if *name == "modifiers" {
                *value = Toml::whole(u64::from(u32::MAX) + 1);
            }
        }
        let error =
            step_of(Toml::object(fields), "the step").expect_err("modifiers beyond a word fail");
        assert!(error.contains("modifiers"), "{error}");
    }

    #[test]
    fn journal_rejects_invalid_preedit_spans() {
        for cursor in [(3, 3), (1, 1), (2, 1)] {
            let step = preedit_step(
                Some(Preedit {
                    text: String::from("é"),
                    cursor: Some(cursor),
                }),
                0,
            );
            let error = step_of(Toml::object(step_fields(&step)), "the step")
                .expect_err("an out-of-range or split preedit cursor fails");
            assert!(error.contains("preedit"), "{error}");
        }
    }
}

#[cfg(test)]
mod digest_tests {
    use super::state_digest;
    use dome_ecs::{Component, World};
    use dome_math::Vec3;

    fn with<T: Component>(value: T) -> u64 {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(entity, value);
        state_digest(&world)
    }

    fn changes<T: Component>(before: T, after: T, label: &str) {
        assert_ne!(with(before), with(after), "{label}");
    }

    #[test]
    fn every_scene_component_kind_reaches_the_state_digest() {
        changes(
            dome_render::Camera::new(1.0, 0.1, 100.0),
            dome_render::Camera::new(0.8, 0.1, 100.0),
            "camera",
        );
        changes(
            dome_render::PointLight::new(Vec3::ONE, 1.0, 10.0),
            dome_render::PointLight::new(Vec3::ONE, 2.0, 10.0),
            "point light",
        );
        changes(
            dome_render::DirectionalLight::new(Vec3::ONE, 1.0, 10.0),
            dome_render::DirectionalLight::new(Vec3::ONE, 2.0, 10.0),
            "directional light",
        );
        changes(
            dome_render::SpotLight::new(Vec3::ONE, 1.0, 10.0, 0.2, 0.5),
            dome_render::SpotLight::new(Vec3::ONE, 1.0, 12.0, 0.2, 0.5),
            "spot light",
        );
        let filter =
            dome_audio::AudioFilter::new(true, dome_audio::FilterKind::LowPass, 1000.0, 0.7, 0.0);
        changes(
            filter,
            dome_audio::AudioFilter::new(true, dome_audio::FilterKind::HighPass, 1000.0, 0.7, 0.0),
            "audio filter",
        );
        let compressor = dome_audio::AudioCompressor::new(true, -12.0, 4.0, 10.0, 100.0, 0.0);
        changes(
            compressor,
            dome_audio::AudioCompressor::new(true, -18.0, 4.0, 10.0, 100.0, 0.0),
            "audio compressor",
        );
        let reverb = dome_audio::AudioReverb::new(true, 0.8, 0.3, 0.3);
        changes(
            reverb,
            dome_audio::AudioReverb::new(true, 0.5, 0.3, 0.3),
            "audio reverb",
        );
        let sound = std::sync::Arc::new(dome_audio::Sound::new(
            48_000,
            dome_audio::Channels::Mono,
            vec![0.0; 8],
        ));
        let source = dome_audio::AudioSource::new("beep", dome_audio::Source::decoded(sound));
        let mut louder = source.clone();
        louder.set_gain(0.5);
        changes(source, louder, "audio source");
        changes(
            dome_material::MaterialOverride::new().with_scalar(
                dome_material::MaterialProperty::Metallic,
                1.0,
                1.0,
            ),
            dome_material::MaterialOverride::new().with_scalar(
                dome_material::MaterialProperty::Metallic,
                0.0,
                1.0,
            ),
            "material override",
        );
    }

    #[test]
    fn audio_listener_presence_reaches_the_state_digest_and_resources_do_too() {
        let mut empty = World::new();
        let listener = dome_audio::AudioListener;
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(entity, listener);
        assert_ne!(state_digest(&empty), state_digest(&world));
        let mut coloured = World::new();
        coloured.insert_resource(crate::ClearColor([1.0, 0.0, 0.0, 1.0]));
        assert_ne!(state_digest(&empty), state_digest(&coloured));
        let mut time = World::new();
        time.insert_resource(crate::Time::new(
            dome_time::Step::from_hz(60.0),
            std::num::NonZeroU32::new(4).unwrap(),
        ));
        assert_ne!(state_digest(&empty), state_digest(&time));
        empty.insert_resource(dome_window::FrameEdges::default());
        assert_ne!(state_digest(&world), state_digest(&empty));
    }
}
