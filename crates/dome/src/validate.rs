use dome_asset::validate_assets;
use dome_project::Project;
use dome_scene::{Folder, Scene, Schema};
use dome_schema::Registry;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_DEPTH: usize = 32;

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
    let mut visited = HashSet::new();
    for folder in [Folder::Scene, Folder::Prefab] {
        let held = root.join(folder.name());
        if held.is_dir() {
            collect(&held, 0, &mut visited, &mut documents)?;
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
    let mut scenes = Vec::new();
    for document in &documents {
        let name = document
            .strip_prefix(&root)
            .unwrap_or(document)
            .display()
            .to_string()
            .replace('\\', "/");
        match Scene::load(document, &root, Arc::clone(&schema)) {
            Ok(scene) => {
                let scene = Arc::new(scene);
                if let Err(error) = validate_assets(Arc::clone(&scene)) {
                    failures.push(format!("{name}: {error}"));
                } else {
                    scenes.push(scene);
                }
            }
            Err(error) => failures.push(format!("{name}: {error}")),
        }
    }
    if !failures.is_empty() {
        return Err(failures.join("\n"));
    }
    let headline = match documents.len() {
        1 => String::from("1 scene validates"),
        count => format!("{count} scenes validate"),
    };
    let assets = summary(&root, &documents, &scenes)?;
    Ok(format!("{headline}\n{assets}"))
}

const DOCUMENT: usize = 0;
const MODEL: usize = 1;
const IMAGE: usize = 2;
const SOUND: usize = 3;
const ENVIRONMENT: usize = 4;

fn summary(root: &Path, documents: &[PathBuf], scenes: &[Arc<Scene>]) -> Result<String, String> {
    let mut files: HashMap<PathBuf, usize> = HashMap::new();
    let mut add = |path: PathBuf, kind: usize| -> Result<(), String> {
        let canonical = path
            .canonicalize()
            .map_err(|error| format!("the asset {} resolves: {error}", path.display()))?;
        files.entry(canonical).or_insert(kind);
        Ok(())
    };
    for document in documents {
        add(document.clone(), DOCUMENT)?;
    }
    for scene in scenes {
        for model in scene.models() {
            add(scene.asset(&model.path), MODEL)?;
        }
        for image in scene.images() {
            if let Some(path) = image.source.path() {
                add(scene.asset(path), IMAGE)?;
            }
        }
        for sound in scene.sounds() {
            add(scene.asset(&sound.path), SOUND)?;
        }
        for environment in scene.environments() {
            if let Some(path) = environment.panorama() {
                add(scene.asset(path), ENVIRONMENT)?;
            }
        }
    }
    let mut counts = [0usize; 5];
    let mut bytes = 0u64;
    let mut detail = Vec::with_capacity(files.len());
    let canonical_root = root
        .canonicalize()
        .map_err(|error| format!("the folder {} resolves: {error}", root.display()))?;
    for (path, kind) in &files {
        counts[*kind] += 1;
        let len = fs::metadata(path)
            .map_err(|error| format!("the asset {} sizes: {error}", path.display()))?
            .len();
        bytes += len;
        let shown = path
            .strip_prefix(&canonical_root)
            .unwrap_or(path)
            .display()
            .to_string()
            .replace('\\', "/");
        detail.push((shown, len));
    }
    detail.sort();
    let mut lines = vec![format!(
        "assets: {} files {} bytes (documents {}, models {}, images {}, sounds {}, environments {})",
        files.len(),
        bytes,
        counts[DOCUMENT],
        counts[MODEL],
        counts[IMAGE],
        counts[SOUND],
        counts[ENVIRONMENT],
    )];
    for (shown, len) in detail {
        lines.push(format!("{shown} {len}"));
    }
    Ok(lines.join("\n"))
}

fn collect(
    folder: &Path,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<PathBuf>,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!(
            "the folder {} nests beyond {MAX_DEPTH} levels",
            folder.display()
        ));
    }
    let canonical = folder
        .canonicalize()
        .map_err(|error| format!("the folder {} reads: {error}", folder.display()))?;
    if !visited.insert(canonical) {
        return Ok(());
    }
    let mut entries = fs::read_dir(folder)
        .map_err(|error| format!("the folder {} reads: {error}", folder.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("the folder {} reads: {error}", folder.display()))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, depth + 1, visited, out)?;
            continue;
        }
        if path.extension().is_some_and(|held| held == "toml") {
            out.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_counts_the_document_bytes() {
        let root =
            std::env::temp_dir().join(format!("dome-validate-summary-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let scenes = root.join("scenes");
        fs::create_dir_all(&scenes).unwrap();
        let text = "\
format = \"dome_scene\"
models = []
images = []
sounds = []
environments = []
animations = []
graphs = []

[[meshes]]
id = \"cube\"
shape = \"cube\"

[[materials]]
id = \"grey\"
base_color = [0.72, 0.72, 0.75]
alpha = 1.0
alpha_mode = \"opaque\"
alpha_cutoff = 0.5
metallic = 0.0
roughness = 0.6
normal_scale = 1.0
occlusion_strength = 1.0
emissive = [0.0, 0.0, 0.0]

[[nodes]]
id = \"camera\"
transform = { translation = [0.0, 1.0, 4.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }
camera = { vertical_fov = 60.0, near = 0.1, far = 1000.0 }
audio_listener = {}

[[nodes]]
id = \"master\"
audio_bus = { gain_db = 0.0, mute = false, send_db = 0.0 }

[[nodes]]
id = \"cube\"
mesh = { mesh = \"cube\", material = \"grey\", tint = [1.0, 1.0, 1.0] }
";
        let document = scenes.join("main.scene.toml");
        fs::write(&document, text).unwrap();
        let summary = validate(&root).unwrap();
        let bytes = fs::metadata(&document).unwrap().len();
        assert_eq!(
            summary,
            format!(
                "1 scene validates\nassets: 1 files {bytes} bytes (documents 1, models 0, images 0, sounds 0, environments 0)\nscenes/main.scene.toml {bytes}"
            )
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
