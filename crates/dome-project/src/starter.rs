use crate::project::{ENTRY, write as write_text};
use dome_scene::Folder;
use std::path::Path;

pub const STARTER_SCRIPT: &str = r#"component Spin {
    speed: float = 1.0,
}

boot {
    let cube = find("cube");
    add(cube, Spin {});
}

system turn(spin: read Spin) {
    rotate_y(self, spin.speed * delta());
}

schedule update {
    turn,
}
"#;

const SCENE: &str = r#"format = "dome_scene"
models = []
images = []
sounds = []
environments = []
animations = []
graphs = []

[[meshes]]
id = "cube"
shape = "cube"

[[materials]]
id = "grey"
base_color = [0.72, 0.72, 0.75]
alpha = 1.0
alpha_mode = "opaque"
alpha_cutoff = 0.5
metallic = 0.0
roughness = 0.6
normal_scale = 1.0
occlusion_strength = 1.0
emissive = [0.0, 0.0, 0.0]

[[nodes]]
id = "camera"
transform = { translation = [0.0, 1.0, 4.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }
camera = { vertical_fov = 60.0, near = 0.1, far = 1000.0 }
audio_listener = {}

[[nodes]]
id = "master"
audio_bus = { gain_db = 0.0, mute = false, send_db = 0.0 }

[[nodes]]
id = "sun"
transform = { translation = [0.0, 0.0, 0.0], rotation = [-0.35251, -0.25266, -0.09945, 0.89556], scale = [1.0, 1.0, 1.0] }
directional_light = { color = [1.0, 1.0, 1.0], intensity = 3.1415927, shadow_distance = 100.0 }

[[nodes]]
id = "lamp"
transform = { translation = [0.0, 2.0, 0.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }
point_light = { color = [1.0, 1.0, 1.0], intensity = 20.0, range = 10.0 }

[[nodes]]
id = "cube"
mesh = { mesh = "cube", material = "grey", tint = [1.0, 1.0, 1.0] }
"#;

pub(crate) fn scaffold(root: &Path) -> Result<(), String> {
    write_text(&root.join(Folder::Scene.name()).join(ENTRY), SCENE)?;
    write_text(
        &root.join(Folder::Script.name()).join("main.ama"),
        STARTER_SCRIPT,
    )
}
