use dome_asset::validate_assets;
use dome_project::Project;
use dome_scene::{Folder, Scene, Schema};
use dome_schema::Registry;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_DEPTH: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DetailSort {
    Size,
    Path,
    Kind,
}

impl DetailSort {
    pub(crate) fn of(name: &str) -> Option<Self> {
        match name {
            "size" => Some(Self::Size),
            "path" => Some(Self::Path),
            "kind" => Some(Self::Kind),
            _ => None,
        }
    }
}

pub(crate) fn validate(root: &Path, sort: DetailSort) -> Result<String, String> {
    let root = std::path::absolute(root)
        .map_err(|error| format!("the folder {} resolves: {error}", root.display()))?;
    if !root.is_dir() {
        return Err(format!("the folder {} holds no folder", root.display()));
    }
    let project = if Project::holds(&root) {
        Some(Project::open(&root)?)
    } else {
        None
    };
    let mut documents = Vec::new();
    let mut visited = HashSet::new();
    for folder in [Folder::Scene, Folder::Prefab] {
        let held = root.join(folder.name());
        if held.is_dir() {
            collect(&held, "toml", 0, &mut visited, &mut documents)?;
        }
    }
    let scripts_root = match &project {
        Some(project) => Some(project.scripts()),
        None => {
            let held = root.join(Folder::Script.name());
            held.is_dir().then_some(held)
        }
    };
    let mut scripts = Vec::new();
    if let Some(folder) = &scripts_root {
        collect(folder, "ama", 0, &mut visited, &mut scripts)?;
    }
    scripts.sort();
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
    if let Some(folder) = &scripts_root
        && let Err(error) = ambra_engine::validate(folder)
    {
        failures.push(error);
    }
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
    let assets = summary(&root, &documents, &scripts, &scenes, sort)?;
    Ok(format!("{headline}\n{assets}"))
}

const KIND_NAMES: [&str; 6] = [
    "documents",
    "models",
    "images",
    "sounds",
    "environments",
    "scripts",
];

const DOCUMENT: usize = 0;
const MODEL: usize = 1;
const IMAGE: usize = 2;
const SOUND: usize = 3;
const ENVIRONMENT: usize = 4;
const SCRIPT: usize = 5;

fn summary(
    root: &Path,
    documents: &[PathBuf],
    scripts: &[PathBuf],
    scenes: &[Arc<Scene>],
    sort: DetailSort,
) -> Result<String, String> {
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
    for script in scripts {
        add(script.clone(), SCRIPT)?;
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
    let mut counts = [0usize; 6];
    let mut kind_bytes = [0u64; 6];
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
        kind_bytes[*kind] += len;
        bytes += len;
        let shown = path
            .strip_prefix(&canonical_root)
            .unwrap_or(path)
            .display()
            .to_string()
            .replace('\\', "/");
        detail.push((shown, len, *kind));
    }
    match sort {
        DetailSort::Path => detail.sort(),
        DetailSort::Size => detail
            .sort_by(|first, second| second.1.cmp(&first.1).then_with(|| first.0.cmp(&second.0))),
        DetailSort::Kind => detail.sort_by(|first, second| {
            first
                .2
                .cmp(&second.2)
                .then_with(|| second.1.cmp(&first.1))
                .then_with(|| first.0.cmp(&second.0))
        }),
    }
    let mut lines = vec![format!(
        "assets: {} files {} bytes (documents {} files {} bytes, models {} files {} bytes, images {} files {} bytes, sounds {} files {} bytes, environments {} files {} bytes, scripts {} files {} bytes)",
        files.len(),
        bytes,
        counts[DOCUMENT],
        kind_bytes[DOCUMENT],
        counts[MODEL],
        kind_bytes[MODEL],
        counts[IMAGE],
        kind_bytes[IMAGE],
        counts[SOUND],
        kind_bytes[SOUND],
        counts[ENVIRONMENT],
        kind_bytes[ENVIRONMENT],
        counts[SCRIPT],
        kind_bytes[SCRIPT],
    )];
    let mut grouped = usize::MAX;
    for (shown, len, kind) in detail {
        if sort == DetailSort::Kind && kind != grouped {
            if grouped != usize::MAX {
                lines.push(format!(
                    "{} total: {} bytes",
                    KIND_NAMES[grouped], kind_bytes[grouped]
                ));
            }
            grouped = kind;
            lines.push(format!("{}:", KIND_NAMES[kind]));
        }
        lines.push(format!("{shown} {len}"));
    }
    if sort == DetailSort::Kind && grouped != usize::MAX {
        lines.push(format!(
            "{} total: {} bytes",
            KIND_NAMES[grouped], kind_bytes[grouped]
        ));
    }
    Ok(lines.join("\n"))
}

