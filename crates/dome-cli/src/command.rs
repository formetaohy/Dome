use crate::failure::Failure;
use crate::validate::DetailSort;
use dome_app::ViewLayout;
use dome_scene::{
    EnumDomain, FieldMetadata, FieldRange, FieldType, LengthRange, ObjectSpec, described_spec,
    field_maps,
};
use dome_schema::SchemaFragment;
use dome_toml::Toml;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub(crate) const DEFAULT_WIDTH: u32 = 1280;
pub(crate) const DEFAULT_HEIGHT: u32 = 720;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ValueKind {
    Switch,
    Text,
    Folder,
    File,
    Number,
    U8,
    U32,
    U64,
}

impl ValueKind {
    const ALL: [Self; 8] = [
        Self::Switch,
        Self::Text,
        Self::Folder,
        Self::File,
        Self::Number,
        Self::U8,
        Self::U32,
        Self::U64,
    ];
    const NAMES: &'static [&'static str] = &Self::names();

    const fn names() -> [&'static str; 8] {
        let all = Self::ALL;
        let mut names = [""; 8];
        let mut index = 0;
        while index < 8 {
            names[index] = all[index].name();
            index += 1;
        }
        names
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Switch => "switch",
            Self::Text => "text",
            Self::Folder => "folder",
            Self::File => "file",
            Self::Number => "number",
            Self::U8 => "u8",
            Self::U32 => "u32",
            Self::U64 => "u64",
        }
    }

    const fn placeholder(self) -> Option<&'static str> {
        match self {
            Self::Switch => None,
            Self::Text => Some("<text>"),
            Self::Folder => Some("<folder>"),
            Self::File => Some("<file>"),
            Self::Number => Some("<number>"),
            Self::U8 | Self::U32 | Self::U64 => Some("<count>"),
        }
    }
}

pub(crate) struct PositionalSpec {
    pub(crate) name: &'static str,
    pub(crate) kind: ValueKind,
}

pub(crate) struct FlagSpec {
    pub(crate) name: &'static str,
    pub(crate) kind: ValueKind,
    pub(crate) default: Option<u64>,
}

impl FlagSpec {
    const fn new(name: &'static str, kind: ValueKind) -> Self {
        Self {
            name,
            kind,
            default: None,
        }
    }

    const fn with_default(name: &'static str, kind: ValueKind, default: u64) -> Self {
        Self {
            name,
            kind,
            default: Some(default),
        }
    }

    fn usage(&self) -> String {
        match self.kind.placeholder() {
            Some(placeholder) => format!("{} {placeholder}", self.name),
            None => String::from(self.name),
        }
    }
}

pub(crate) struct ChoiceSpec {
    pub(crate) name: &'static str,
    pub(crate) flags: &'static [&'static str],
    pub(crate) default: Option<&'static str>,
}

pub(crate) struct CommandSpec {
    pub(crate) name: &'static str,
    pub(crate) positionals: &'static [PositionalSpec],
    pub(crate) flags: &'static [FlagSpec],
    pub(crate) required_unless: &'static [(&'static str, &'static str)],
    pub(crate) conflicts: &'static [(&'static str, &'static str)],
    pub(crate) choices: &'static [ChoiceSpec],
}

const PLAY_FLAGS: &[FlagSpec] = &[
    FlagSpec::new("--debug", ValueKind::Switch),
    FlagSpec::new("--stats", ValueKind::Switch),
    FlagSpec::new("--shadow-grace", ValueKind::U8),
    FlagSpec::new("--cascade-grace", ValueKind::U8),
    FlagSpec::new("--point-grace", ValueKind::U8),
    FlagSpec::new("--split-columns", ValueKind::Switch),
    FlagSpec::new("--split-rows", ValueKind::Switch),
    FlagSpec::new("--stereo", ValueKind::Number),
];

const HEADLESS_FLAGS: &[FlagSpec] = &[
    FlagSpec::new("--frames", ValueKind::U64),
    FlagSpec::new("--debug", ValueKind::Switch),
    FlagSpec::new("--stats", ValueKind::Switch),
    FlagSpec::new("--shadow-grace", ValueKind::U8),
    FlagSpec::new("--cascade-grace", ValueKind::U8),
    FlagSpec::new("--point-grace", ValueKind::U8),
    FlagSpec::new("--record", ValueKind::File),
    FlagSpec::new("--replay", ValueKind::File),
    FlagSpec::new("--write", ValueKind::File),
    FlagSpec::new("--observe", ValueKind::File),
    FlagSpec::new("--screenshot", ValueKind::File),
    FlagSpec::with_default("--width", ValueKind::U32, DEFAULT_WIDTH as u64),
    FlagSpec::with_default("--height", ValueKind::U32, DEFAULT_HEIGHT as u64),
    FlagSpec::new("--realtime", ValueKind::Switch),
    FlagSpec::new("--split-columns", ValueKind::Switch),
    FlagSpec::new("--split-rows", ValueKind::Switch),
    FlagSpec::new("--stereo", ValueKind::Number),
];

