use crate::failure::Failure;
use dome_asset::{CookReport, CookStore, cook_scene};
use dome_project::Project;
use dome_scene::Scene;
use dome_schema::Registry;
use std::path::Path;
use std::sync::Arc;

pub(crate) fn run(root: &Path) -> Result<CookReport, Failure> {
    let project = Project::open(root).map_err(Failure::Run)?;
    ambra_engine::validate(&project.scripts()).map_err(Failure::Run)?;
    let scene = Scene::load(
        project.entry(),
        project.root(),
        Arc::new(Registry::default()),
    )
    .map_err(Failure::Run)?;
    let store = Arc::new(CookStore::project(project.root()));
    cook_scene(Arc::new(scene), store).map_err(Failure::Run)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn build_cooks_assets_and_reuses_the_content_cache() {
        let root = std::env::temp_dir().join(format!("dome-build-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let project = Project::create(&root, "probe").expect("the project creates");
        let first = run(project.root()).expect("the starter project cooks");
        assert_eq!(first.assets, 1);
        assert_eq!(first.cached, 0);
        assert_eq!(first.built, 1);
        let second = run(project.root()).expect("the cooked project refreshes");
        assert_eq!(second.assets, 1);
        assert_eq!(second.cached, 1);
        assert_eq!(second.built, 0);
        assert!(CookStore::project(project.root()).root().is_dir());
        fs::write(
            project.scripts().join("main.ama"),
            "component Broken {\n    speed: int,\n}\n\nboot {\n    let cube = find(\"cube\");\n    add(cube, Broken { speed = 1 });\n}\n",
        )
        .unwrap();
        let error = run(project.root()).expect_err("a broken script fails the build");
        let Failure::Run(message) = error else {
            panic!("the broken script fails the build");
        };
        assert!(message.contains("ambra"), "{message}");
        let _ = fs::remove_dir_all(&root);
    }
}
