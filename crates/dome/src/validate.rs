use dome_project::Project;
use dome_scene::{Folder, Scene, Schema};
use dome_schema::{CAMERA, Registry};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub fn validate(root: &Path) -> Result<String, String> {
    let root = std::path::absolute(root)
        .map_err(|error| format!("the folder {} resolves: {error}", root.display()))?;
    if !root.is_dir() {
        return Err(format!("the folder {} holds no folder", root.display()));
    }
    if Project::holds(&root) {
        Project::open(&root)?;
    }
    let mut documents = Vec::new();
    for folder in [Folder::Scene, Folder::Prefab] {
        let held = root.join(folder.name());
        if held.is_dir() {
            collect(&held, &mut documents)?;
        }
    }
    if documents.is_empty() {
        return Err(format!(
            "the folder {} holds no scene under {} or {}",
            root.display(),
            Folder::Scene.name(),
            Folder::Prefab.name(),
        ));
    }
    documents.sort();
    let schema: Arc<dyn Schema> = Arc::new(Registry::default());
    let mut failures = Vec::new();
    for document in &documents {
        let name = document.strip_prefix(&root).unwrap_or(document).display();
        match Scene::load(document, &root, Arc::clone(&schema)) {
            Ok(scene) => {
                if !scene.is_prefab()
                    && !scene.nodes().iter().any(|node| node.has_component(CAMERA))
                {
                    failures.push(format!(
                        "{}: the scene holds no {} node",
                        name.to_string().replace('\\', "/"),
                        CAMERA,
                    ));
                }
            }
            Err(error) => {
                failures.push(format!("{}: {error}", name.to_string().replace('\\', "/")))
            }
        }
    }
    if !failures.is_empty() {
        return Err(failures.join("\n"));
    }
    Ok(match documents.len() {
        1 => String::from("1 scene validates"),
        count => format!("{count} scenes validate"),
    })
}

fn collect(folder: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut entries = fs::read_dir(folder)
        .map_err(|error| format!("the folder {} reads: {error}", folder.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("the folder {} reads: {error}", folder.display()))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, out)?;
            continue;
        }
        if path.extension().is_some_and(|held| held == "toml") {
            out.push(path);
        }
    }
    Ok(())
}
