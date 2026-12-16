use crate::cache::CookStore;
use dome_scene::Scene;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CookReport {
    pub assets: usize,
    pub cached: usize,
    pub built: usize,
}

pub fn cook_scene(scene: Arc<Scene>, store: Arc<CookStore>) -> Result<CookReport, String> {
    crate::library::cook(scene, store)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_schema::Registry;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn temp(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("dome-cook-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::create_dir_all(root.join("scenes")).unwrap();
        root
    }

    fn scene_text() -> &'static str {
        "\
format = \"dome_scene\"
models = []
images = [{ id = \"pixel\", path = \"assets/pixel.png\", min_filter = \"linear\", mag_filter = \"linear\", mip_filter = \"linear\", wrap_u = \"repeat\", wrap_v = \"repeat\" }]
sounds = []
environments = []
animations = []
graphs = []

[[meshes]]
id = \"cube\"
shape = \"cube\"

[[materials]]
id = \"grey\"
base_color = [1.0, 1.0, 1.0]
alpha = 1.0
alpha_mode = \"opaque\"
alpha_cutoff = 0.5
metallic = 0.0
roughness = 0.6
normal_scale = 1.0
occlusion_strength = 1.0
emissive = [0.0, 0.0, 0.0]
base_color_image = \"pixel\"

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
"
    }

    fn scene(root: &Path) -> Arc<Scene> {
        let path = root.join("scenes").join("main.scene.toml");
        fs::write(&path, scene_text()).unwrap();
        Arc::new(Scene::load(path, root, Arc::new(Registry::default())).unwrap())
    }

    #[test]
    fn content_cache_hits_rebuilds_on_source_change_and_recovers_from_corruption() {
        let root = temp("invalidation");
        let original = dome_image::encode(1, 1, &[255, 0, 0, 255]);
        fs::write(root.join("assets/pixel.png"), &original).unwrap();
        let scene = scene(&root);
        let store = Arc::new(CookStore::project(&root));
        let first = cook_scene(Arc::clone(&scene), Arc::clone(&store)).unwrap();
        assert_eq!(
            first,
            CookReport {
                assets: 2,
                cached: 0,
                built: 2
            }
        );
        let second = cook_scene(Arc::clone(&scene), Arc::clone(&store)).unwrap();
        assert_eq!(
            second,
            CookReport {
                assets: 2,
                cached: 2,
                built: 0
            }
        );
        let changed = dome_image::encode(2, 1, &[0, 255, 0, 255, 0, 0, 255, 255]);
        fs::write(root.join("assets/pixel.png"), changed).unwrap();
        let third = cook_scene(Arc::clone(&scene), Arc::clone(&store)).unwrap();
        assert_eq!(
            third,
            CookReport {
                assets: 2,
                cached: 1,
                built: 1
            }
        );
        fs::write(root.join("assets/pixel.png"), &original).unwrap();
        let reverted = cook_scene(Arc::clone(&scene), Arc::clone(&store)).unwrap();
        assert_eq!(
            reverted,
            CookReport {
                assets: 2,
                cached: 2,
                built: 0
            }
        );
        for entry in fs::read_dir(store.root()).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|held| held == "cook") {
                fs::write(&path, b"broken cache").unwrap();
            }
        }
        let recovered = cook_scene(Arc::clone(&scene), Arc::clone(&store)).unwrap();
        assert_eq!(
            recovered,
            CookReport {
                assets: 2,
                cached: 0,
                built: 2
            }
        );
        let settled = cook_scene(scene, store).unwrap();
        assert_eq!(
            settled,
            CookReport {
                assets: 2,
                cached: 2,
                built: 0
            }
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn invalid_assets_trail_the_cache_errors() {
        let root = temp("fault");
        fs::write(root.join("assets/pixel.png"), b"not an image").unwrap();
        let scene = scene(&root);
        let store = Arc::new(CookStore::project(&root));
        let error = cook_scene(scene, store).expect_err("a broken image fails the cook");
        assert!(error.contains("pixel"), "{error}");
        let _ = fs::remove_dir_all(&root);
    }
}
