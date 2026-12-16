use crate::project::Project;
use dome_app::SceneConfig;

pub(crate) fn of(project: &Project) -> SceneConfig {
    SceneConfig {
        path: project.entry(),
        root: project.root().to_path_buf(),
    }
}
