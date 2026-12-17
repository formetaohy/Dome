use crate::command::HeadlessCommand;
use crate::failure::Failure;
use crate::project::Project;
use dome_app::{App, AppConfig, HeadlessConfig};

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
    if let Some(path) = observe {
        std::fs::write(&path, app.observe().write()).map_err(|error| {
            Failure::Run(format!("the run observes into {}: {error}", path.display()))
        })?;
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
