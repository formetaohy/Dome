use crate::command::HeadlessCommand;
use crate::failure::Failure;
use crate::run::{schema_document, script_limits};
use dome_app::{App, AppConfig, HeadlessConfig};
use dome_project::Project;
use dome_toml::Toml;
use std::path::Path;

pub(crate) fn run(command: HeadlessCommand) -> Result<(), Failure> {
    let project = Project::open(&command.root).map_err(Failure::Run)?;
    let HeadlessCommand {
        capture,
        debug,
        record,
        replay,
        writes,
        observe,
        views,
        ..
    } = command;
    let mut app = App::with_config(AppConfig {
        scene: Some(crate::scene::of(&project)),
        debug,
        stats: capture.stats,
        shadow_grace: capture.shadow_grace,
        cascade_grace: capture.cascade_grace,
        point_grace: capture.point_grace,
        record,
        replay: replay.clone(),
        writes,
        views,
        ..Default::default()
    })?;
    let faults =
        ambra_engine::install_with_limits(&mut app, &project.scripts(), script_limits(&project))
            .map_err(Failure::Run)?;
    let shot = app.run_headless(HeadlessConfig {
        width: capture.width,
        height: capture.height,
        frames: match replay {
            Some(_) => None,
            None => Some(capture.frames),
        },
        realtime: capture.realtime,
        screenshot: capture.screenshot.is_some(),
        ..Default::default()
    })?;
    if let Some(fault) = faults.take() {
        return Err(Failure::Run(fault));
    }
    if let Some(path) = observe {
        write_observation(&path, &app.observe(), &schema_document())?;
    }
    if let Some(path) = capture.screenshot {
        let png = shot.ok_or_else(|| {
            Failure::Run(format!(
                "a headless run of {} frames captures no frame",
                capture.frames,
            ))
        })?;
        std::fs::write(&path, png)
            .map_err(|error| Failure::Run(format!("the run writes {}: {error}", path.display())))?;
    }
    Ok(())
}

pub(crate) fn write_observation(
    path: &Path,
    document: &Toml,
    schema: &Toml,
) -> Result<(), Failure> {
    dome_schema::validate_observation(schema, document).map_err(|error| {
        Failure::Run(format!(
            "the observation {} violates the schema: {error}",
            path.display(),
        ))
    })?;
    std::fs::write(path, document.write())
        .map_err(|error| Failure::Run(format!("the run observes into {}: {error}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observation(fields: Vec<(String, Toml)>) -> Toml {
        Toml::object(fields)
    }

    fn field(name: &str, value: Toml) -> (String, Toml) {
        (String::from(name), value)
    }

    fn valid() -> Toml {
        observation(vec![
            field("format", Toml::string("dome_observe")),
            field("frames", Toml::whole(2)),
            field("digest", Toml::string("0000000000000000")),
            field("nodes", Toml::array(Vec::new())),
            field("materials", Toml::array(Vec::new())),
            field(
                "scripts",
                Toml::array(vec![Toml::object([(
                    "globals",
                    Toml::object(std::iter::empty::<(&str, Toml)>()),
                )])]),
            ),
        ])
    }

    fn message(error: Failure) -> String {
        match error {
            Failure::Run(message) | Failure::Usage(message) => message,
        }
    }

    #[test]
    fn observation_validation_reports_schema_violations_before_writing() {
        let root = std::env::temp_dir().join(format!("dome-observe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("the observation folder opens");
        let path = root.join("observe.toml");
        let schema = schema_document();
        write_observation(&path, &valid(), &schema).expect("the observation validates and writes");
        assert!(path.exists());
        let mut broken = valid().object_fields("the observation").unwrap();
        broken.push(field("unknown", Toml::whole(1)));
        let error = write_observation(&path, &observation(broken), &schema)
            .expect_err("an unknown field violates the schema");
        assert!(
            message(error).contains("unknown field unknown"),
            "the violation names the field",
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("the written observation stays"),
            valid().write(),
            "a rejected observation overwrites no file",
        );
        let mut missing = valid().object_fields("the observation").unwrap();
        missing.retain(|(name, _)| name != "nodes");
        let error = write_observation(&path, &observation(missing), &schema)
            .expect_err("a missing required field violates the schema");
        assert!(message(error).contains("no required field nodes"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
