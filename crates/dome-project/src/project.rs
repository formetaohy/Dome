use crate::manifest::Manifest;
use crate::starter;
use dome_scene::Folder;
use std::fs;
use std::path::{Path, PathBuf};

pub const MANIFEST: &str = "project.toml";
pub const ENTRY: &str = "main.scene.toml";

pub struct Project {
    root: PathBuf,
    manifest: Manifest,
}

impl Project {
    pub fn create(root: impl AsRef<Path>, name: &str) -> Result<Self, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err(String::from("a project holds a name"));
        }
        let root = absolute(root.as_ref())?;
        if !vacant(&root) {
            return Err(format!("the project folder {} holds files", root.display()));
        }
        fs::create_dir_all(&root)
            .map_err(|error| format!("the project folder {} opens: {error}", root.display()))?;
        for folder in Folder::ALL {
            fs::create_dir_all(root.join(folder.name())).map_err(|error| {
                format!(
                    "the project folder {} opens: {error}",
                    root.join(folder.name()).display(),
                )
            })?;
        }
        let manifest = Manifest {
            name: String::from(name),
            script_instructions: None,
            script_timeout_ms: None,
        };
        write(&root.join(MANIFEST), &manifest.write())?;
        starter::scaffold(&root)?;
        Ok(Self { root, manifest })
    }

    pub fn open(root: impl AsRef<Path>) -> Result<Self, String> {
        let root = absolute(root.as_ref())?;
        let path = root.join(MANIFEST);
        let text = fs::read_to_string(&path).map_err(|error| {
            format!("the project {} reads no manifest: {error}", root.display())
        })?;
        let manifest = Manifest::parse(&text, &format!("the project manifest {}", path.display()))?;
        for folder in Folder::ALL {
            let held = root.join(folder.name());
            if !held.is_dir() {
                return Err(format!(
                    "the project {} holds no {} folder",
                    root.display(),
                    folder.name(),
                ));
            }
        }
        let entry = root.join(Folder::Scene.name()).join(ENTRY);
        if !entry.is_file() {
            return Err(format!(
                "the project {} holds no entry scene {}",
                root.display(),
                entry.display(),
            ));
        }
        Ok(Self { root, manifest })
    }

    pub fn holds(root: impl AsRef<Path>) -> bool {
        root.as_ref().join(MANIFEST).is_file()
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn name(&self) -> &str {
        &self.manifest.name
    }

    pub fn entry(&self) -> PathBuf {
        self.root.join(Folder::Scene.name()).join(ENTRY)
    }

    pub fn folder(&self, folder: Folder) -> PathBuf {
        self.root.join(folder.name())
    }

    pub fn scripts(&self) -> PathBuf {
        self.folder(Folder::Script)
    }

    pub fn script_instructions(&self) -> Option<usize> {
        self.manifest.script_instructions
    }

    pub fn script_timeout_ms(&self) -> Option<u64> {
        self.manifest.script_timeout_ms
    }
}

fn vacant(root: &Path) -> bool {
    if !root.exists() {
        return true;
    }
    root.is_dir()
        && fs::read_dir(root)
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(false)
}

pub(crate) fn write(path: &Path, text: &str) -> Result<(), String> {
    fs::write(path, text).map_err(|error| format!("the project writes {}: {error}", path.display()))
}

fn absolute(path: &Path) -> Result<PathBuf, String> {
    std::path::absolute(path)
        .map_err(|error| format!("the project root {} resolves: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_scene::Scene;
    use dome_schema::Registry;
    use std::sync::Arc;

    #[test]
    fn a_created_project_holds_every_folder_its_entry_scene_and_its_starter_script() {
        let root = std::env::temp_dir().join(format!("dome-project-create-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let project = Project::create(&root, "probe").expect("the project creates");
        assert_eq!(project.name(), "probe");
        for folder in Folder::ALL {
            assert!(project.folder(folder).is_dir(), "{}", folder.name());
        }
        assert!(project.scripts().join("main.ama").is_file());
        let opened = Project::open(&root).expect("the created project opens");
        assert_eq!(opened.entry(), root.join("scenes").join(ENTRY));
        Scene::load(opened.entry(), opened.root(), Arc::new(Registry::default()))
            .expect("the entry scene parses");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_project_without_its_scripts_folder_keeps_no_layout() {
        let root = std::env::temp_dir().join(format!("dome-project-layout-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let project = Project::create(&root, "probe").expect("the project creates");
        fs::remove_dir_all(project.scripts()).expect("the scripts folder removes");
        let error = Project::open(&root).err().expect("a missing folder fails");
        assert!(error.contains("scripts"), "{error}");
        let _ = fs::remove_dir_all(&root);
    }
}