fn collect(
    folder: &Path,
    extension: &str,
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
            collect(&path, extension, depth + 1, visited, out)?;
            continue;
        }
        if path.extension().is_some_and(|held| held == extension) {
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
        let summary = validate(&root, DetailSort::Size).unwrap();
        let bytes = fs::metadata(&document).unwrap().len();
        assert_eq!(
            summary,
            format!(
                "1 scene validates\nassets: 1 files {bytes} bytes (documents 1 files {bytes} bytes, models 0 files 0 bytes, images 0 files 0 bytes, sounds 0 files 0 bytes, environments 0 files 0 bytes, scripts 0 files 0 bytes)\nscenes/main.scene.toml {bytes}"
            )
        );
        assert!(
            summary
                .lines()
                .nth(1)
                .unwrap()
                .contains(&format!("documents 1 files {bytes} bytes"))
        );
        fs::remove_dir_all(&root).unwrap();
    }

    fn png(width: u32) -> Vec<u8> {
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for byte in bytes {
                crc ^= u32::from(*byte);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(crc & 1));
                }
            }
            crc ^ 0xFFFF_FFFF
        }
        fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            let mut body = Vec::with_capacity(4 + data.len());
            body.extend_from_slice(kind);
            body.extend_from_slice(data);
            out.extend_from_slice(&crc32(&body).to_be_bytes());
        }
        let mut raw = vec![0u8];
        for _ in 0..width {
            raw.extend_from_slice(&[255, 0, 0, 255]);
        }
        let (mut a, mut b) = (1u32, 0u32);
        for byte in &raw {
            a = (a + u32::from(*byte)) % 65521;
            b = (b + a) % 65521;
        }
        let mut data = vec![0x78u8, 0x01, 0x01];
        data.extend_from_slice(&(raw.len() as u16).to_le_bytes());
        data.extend_from_slice(&(!(raw.len() as u16)).to_le_bytes());
        data.extend_from_slice(&raw);
        data.extend_from_slice(&((b << 16) | a).to_be_bytes());
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&1u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        chunk(&mut out, b"IHDR", &ihdr);
        chunk(&mut out, b"IDAT", &data);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    #[test]
    fn detail_lines_sort_by_size_descending() {
        let root = std::env::temp_dir().join(format!("dome-validate-size-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let scenes = root.join("scenes");
        let assets = root.join("assets");
        fs::create_dir_all(&scenes).unwrap();
        fs::create_dir_all(&assets).unwrap();
        let image = |id: &str, file: &str| {
            format!(
                "{{ id = \"{id}\", path = \"assets/{file}\", min_filter = \"linear\", mag_filter = \"linear\", mip_filter = \"linear\", wrap_u = \"repeat\", wrap_v = \"repeat\" }}"
            )
        };
        let text = format!(
            "\
format = \"dome_scene\"
models = []
images = [{}, {}]
sounds = []
environments = []
animations = []
graphs = []

[[meshes]]
id = \"cube\"
shape = \"cube\"

[[materials]]
id = \"small_mat\"
base_color = [1.0, 1.0, 1.0]
alpha = 1.0
alpha_mode = \"opaque\"
alpha_cutoff = 0.5
metallic = 0.0
roughness = 0.6
normal_scale = 1.0
occlusion_strength = 1.0
emissive = [0.0, 0.0, 0.0]
base_color_image = \"small\"

[[materials]]
id = \"big_mat\"
base_color = [1.0, 1.0, 1.0]
alpha = 1.0
alpha_mode = \"opaque\"
alpha_cutoff = 0.5
metallic = 0.0
roughness = 0.6
normal_scale = 1.0
occlusion_strength = 1.0
emissive = [0.0, 0.0, 0.0]
base_color_image = \"big\"

[[nodes]]
id = \"camera\"
transform = {{ translation = [0.0, 1.0, 4.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }}
camera = {{ vertical_fov = 60.0, near = 0.1, far = 1000.0 }}
audio_listener = {{}}

[[nodes]]
id = \"master\"
audio_bus = {{ gain_db = 0.0, mute = false, send_db = 0.0 }}

[[nodes]]
id = \"small_cube\"
mesh = {{ mesh = \"cube\", material = \"small_mat\", tint = [1.0, 1.0, 1.0] }}

[[nodes]]
id = \"big_cube\"
mesh = {{ mesh = \"cube\", material = \"big_mat\", tint = [1.0, 1.0, 1.0] }}
",
            image("small", "small.png"),
            image("big", "big.png")
        );
        let document = scenes.join("main.scene.toml");
        fs::write(&document, text).unwrap();
        fs::write(assets.join("small.png"), png(1)).unwrap();
        fs::write(assets.join("big.png"), png(800)).unwrap();
        let summary = validate(&root, DetailSort::Size).unwrap();
        let len = |path: &Path| fs::metadata(path).unwrap().len();
        let (doc, small, big) = (
            len(&document),
            len(&assets.join("small.png")),
            len(&assets.join("big.png")),
        );
        assert!(
            big > doc && doc > small,
            "fixture sizes {big} {doc} {small}"
        );
        assert_eq!(
            summary,
            format!(
                "1 scene validates\nassets: 3 files {} bytes (documents 1 files {doc} bytes, models 0 files 0 bytes, images 2 files {} bytes, sounds 0 files 0 bytes, environments 0 files 0 bytes, scripts 0 files 0 bytes)\nassets/big.png {big}\nscenes/main.scene.toml {doc}\nassets/small.png {small}",
                big + doc + small,
                big + small
            )
        );
        let by_path = validate(&root, DetailSort::Path).unwrap();
        assert_eq!(
            by_path,
            format!(
                "1 scene validates\nassets: 3 files {} bytes (documents 1 files {doc} bytes, models 0 files 0 bytes, images 2 files {} bytes, sounds 0 files 0 bytes, environments 0 files 0 bytes, scripts 0 files 0 bytes)\nassets/big.png {big}\nassets/small.png {small}\nscenes/main.scene.toml {doc}",
                big + doc + small,
                big + small
            )
        );
        let by_kind = validate(&root, DetailSort::Kind).unwrap();
        assert_eq!(
            by_kind,
            format!(
                "1 scene validates\nassets: 3 files {} bytes (documents 1 files {doc} bytes, models 0 files 0 bytes, images 2 files {} bytes, sounds 0 files 0 bytes, environments 0 files 0 bytes, scripts 0 files 0 bytes)\ndocuments:\nscenes/main.scene.toml {doc}\ndocuments total: {doc} bytes\nimages:\nassets/big.png {big}\nassets/small.png {small}\nimages total: {} bytes",
                big + doc + small,
                big + small,
                big + small
            )
        );
        let headline = |text: &str| text.lines().nth(1).unwrap().to_owned();
        assert_eq!(headline(&summary), headline(&by_path));
        assert_eq!(headline(&summary), headline(&by_kind));
        assert!(headline(&by_kind).contains(&format!("documents 1 files {doc} bytes")));
        assert!(headline(&by_kind).contains(&format!("images 2 files {} bytes", big + small)));
        let subtotals: Vec<String> = by_kind
            .lines()
            .filter(|line| line.contains(" total: "))
            .map(str::to_owned)
            .collect();
        assert_eq!(
            subtotals,
            [
                format!("documents total: {doc} bytes"),
                format!("images total: {} bytes", big + small),
            ]
        );
        assert_eq!(doc + (big + small), big + doc + small);
        fs::remove_dir_all(&root).unwrap();
    }
}

#[cfg(test)]
mod project_script_tests {
    use super::*;
    use dome_project::Project;

    #[test]
    fn a_project_validates_its_starter_scripts_and_reports_broken_ones() {
        let root =
            std::env::temp_dir().join(format!("dome-validate-project-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let project = Project::create(&root, "probe").expect("the project creates");
        let summary = validate(project.root(), DetailSort::Size).expect("the starter validates");
        assert!(summary.contains("scripts 1 files"), "{summary}");
        assert!(summary.contains("scripts/main.ama"), "{summary}");
        let script = project.scripts().join("main.ama");
        let bytes = fs::metadata(&script).unwrap().len();
        assert!(
            summary.contains(&format!("scripts/main.ama {bytes}")),
            "{summary}"
        );
        fs::write(&script, "component Broken {\n    Speed: float,\n}\n").unwrap();
        let error = validate(project.root(), DetailSort::Size).expect_err("the bad script fails");
        assert!(
            error.contains("snake_case") || error.contains("PascalCase"),
            "{error}"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
