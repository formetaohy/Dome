use crate::command::{DEFAULT_HEIGHT, DEFAULT_WIDTH, PlayFlags};
use crate::failure::Failure;
use crate::project::Project;
use dome_app::{App, AppConfig};
use dome_window::WindowConfig;

pub(crate) fn run(flags: PlayFlags) -> Result<(), Failure> {
    let project = Project::open(&flags.root).map_err(Failure::Run)?;
    let app = App::with_config(AppConfig {
        window: WindowConfig::new(project.name(), DEFAULT_WIDTH, DEFAULT_HEIGHT),
        scene: Some(crate::scene::of(&project)),
        debug: flags.debug,
        stats: flags.stats,
        shadow_grace: flags.shadow_grace,
        cascade_grace: flags.cascade_grace,
        point_grace: flags.point_grace,
        views: flags.views,
        ..Default::default()
    })?;
    app.run()?;
    Ok(())
}