const VALIDATE_CHOICES: &[ChoiceSpec] = &[ChoiceSpec {
    name: "sort",
    flags: &["--by-path", "--by-kind"],
    default: Some("size"),
}];

const VIEW_CHOICES: &[ChoiceSpec] = &[ChoiceSpec {
    name: "views",
    flags: &["--split-columns", "--split-rows", "--stereo"],
    default: None,
}];

pub(crate) const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "new",
        positionals: &[
            PositionalSpec {
                name: "folder",
                kind: ValueKind::Folder,
            },
            PositionalSpec {
                name: "name",
                kind: ValueKind::Text,
            },
        ],
        flags: &[],
        required_unless: &[],
        conflicts: &[],
        choices: &[],
    },
    CommandSpec {
        name: "schema",
        positionals: &[],
        flags: &[],
        required_unless: &[],
        conflicts: &[],
        choices: &[],
    },
    CommandSpec {
        name: "build",
        positionals: &[PositionalSpec {
            name: "folder",
            kind: ValueKind::Folder,
        }],
        flags: &[],
        required_unless: &[],
        conflicts: &[],
        choices: &[],
    },
    CommandSpec {
        name: "play",
        positionals: &[PositionalSpec {
            name: "folder",
            kind: ValueKind::Folder,
        }],
        flags: PLAY_FLAGS,
        required_unless: &[],
        conflicts: &[],
        choices: VIEW_CHOICES,
    },
    CommandSpec {
        name: "headless",
        positionals: &[PositionalSpec {
            name: "folder",
            kind: ValueKind::Folder,
        }],
        flags: HEADLESS_FLAGS,
        required_unless: &[("--frames", "--replay")],
        conflicts: &[("--record", "--replay"), ("--replay", "--frames")],
        choices: VIEW_CHOICES,
    },
    CommandSpec {
        name: "validate",
        positionals: &[PositionalSpec {
            name: "folder",
            kind: ValueKind::Folder,
        }],
        flags: &[
            FlagSpec::new("--by-path", ValueKind::Switch),
            FlagSpec::new("--by-kind", ValueKind::Switch),
        ],
        required_unless: &[],
        conflicts: &[],
        choices: VALIDATE_CHOICES,
    },
];

pub(crate) fn usage() -> String {
    let commands = COMMANDS
        .iter()
        .map(command_usage)
        .collect::<Vec<_>>()
        .join(", ");
    format!("the engine runs one command: {commands}")
}

fn command_usage(spec: &CommandSpec) -> String {
    let mut parts = vec![String::from(spec.name)];
    parts.extend(
        spec.positionals
            .iter()
            .map(|positional| format!("<{}>", positional.name)),
    );
    for flag in spec.flags {
        let required = spec
            .required_unless
            .iter()
            .any(|(held, _)| *held == flag.name);
        let usage = flag.usage();
        parts.push(if required {
            usage
        } else {
            format!("[{usage}]")
        });
    }
    parts.join(" ")
}

static COMMAND_ENUMS: &[EnumDomain] = &[EnumDomain {
    name: "command_value_kind",
    values: ValueKind::NAMES,
}];

fn empty_object() -> Toml {
    Toml::object(std::iter::empty::<(&str, Toml)>())
}

