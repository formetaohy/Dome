use dome_app::SceneConfig;
use dome_project::Project;

pub(crate) fn of(project: &Project) -> SceneConfig {
    SceneConfig {
        path: project.entry(),
        root: project.root().to_path_buf(),
    }
}
