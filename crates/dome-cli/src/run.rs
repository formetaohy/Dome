use crate::build;
use crate::command::{Command, parse, schema as command_schema};
use crate::failure::Failure;
use crate::headless;

use crate::play;
use crate::validate;
use dome_project::Project;
use dome_schema::Registry;
use dome_toml::Toml;
use std::process::ExitCode;
use std::time::Duration;

pub fn run(items: impl IntoIterator<Item = String>) -> ExitCode {
    match execute(parse(items.into_iter())) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Usage(message)) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
        Err(Failure::Run(message)) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn script_limits(project: &Project) -> ambra_engine::Limits {
    let defaults = ambra_engine::Limits::default();
    let instructions = project
        .script_instructions()
        .unwrap_or(defaults.instructions);
    let timeout = project.script_timeout_ms().map(Duration::from_millis);
    ambra_engine::Limits {
        instructions,
        timeout,
    }
}

pub(crate) fn schema_document() -> Toml {
    let registry = std::sync::Arc::new(Registry::default());
    let ambra = ambra_engine::schema(&registry);
    registry.schema_with([
        dome_app::journal_schema(),
        dome_project::schema(),
        command_schema(),
        ambra,
    ])
}

fn execute(parsed: Result<Command, Failure>) -> Result<(), Failure> {
    match parsed? {
        Command::New { root, name } => {
            let project = Project::create(&root, &name).map_err(Failure::Run)?;
            println!("{}", project.root().display());
        }
        Command::Schema => print!("{}", schema_document().write()),
        Command::Build { root } => {
            let report = build::run(&root)?;
            println!(
                "cooked {} assets: {} cached, {} built",
                report.assets, report.cached, report.built
            );
        }
        Command::Play(flags) => play::run(flags)?,
        Command::Headless(command) => headless::run(command)?,
        Command::Validate { folder, sort } => {
            let summary = validate::validate(&folder, sort).map_err(Failure::Run)?;
            println!("{summary}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object_fields(value: Toml) -> Vec<(String, Toml)> {
        value.object_fields("the schema").unwrap()
    }

    fn field(fields: &[(String, Toml)], name: &str) -> Toml {
        fields
            .iter()
            .find(|(key, _)| key == name)
            .unwrap_or_else(|| panic!("the schema holds {name}"))
            .1
            .clone()
    }

    fn list(value: Toml) -> Vec<String> {
        value
            .array_items("a list")
            .unwrap()
            .into_iter()
            .map(|item| item.string_value("a list item").unwrap())
            .collect()
    }

    #[test]
    fn schema_document_describes_journal_and_project_formats() {
        let document = schema_document();
        let text = document.clone().write();
        let reparsed = Toml::parse(&text, "the schema").expect("the schema writes valid TOML");
        let fields = object_fields(reparsed);
        let journal = field(&fields, "journal")
            .object_fields("the journal section")
            .unwrap();
        assert_eq!(
            field(&journal, "format").string_value("format").unwrap(),
            "dome_journal"
        );
        assert_eq!(
            list(field(&journal, "fields")),
            ["format", "fixed_nanos", "steps"]
        );
        assert_eq!(
            list(field(&journal, "required_fields")),
            ["format", "fixed_nanos", "steps"]
        );
        assert!(
            field(&journal, "defaults")
                .object_fields("journal defaults")
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            list(field(&journal, "objects")),
            ["journal.step", "journal.touch", "journal.gesture"]
        );
        let project = field(&fields, "project")
            .object_fields("the project section")
            .unwrap();
        assert_eq!(
            field(&project, "format").string_value("format").unwrap(),
            "dome_project"
        );
        assert_eq!(
            list(field(&project, "fields")),
            ["format", "name", "script_instructions", "script_timeout_ms"]
        );
        assert_eq!(list(field(&project, "required_fields")), ["format", "name"]);
        assert!(
            field(&project, "defaults")
                .object_fields("project defaults")
                .unwrap()
                .is_empty()
        );
        assert!(
            field(&project, "objects")
                .array_items("project objects")
                .unwrap()
                .is_empty()
        );
        let project_types = field(&project, "types")
            .object_fields("project types")
            .unwrap();
        assert_eq!(
            field(&project_types, "format")
                .string_value("type")
                .unwrap(),
            "text"
        );
        assert_eq!(
            field(&project_types, "name").string_value("type").unwrap(),
            "text"
        );
        let prefab = field(&fields, "prefab")
            .object_fields("the prefab section")
            .unwrap();
        assert_eq!(
            field(&prefab, "format").string_value("format").unwrap(),
            "dome_prefab"
        );
        let objects = field(&fields, "objects")
            .array_items("the objects")
            .unwrap()
            .into_iter()
            .map(|object| {
                let held = object.object_fields("an object").unwrap();
                field(&held, "name").string_value("name").unwrap()
            })
            .collect::<Vec<_>>();
        for name in [
            "scene.node",
            "scene.transform",
            "scene.override",
            "journal.step",
            "journal.touch",
            "journal.gesture",
            "command",
            "command.positional",
            "command.flag",
            "command.requirement",
            "command.conflict",
            "command.choice",
        ] {
            assert!(objects.iter().any(|held| held == name), "{name}");
        }
        let commands = field(&fields, "commands")
            .array_items("the commands")
            .unwrap()
            .into_iter()
            .map(|command| {
                let held = command.object_fields("a command").unwrap();
                field(&held, "name").string_value("name").unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            commands,
            ["new", "schema", "build", "play", "headless", "validate"]
        );
        let enums = field(&fields, "enums").object_fields("the enums").unwrap();
        let ambra = field(&fields, "ambra")
            .object_fields("the ambra section")
            .unwrap();
        let hosts = field(&ambra, "hosts")
            .array_items("the hosts")
            .unwrap()
            .into_iter()
            .map(|host| {
                let held = host.object_fields("a host").unwrap();
                field(&held, "name").string_value("name").unwrap()
            })
            .collect::<Vec<_>>();
        for name in ["get_number", "set_number", "key_down", "text_input"] {
            assert!(hosts.iter().any(|held| held == name), "{name}");
        }
        assert!(
            !ambra.iter().any(|(name, _)| name == "observe_fields"),
            "the ambra section declares its observation through the schema fragment"
        );
        let observe = field(&fields, "observe")
            .object_fields("the observe section")
            .unwrap();
        assert!(list(field(&observe, "fields")).contains(&String::from("scripts")));
        assert!(list(field(&observe, "objects")).contains(&String::from("observe.script")));
        let objects = field(&fields, "objects")
            .array_items("the objects")
            .unwrap();
        assert!(objects.iter().any(|object| {
            object.clone().object_fields("an object").is_ok_and(|held| {
                field(&held, "name").string_value("name").unwrap() == "observe.script"
            })
        }));
        assert!(
            list(field(&ambra, "runtime_writable"))
                .iter()
                .any(|path| path == "transform.translation")
        );
        assert!(
            list(field(&ambra, "runtime_writable"))
                .iter()
                .any(|path| path == "point_light.intensity")
        );
        let keywords = list(field(&ambra, "keywords"));
        assert!(keywords.iter().any(|keyword| keyword == "component"));
        assert!(keywords.iter().any(|keyword| keyword == "event"));
        let intrinsics = list(field(&ambra, "intrinsics"));
        assert!(intrinsics.iter().any(|intrinsic| intrinsic == "spawn"));
        let events = field(&ambra, "events")
            .array_items("the events")
            .unwrap()
            .into_iter()
            .map(|event| {
                field(&event.object_fields("an event").unwrap(), "name")
                    .string_value("name")
                    .unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(events, ["collision", "pick", "pick_miss", "audio_ended"]);
        for name in [
            "key",
            "mouse_button",
            "gesture_kind",
            "touch_phase",
            "filter_mode",
            "alpha_mode",
            "mesh_shape",
            "collider_shape",
            "body_kind",
            "joint_kind",
            "audio_filter_kind",
            "command_value_kind",
        ] {
            assert!(
                enums.iter().any(|(held, _)| held == name),
                "the schema declares the enum domain {name}"
            );
        }
    }
}