const fn text_field(name: &'static str) -> FieldMetadata<'static> {
    FieldMetadata {
        name,
        kind: FieldType::Text,
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    }
}

const fn objects_field(name: &'static str) -> FieldMetadata<'static> {
    FieldMetadata {
        name,
        kind: FieldType::Objects(LengthRange::any()),
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    }
}

const fn kind_field() -> FieldMetadata<'static> {
    FieldMetadata {
        name: "kind",
        kind: FieldType::Text,
        range: None,
        domain: Some("command_value_kind"),
        references: &[],
        allow_empty: false,
    }
}

static POSITIONAL_META: [FieldMetadata<'static>; 2] = [text_field("name"), kind_field()];
static POSITIONAL_REQUIRED: [&str; 2] = ["name", "kind"];
static FLAG_META: [FieldMetadata<'static>; 3] = [
    text_field("name"),
    kind_field(),
    FieldMetadata {
        name: "default",
        kind: FieldType::Whole,
        range: Some(FieldRange::non_negative()),
        domain: None,
        references: &[],
        allow_empty: false,
    },
];
static FLAG_REQUIRED: [&str; 2] = ["name", "kind"];
static REQUIREMENT_META: [FieldMetadata<'static>; 2] = [text_field("flag"), text_field("unless")];
static REQUIREMENT_REQUIRED: [&str; 2] = ["flag", "unless"];
static CONFLICT_META: [FieldMetadata<'static>; 2] = [text_field("first"), text_field("second")];
static CONFLICT_REQUIRED: [&str; 2] = ["first", "second"];
static CHOICE_META: [FieldMetadata<'static>; 3] = [
    text_field("name"),
    FieldMetadata {
        name: "flags",
        kind: FieldType::Texts(LengthRange::any()),
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    text_field("default"),
];
static CHOICE_REQUIRED: [&str; 2] = ["name", "flags"];
static COMMAND_META: [FieldMetadata<'static>; 7] = [
    text_field("name"),
    text_field("usage"),
    objects_field("positionals"),
    objects_field("flags"),
    objects_field("required_unless"),
    objects_field("conflicts"),
    objects_field("choices"),
];
static COMMAND_REQUIRED: [&str; 7] = [
    "name",
    "usage",
    "positionals",
    "flags",
    "required_unless",
    "conflicts",
    "choices",
];

static POSITIONAL_SPEC: ObjectSpec = ObjectSpec {
    fields: &POSITIONAL_META,
    required: &POSITIONAL_REQUIRED,
    defaults: empty_object,
    domains: COMMAND_ENUMS,
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static FLAG_SPEC: ObjectSpec = ObjectSpec {
    fields: &FLAG_META,
    required: &FLAG_REQUIRED,
    defaults: empty_object,
    domains: COMMAND_ENUMS,
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static REQUIREMENT_SPEC: ObjectSpec = ObjectSpec {
    fields: &REQUIREMENT_META,
    required: &REQUIREMENT_REQUIRED,
    defaults: empty_object,
    domains: &[],
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static CONFLICT_SPEC: ObjectSpec = ObjectSpec {
    fields: &CONFLICT_META,
    required: &CONFLICT_REQUIRED,
    defaults: empty_object,
    domains: &[],
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static CHOICE_SPEC: ObjectSpec = ObjectSpec {
    fields: &CHOICE_META,
    required: &CHOICE_REQUIRED,
    defaults: empty_object,
    domains: &[],
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static COMMAND_SPEC: ObjectSpec = ObjectSpec {
    fields: &COMMAND_META,
    required: &COMMAND_REQUIRED,
    defaults: empty_object,
    domains: &[],
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

pub(crate) fn schema() -> SchemaFragment {
    let commands = COMMANDS
        .iter()
        .map(|spec| {
            let positionals = spec
                .positionals
                .iter()
                .map(|positional| {
                    Toml::object([
                        ("name", Toml::string(positional.name)),
                        ("kind", Toml::string(positional.kind.name())),
                    ])
                })
                .collect::<Vec<_>>();
            let flags = spec
                .flags
                .iter()
                .map(|flag| {
                    let mut fields = vec![
                        ("name", Toml::string(flag.name)),
                        ("kind", Toml::string(flag.kind.name())),
                    ];
                    if let Some(default) = flag.default {
                        fields.push(("default", Toml::whole(default)));
                    }
                    Toml::object(fields)
                })
                .collect::<Vec<_>>();
            let required_unless = spec
                .required_unless
                .iter()
                .map(|(flag, unless)| {
                    Toml::object([
                        ("flag", Toml::string(*flag)),
                        ("unless", Toml::string(*unless)),
                    ])
                })
                .collect::<Vec<_>>();
            let conflicts = spec
                .conflicts
                .iter()
                .map(|(first, second)| {
                    Toml::object([
                        ("first", Toml::string(*first)),
                        ("second", Toml::string(*second)),
                    ])
                })
                .collect::<Vec<_>>();
            let choices = spec
                .choices
                .iter()
                .map(|choice| {
                    let mut fields = vec![
                        ("name", Toml::string(choice.name)),
                        (
                            "flags",
                            Toml::array(
                                choice
                                    .flags
                                    .iter()
                                    .map(|flag| Toml::string(*flag))
                                    .collect(),
                            ),
                        ),
                    ];
                    if let Some(default) = choice.default {
                        fields.push(("default", Toml::string(default)));
                    }
                    Toml::object(fields)
                })
                .collect::<Vec<_>>();
            let mut entries = vec![
                ("name", Toml::string(spec.name)),
                (
                    "usage",
                    Toml::string(format!("dome {}", command_usage(spec))),
                ),
                ("positionals", Toml::array(positionals)),
                ("flags", Toml::array(flags)),
                ("required_unless", Toml::array(required_unless)),
                ("conflicts", Toml::array(conflicts)),
                ("choices", Toml::array(choices)),
            ];
            entries.extend(field_maps(COMMAND_META));
            Toml::object(entries)
        })
        .collect::<Vec<_>>();
    let objects = vec![
        described_spec("command.positional", &POSITIONAL_SPEC),
        described_spec("command.flag", &FLAG_SPEC),
        described_spec("command.requirement", &REQUIREMENT_SPEC),
        described_spec("command.conflict", &CONFLICT_SPEC),
        described_spec("command.choice", &CHOICE_SPEC),
        described_spec("command", &COMMAND_SPEC),
    ];
    SchemaFragment::new("commands", Toml::array(commands), objects).with_enums(COMMAND_ENUMS)
}

pub(crate) enum Command {
    New { root: PathBuf, name: String },
    Schema,
    Build { root: PathBuf },
    Play(PlayFlags),
    Headless(HeadlessCommand),
    Validate { folder: PathBuf, sort: DetailSort },
}

pub(crate) struct PlayFlags {
    pub(crate) root: PathBuf,
    pub(crate) debug: bool,
    pub(crate) stats: bool,
    pub(crate) shadow_grace: Option<u8>,
    pub(crate) cascade_grace: Option<u8>,
    pub(crate) point_grace: Option<u8>,
    pub(crate) views: Option<ViewLayout>,
}

pub(crate) struct Capture {
    pub(crate) screenshot: Option<PathBuf>,
    pub(crate) frames: u64,
    pub(crate) realtime: bool,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) stats: bool,
    pub(crate) shadow_grace: Option<u8>,
    pub(crate) cascade_grace: Option<u8>,
    pub(crate) point_grace: Option<u8>,
}

pub(crate) struct HeadlessCommand {
    pub(crate) root: PathBuf,
    pub(crate) capture: Capture,
    pub(crate) debug: bool,
    pub(crate) record: Option<PathBuf>,
    pub(crate) replay: Option<PathBuf>,
    pub(crate) writes: Option<PathBuf>,
    pub(crate) observe: Option<PathBuf>,
    pub(crate) views: Option<ViewLayout>,
}

enum FlagValue {
    Switch,
    Text(String),
    Number(f32),
    U8(u8),
    U32(u32),
    U64(u64),
}

struct Parsed {
    positionals: Vec<String>,
    flags: BTreeMap<&'static str, FlagValue>,
}

impl Parsed {
    fn has(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }

    fn text(&self, name: &str) -> Option<&str> {
        match self.flags.get(name) {
            Some(FlagValue::Text(value)) => Some(value),
            Some(_) => panic!("the flag {name} holds no text"),
            None => None,
        }
    }

    fn number(&self, name: &str) -> Option<f32> {
        match self.flags.get(name) {
            Some(FlagValue::Number(value)) => Some(*value),
            Some(_) => panic!("the flag {name} holds no number"),
            None => None,
        }
    }

    fn u8(&self, name: &str) -> Option<u8> {
        match self.flags.get(name) {
            Some(FlagValue::U8(value)) => Some(*value),
            Some(_) => panic!("the flag {name} holds no whole number"),
            None => None,
        }
    }

    fn u32(&self, name: &str) -> Option<u32> {
        match self.flags.get(name) {
            Some(FlagValue::U32(value)) => Some(*value),
            Some(_) => panic!("the flag {name} holds no whole number"),
            None => None,
        }
    }

    fn u64(&self, name: &str) -> Option<u64> {
        match self.flags.get(name) {
            Some(FlagValue::U64(value)) => Some(*value),
            Some(_) => panic!("the flag {name} holds no whole number"),
            None => None,
        }
    }
}

pub(crate) fn parse(mut items: impl Iterator<Item = String>) -> Result<Command, Failure> {
    let command = items.next().ok_or_else(|| Failure::Usage(usage()))?;
    let spec = COMMANDS
        .iter()
        .find(|spec| spec.name == command)
        .ok_or_else(|| Failure::Usage(format!("the engine holds no command {command}")))?;
    let parsed = parse_spec(spec, items)?;
    match spec.name {
        "new" => Ok(Command::New {
            root: PathBuf::from(&parsed.positionals[0]),
            name: parsed.positionals[1].clone(),
        }),
        "schema" => Ok(Command::Schema),
        "build" => Ok(Command::Build {
            root: PathBuf::from(&parsed.positionals[0]),
        }),
        "play" => Ok(Command::Play(play_flags(&parsed)?)),
        "headless" => Ok(Command::Headless(headless_command(&parsed)?)),
        "validate" => {
            let choice = spec
                .choices
                .iter()
                .find(|choice| choice.name == "sort")
                .expect("the validate command names its sort choice");
            let name = if parsed.has("--by-path") {
                "path"
            } else if parsed.has("--by-kind") {
                "kind"
            } else {
                choice.default.expect("the sort choice names its default")
            };
            Ok(Command::Validate {
                folder: PathBuf::from(&parsed.positionals[0]),
                sort: DetailSort::of(name)
                    .unwrap_or_else(|| panic!("the sort choice names no sort {name}")),
            })
        }
        other => unreachable!("the command table holds the command {other}"),
    }
}

fn view_layout(parsed: &Parsed) -> Result<Option<ViewLayout>, Failure> {
    if parsed.has("--split-columns") {
        return Ok(Some(ViewLayout::Columns));
    }
    if parsed.has("--split-rows") {
        return Ok(Some(ViewLayout::Rows));
    }
    if let Some(separation) = parsed.number("--stereo") {
        if !separation.is_finite() || separation <= 0.0 {
            return Err(Failure::Usage(format!(
                "--stereo holds {separation}, which separates no eyes",
            )));
        }
        return Ok(Some(ViewLayout::Stereo { separation }));
    }
    Ok(None)
}

fn play_flags(parsed: &Parsed) -> Result<PlayFlags, Failure> {
    Ok(PlayFlags {
        root: PathBuf::from(&parsed.positionals[0]),
        debug: parsed.has("--debug"),
        stats: parsed.has("--stats"),
        shadow_grace: parsed.u8("--shadow-grace"),
        cascade_grace: parsed.u8("--cascade-grace"),
        point_grace: parsed.u8("--point-grace"),
        views: view_layout(parsed)?,
    })
}

fn headless_command(parsed: &Parsed) -> Result<HeadlessCommand, Failure> {
    let replay = parsed.text("--replay").map(PathBuf::from);
    let record = parsed.text("--record").map(PathBuf::from);
    let frames = parsed.u64("--frames").unwrap_or(0);
    if replay.is_none() && frames == 0 {
        return Err(Failure::Usage(String::from(
            "a headless run walks a fixed number of frames: pass --frames <count>",
        )));
    }
    Ok(HeadlessCommand {
        root: PathBuf::from(&parsed.positionals[0]),
        capture: Capture {
            screenshot: parsed.text("--screenshot").map(PathBuf::from),
            frames,
            realtime: parsed.has("--realtime"),
            width: parsed
                .u32("--width")
                .expect("the headless spec defaults the width"),
            height: parsed
                .u32("--height")
                .expect("the headless spec defaults the height"),
            stats: parsed.has("--stats"),
            shadow_grace: parsed.u8("--shadow-grace"),
            cascade_grace: parsed.u8("--cascade-grace"),
            point_grace: parsed.u8("--point-grace"),
        },
        debug: parsed.has("--debug"),
        record,
        replay,
        writes: parsed.text("--write").map(PathBuf::from),
        observe: parsed.text("--observe").map(PathBuf::from),
        views: view_layout(parsed)?,
    })
}

fn parse_spec(
    spec: &CommandSpec,
    mut items: impl Iterator<Item = String>,
) -> Result<Parsed, Failure> {
    let mut positionals = Vec::new();
    let mut flags = BTreeMap::new();
    while let Some(item) = items.next() {
        if item.starts_with("--") {
            let flag = spec
                .flags
                .iter()
                .find(|flag| flag.name == item)
                .ok_or_else(|| Failure::Usage(format!("{} holds no flag {item}", spec.name)))?;
            if flag.kind == ValueKind::Switch {
                flags.insert(flag.name, FlagValue::Switch);
                continue;
            }
            let value = items
                .next()
                .ok_or_else(|| Failure::Usage(format!("{} names a value", flag.name)))?;
            let held = match flag.kind {
                ValueKind::Switch => unreachable!("a switch flag consumes no value"),
                ValueKind::Text | ValueKind::Folder | ValueKind::File => FlagValue::Text(value),
                ValueKind::Number => {
                    let number = value.parse::<f32>().ok().filter(|held| held.is_finite());
                    let number = number.ok_or_else(|| {
                        Failure::Usage(format!(
                            "{} holds {value}, which is no finite number",
                            flag.name,
                        ))
                    })?;
                    FlagValue::Number(number)
                }
                ValueKind::U8 => FlagValue::U8(value.parse::<u8>().map_err(|_| {
                    Failure::Usage(format!(
                        "{} holds {value}, which is no whole number",
                        flag.name,
                    ))
                })?),
                ValueKind::U32 => {
                    let count = value.parse::<u32>().map_err(|_| {
                        Failure::Usage(format!(
                            "{} holds {value}, which is no whole number",
                            flag.name,
                        ))
                    })?;
                    if count == 0 {
                        return Err(Failure::Usage(format!(
                            "{} holds a count of no pixel",
                            flag.name,
                        )));
                    }
                    FlagValue::U32(count)
                }
                ValueKind::U64 => FlagValue::U64(value.parse::<u64>().map_err(|_| {
                    Failure::Usage(format!(
                        "{} holds {value}, which is no whole number",
                        flag.name,
                    ))
                })?),
            };
            flags.insert(flag.name, held);
        } else {
            positionals.push(item);
        }
    }
    if positionals.len() < spec.positionals.len() {
        let positional = &spec.positionals[positionals.len()];
        return Err(Failure::Usage(format!(
            "{} names no {}",
            spec.name, positional.name,
        )));
    }
    if positionals.len() > spec.positionals.len() {
        let extra = &positionals[spec.positionals.len()];
        return Err(Failure::Usage(format!(
            "{} holds no argument {extra}",
            spec.name,
        )));
    }
    for flag in spec.flags {
        if !flags.contains_key(flag.name)
            && let Some(default) = flag.default
        {
            let value = match flag.kind {
                ValueKind::Switch => {
                    panic!("the switch flag {} holds no default", flag.name)
                }
                ValueKind::Text | ValueKind::Folder | ValueKind::File | ValueKind::Number => {
                    panic!(
                        "the flag {} of a text kind holds no numeric default",
                        flag.name
                    )
                }
                ValueKind::U8 => FlagValue::U8(u8::try_from(default).unwrap_or_else(|_| {
                    panic!("the flag {} defaults {default} past a u8", flag.name)
                })),
                ValueKind::U32 => FlagValue::U32(u32::try_from(default).unwrap_or_else(|_| {
                    panic!("the flag {} defaults {default} past a u32", flag.name)
                })),
                ValueKind::U64 => FlagValue::U64(default),
            };
            flags.insert(flag.name, value);
        }
    }
    let parsed = Parsed { positionals, flags };
    for (flag, unless) in spec.required_unless {
        if !parsed.has(flag) && !parsed.has(unless) {
            return Err(Failure::Usage(format!(
                "{} needs {flag} unless {unless}",
                spec.name,
            )));
        }
    }
    for (first, second) in spec.conflicts {
        if parsed.has(first) && parsed.has(second) {
            return Err(Failure::Usage(format!(
                "{} takes {first} or {second}, not both",
                spec.name,
            )));
        }
    }
    for choice in spec.choices {
        let held = choice
            .flags
            .iter()
            .filter(|flag| parsed.has(flag))
            .collect::<Vec<_>>();
        if held.len() > 1 {
            return Err(Failure::Usage(format!(
                "{} takes one {} flag",
                spec.name, choice.name,
            )));
        }
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> impl Iterator<Item = String> {
        values.iter().map(|value| String::from(*value))
    }

    fn field(fields: &[(String, Toml)], name: &str) -> Toml {
        fields
            .iter()
            .find(|(key, _)| key == name)
            .unwrap_or_else(|| panic!("the entry holds {name}"))
            .1
            .clone()
    }

    fn flags(items: impl Iterator<Item = String>) -> Result<PlayFlags, Failure> {
        let command = parse(args(&["play"]).chain(items))?;
        let Command::Play(held) = command else {
            panic!("play parses to a play command");
        };
        Ok(held)
    }

    fn headless_flags(items: impl Iterator<Item = String>) -> Result<HeadlessCommand, Failure> {
        let command = parse(args(&["headless"]).chain(items))?;
        let Command::Headless(held) = command else {
            panic!("headless parses to a headless command");
        };
        Ok(held)
    }

    #[test]
    fn play_flags_read_shadow_grace() {
        let held = flags(args(&["proj", "--shadow-grace", "0"])).unwrap();
        assert_eq!(held.shadow_grace, Some(0));
        let held = flags(args(&["proj", "--shadow-grace", "7"])).unwrap();
        assert_eq!(held.shadow_grace, Some(7));
        let held = flags(args(&["proj"])).unwrap();
        assert_eq!(held.shadow_grace, None);
        assert!(flags(args(&["proj", "--shadow-grace", "x"])).is_err());
        assert!(flags(args(&["proj", "--shadow-grace", "256"])).is_err());
        assert!(flags(args(&["proj", "--shadow-grace"])).is_err());
        let held = flags(args(&[
            "proj",
            "--shadow-grace",
            "2",
            "--cascade-grace",
            "5",
            "--point-grace",
            "9",
        ]))
        .unwrap();
        assert_eq!(
            (held.shadow_grace, held.cascade_grace, held.point_grace),
            (Some(2), Some(5), Some(9))
        );
        assert!(flags(args(&["proj", "--cascade-grace", "x"])).is_err());
        assert!(flags(args(&["proj", "--point-grace", "300"])).is_err());
    }

    #[test]
    fn validate_reads_by_path() {
        let Command::Validate { sort, .. } =
            parse(args(&["validate", "proj"])).expect("a plain validate parses")
        else {
            panic!("validate parses to a validate command");
        };
        assert_eq!(sort, DetailSort::Size);
        let Command::Validate { sort, .. } =
            parse(args(&["validate", "proj", "--by-path"])).expect("a by-path validate parses")
        else {
            panic!("validate parses to a validate command");
        };
        assert_eq!(sort, DetailSort::Path);
        let Command::Validate { sort, .. } =
            parse(args(&["validate", "proj", "--by-kind"])).expect("a by-kind validate parses")
        else {
            panic!("validate parses to a validate command");
        };
        assert_eq!(sort, DetailSort::Kind);
        assert!(parse(args(&["validate", "proj", "--by-path", "--by-kind"])).is_err());
        assert!(parse(args(&["validate", "proj", "--by-size"])).is_err());
        assert!(parse(args(&["validate"])).is_err());
    }

    #[test]
    fn play_and_headless_flags_read_view_layouts() {
        let held = flags(args(&["proj", "--split-columns"])).unwrap();
        assert_eq!(held.views, Some(ViewLayout::Columns));
        let held = flags(args(&["proj", "--split-rows"])).unwrap();
        assert_eq!(held.views, Some(ViewLayout::Rows));
        let held = flags(args(&["proj", "--stereo", "0.064"])).unwrap();
        assert!(matches!(
            held.views,
            Some(ViewLayout::Stereo { separation }) if (separation - 0.064).abs() < 1e-6,
        ));
        let held = flags(args(&["proj"])).unwrap();
        assert_eq!(held.views, None);
        assert!(flags(args(&["proj", "--stereo", "0"])).is_err());
        assert!(flags(args(&["proj", "--stereo", "-0.1"])).is_err());
        assert!(flags(args(&["proj", "--stereo", "nan"])).is_err());
        assert!(flags(args(&["proj", "--stereo"])).is_err());
        assert!(flags(args(&["proj", "--split-columns", "--split-rows"])).is_err());
        assert!(flags(args(&["proj", "--split-columns", "--stereo", "0.064"])).is_err());
        let held = headless_flags(args(&["proj", "--frames", "1", "--stereo", "0.1"])).unwrap();
        assert!(matches!(
            held.views,
            Some(ViewLayout::Stereo { separation }) if (separation - 0.1).abs() < 1e-6,
        ));
    }

    #[test]
    fn headless_flags_read_shadow_grace() {
        let capture =
            headless_flags(args(&["proj", "--frames", "3", "--shadow-grace", "5"])).unwrap();
        assert_eq!(capture.capture.shadow_grace, Some(5));
        let capture = headless_flags(args(&[
            "proj",
            "--cascade-grace",
            "3",
            "--point-grace",
            "4",
            "--frames",
            "3",
        ]))
        .unwrap();
        assert_eq!(capture.capture.cascade_grace, Some(3));
        assert_eq!(capture.capture.point_grace, Some(4));
        let capture = headless_flags(args(&["proj", "--frames", "3"])).unwrap();
        assert_eq!(capture.capture.shadow_grace, None);
        assert!(headless_flags(args(&["proj", "--frames", "3", "--shadow-grace", "-1"])).is_err());
    }

    #[test]
    fn headless_flags_read_observe() {
        let headless =
            headless_flags(args(&["proj", "--frames", "3", "--observe", "out.toml"])).unwrap();
        assert_eq!(headless.observe, Some(PathBuf::from("out.toml")));
        let headless = headless_flags(args(&["proj", "--frames", "3"])).unwrap();
        assert_eq!(headless.observe, None);
        assert!(headless_flags(args(&["proj", "--frames", "3", "--observe"])).is_err());
    }

    #[test]
    fn headless_flags_read_writes() {
        let headless =
            headless_flags(args(&["proj", "--frames", "3", "--write", "writes.toml"])).unwrap();
        assert_eq!(headless.writes, Some(PathBuf::from("writes.toml")));
        let headless = headless_flags(args(&["proj", "--frames", "3"])).unwrap();
        assert_eq!(headless.writes, None);
        assert!(headless_flags(args(&["proj", "--frames", "3", "--write"])).is_err());
    }

    #[test]
    fn schema_takes_no_argument() {
        assert!(matches!(parse(args(&["schema"])).unwrap(), Command::Schema));
        assert!(parse(args(&["schema", "extra"])).is_err());
    }

    #[test]
    fn headless_rejects_conflicting_flags_and_requires_frames() {
        assert!(
            headless_flags(args(&[
                "proj",
                "--frames",
                "3",
                "--record",
                "a.journal",
                "--replay",
                "b.journal",
            ]))
            .is_err()
        );
        assert!(headless_flags(args(&["proj", "--replay", "j", "--frames", "3"])).is_err());
        assert!(headless_flags(args(&["proj"])).is_err());
        assert!(headless_flags(args(&["proj", "--replay", "j"])).is_ok());
        assert!(headless_flags(args(&["proj", "--frames", "0"])).is_err());
        assert!(headless_flags(args(&["proj", "--frames", "3", "--width", "0"])).is_err());
        let held = headless_flags(args(&["proj", "--frames", "1"])).unwrap();
        assert_eq!(
            (held.capture.width, held.capture.height),
            (DEFAULT_WIDTH, DEFAULT_HEIGHT)
        );
    }

    #[test]
    fn schema_describes_every_command_and_flag() {
        let fragment = schema();
        assert_eq!(fragment.name, "commands");
        let commands = fragment.value.array_items("commands").unwrap();
        assert_eq!(commands.len(), COMMANDS.len());
        let usage = usage();
        assert!(usage.contains("the engine runs one command"));
        for (entry, spec) in commands.into_iter().zip(COMMANDS) {
            let fields = entry.object_fields("a command").unwrap();
            assert_eq!(
                field(&fields, "name").string_value("name").unwrap(),
                spec.name
            );
            let usage_line = field(&fields, "usage").string_value("usage").unwrap();
            assert!(usage_line.contains(spec.name));
            assert!(usage.contains(spec.name));
            let positionals = field(&fields, "positionals")
                .array_items("positionals")
                .unwrap()
                .into_iter()
                .map(|entry| entry.object_fields("a positional").unwrap())
                .collect::<Vec<_>>();
            assert_eq!(positionals.len(), spec.positionals.len());
            for (entry, expected) in positionals.iter().zip(spec.positionals) {
                assert_eq!(
                    field(entry, "name").string_value("name").unwrap(),
                    expected.name
                );
                assert_eq!(
                    field(entry, "kind").string_value("kind").unwrap(),
                    expected.kind.name()
                );
            }
            let flags = field(&fields, "flags")
                .array_items("flags")
                .unwrap()
                .into_iter()
                .map(|entry| entry.object_fields("a flag").unwrap())
                .collect::<Vec<_>>();
            assert_eq!(flags.len(), spec.flags.len());
            for (entry, expected) in flags.iter().zip(spec.flags) {
                assert_eq!(
                    field(entry, "name").string_value("name").unwrap(),
                    expected.name
                );
                assert_eq!(
                    field(entry, "kind").string_value("kind").unwrap(),
                    expected.kind.name()
                );
                assert!(usage_line.contains(expected.name));
                assert!(usage.contains(expected.name));
                match expected.default {
                    Some(default) => assert_eq!(
                        field(entry, "default").u64_value("default").unwrap(),
                        default
                    ),
                    None => assert!(
                        entry.iter().all(|(name, _)| name != "default"),
                        "{} holds no default",
                        expected.name,
                    ),
                }
            }
            let conflicts = field(&fields, "conflicts")
                .array_items("conflicts")
                .unwrap()
                .into_iter()
                .map(|entry| entry.object_fields("a conflict").unwrap())
                .collect::<Vec<_>>();
            assert_eq!(conflicts.len(), spec.conflicts.len());
            for (entry, (first, second)) in conflicts.iter().zip(spec.conflicts) {
                assert_eq!(field(entry, "first").string_value("first").unwrap(), *first);
                assert_eq!(
                    field(entry, "second").string_value("second").unwrap(),
                    *second
                );
            }
            let required_unless = field(&fields, "required_unless")
                .array_items("required_unless")
                .unwrap()
                .into_iter()
                .map(|entry| entry.object_fields("a requirement").unwrap())
                .collect::<Vec<_>>();
            assert_eq!(required_unless.len(), spec.required_unless.len());
            for (entry, (flag, unless)) in required_unless.iter().zip(spec.required_unless) {
                assert_eq!(field(entry, "flag").string_value("flag").unwrap(), *flag);
                assert_eq!(
                    field(entry, "unless").string_value("unless").unwrap(),
                    *unless
                );
            }
            let choices = field(&fields, "choices")
                .array_items("choices")
                .unwrap()
                .into_iter()
                .map(|entry| entry.object_fields("a choice").unwrap())
                .collect::<Vec<_>>();
            assert_eq!(choices.len(), spec.choices.len());
        }
        assert!(usage.contains("--record"));
        assert!(usage.contains("--observe"));
        assert!(usage.contains("--by-path"));
    }

    #[test]
    fn schema_describes_command_objects_with_metadata() {
        let fragment = schema();
        assert_eq!(fragment.enums.len(), 1);
        assert_eq!(fragment.enums[0].name, "command_value_kind");
        assert_eq!(fragment.enums[0].values, ValueKind::NAMES);
        for spec in COMMANDS {
            for positional in spec.positionals {
                assert!(ValueKind::NAMES.contains(&positional.kind.name()));
            }
            for flag in spec.flags {
                assert!(ValueKind::NAMES.contains(&flag.kind.name()));
            }
        }
        let objects = fragment
            .objects
            .into_iter()
            .map(|object| {
                let fields = object.object_fields("an object").unwrap();
                (field(&fields, "name").string_value("name").unwrap(), fields)
            })
            .collect::<Vec<_>>();
        let names = objects
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>();
        for expected in [
            "command.positional",
            "command.flag",
            "command.requirement",
            "command.conflict",
            "command.choice",
            "command",
        ] {
            assert!(names.contains(&expected), "{expected}");
        }
        let object = |name: &str| {
            objects
                .iter()
                .find(|(held, _)| held == name)
                .unwrap()
                .1
                .clone()
        };
        let map =
            |fields: &[(String, Toml)], key: &str| field(fields, key).object_fields(key).unwrap();
        let flag = object("command.flag");
        let types = map(&flag, "types");
        assert_eq!(field(&types, "kind").string_value("type").unwrap(), "text");
        assert_eq!(
            field(&types, "default").string_value("type").unwrap(),
            "whole"
        );
        let enums = map(&flag, "enums");
        assert_eq!(
            field(&enums, "kind").string_value("kind").unwrap(),
            "command_value_kind"
        );
        let ranges = map(&flag, "ranges");
        assert!(ranges.iter().any(|(key, _)| key == "default"));
        let choice = object("command.choice");
        let types = map(&choice, "types");
        assert_eq!(
            field(&types, "flags").string_value("type").unwrap(),
            "texts"
        );
        let conflict = object("command.conflict");
        assert_eq!(list_fields(&conflict), ["first", "second"]);
        let command = object("command");
        assert_eq!(
            map(&command, "types")
                .iter()
                .map(|(key, _)| key.as_str())
                .collect::<Vec<_>>(),
            [
                "name",
                "usage",
                "positionals",
                "flags",
                "required_unless",
                "conflicts",
                "choices"
            ]
        );
    }

    fn list_fields(object: &[(String, Toml)]) -> Vec<String> {
        field(object, "fields")
            .array_items("fields")
            .unwrap()
            .into_iter()
            .map(|item| item.string_value("field").unwrap())
            .collect()
    }

    #[test]
    fn parsing_names_project_folders_without_opening_them() {
        let Command::Play(held) =
            parse(args(&["play", "missing"])).expect("play parses without opening its project")
        else {
            panic!("play parses to a play command");
        };
        assert_eq!(held.root, PathBuf::from("missing"));
        let Command::Headless(held) = parse(args(&["headless", "missing", "--frames", "1"]))
            .expect("headless parses without opening its project")
        else {
            panic!("headless parses to a headless command");
        };
        assert_eq!(held.root, PathBuf::from("missing"));
    }
}
