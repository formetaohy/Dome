use crate::animation::AnimationEntry;
use crate::environment::{EnvironmentEntry, EnvironmentSource};
use crate::graph::{
    GraphAsset, GraphCondition, GraphEntry, GraphParameter, GraphState, GraphTransition,
};
use crate::image::{ImageEntry, ImageSource};
use crate::material::MaterialEntry;
use crate::mesh::{Geometry, MeshEntry};
use crate::model::ModelEntry;
use crate::node::{InstanceOverride, Node};
use crate::scene::Scene;
use crate::skin::SkinEntry;
use crate::sound::SoundEntry;
use crate::table::Table;
use crate::value::Value;
use dome_animation::Parameter;
use dome_ecs::{State, StateHasher};
use dome_material::{FACTORS, FactorValue, TextureSlot};
use dome_render::Vertex;
use dome_render::environment::Atmosphere;
use std::path::Path;

impl Scene {
    pub fn feed_state(&self, state: &mut StateHasher) {
        state.feed_text("scene");
        state.feed_bool(self.prefab);
        feed_texts(
            state,
            self.prefabs
                .iter()
                .map(|path| path.to_string_lossy().into_owned()),
        );
        self.owners.feed_state(state);
        self.views.feed_state(state);
        feed_table(state, self.images.as_ref(), feed_image);
        feed_table(state, self.meshes.as_ref(), feed_mesh);
        feed_table(state, self.materials.as_ref(), feed_material);
        feed_table(state, self.models.as_ref(), feed_model);
        feed_table(state, self.skins.as_ref(), feed_skin);
        feed_table(state, self.animations.as_ref(), feed_animation);
        feed_table(state, self.graphs.as_ref(), feed_graph);
        feed_table(state, self.sounds.as_ref(), feed_sound);
        feed_table(state, self.environments.as_ref(), feed_environment);
        let nodes = self.nodes.iter().collect::<Vec<_>>();
        state.feed_u64(nodes.len() as u64);
        for node in nodes {
            feed_node(state, node);
        }
        state.feed_u64(self.catalog.len() as u64);
        for (path, scene) in self.catalog.iter() {
            feed_path(state, path);
            scene.feed_state(state);
        }
        state.feed_u64(self.catalog_assets.len() as u64);
        for (kind, id) in self.catalog_assets.iter() {
            state.feed_text(kind.name());
            state.feed_text(id);
        }
    }
}

trait IdentifiedEntry {
    fn entry_id(&self) -> &str;
}

macro_rules! identified {
    ($($entry:ty),* $(,)?) => {
        $(impl IdentifiedEntry for $entry {
            fn entry_id(&self) -> &str {
                &self.id
            }
        })*
    };
}

identified!(
    ImageEntry,
    MeshEntry,
    MaterialEntry,
    ModelEntry,
    SkinEntry,
    AnimationEntry,
    GraphEntry,
    SoundEntry,
    EnvironmentEntry,
);

fn feed_table<T: IdentifiedEntry>(
    state: &mut StateHasher,
    table: &Table<T>,
    feed: fn(&mut StateHasher, &T),
) {
    let mut entries = table.iter().collect::<Vec<_>>();
    entries.sort_by(|left, right| left.entry_id().cmp(right.entry_id()));
    state.feed_u64(entries.len() as u64);
    for entry in entries {
        feed(state, entry);
    }
}

fn feed_texts(state: &mut StateHasher, texts: impl IntoIterator<Item = String>) {
    let texts = texts.into_iter().collect::<Vec<_>>();
    state.feed_u64(texts.len() as u64);
    for text in texts {
        state.feed_text(&text);
    }
}

fn feed_path(state: &mut StateHasher, path: &Path) {
    state.feed_text(&path.to_string_lossy());
}

fn feed_sampler(state: &mut StateHasher, sampler: &dome_material::SamplerDesc) {
    state.feed_text(sampler.min_filter.name());
    state.feed_text(sampler.mag_filter.name());
    state.feed_text(sampler.mip_filter.name());
    state.feed_text(sampler.address_mode_u.name());
    state.feed_text(sampler.address_mode_v.name());
    match sampler.compare {
        Some(compare) => {
            state.feed_bool(true);
            state.feed_u32(compare.code());
        }
        None => state.feed_bool(false),
    }
}

fn feed_image(state: &mut StateHasher, entry: &ImageEntry) {
    state.feed_text(&entry.id);
    match &entry.source {
        ImageSource::Path(path) => {
            state.feed_text("path");
            feed_path(state, path);
        }
        ImageSource::Model { model, image } => {
            state.feed_text("model");
            state.feed_text(model.as_str());
            state.feed_u32(*image);
        }
    }
    feed_sampler(state, &entry.sampler);
}

fn feed_mesh(state: &mut StateHasher, entry: &MeshEntry) {
    state.feed_text(&entry.id);
    match entry.asset.geometry() {
        Geometry::Shape(shape) => {
            state.feed_text("shape");
            state.feed_text(shape.name());
        }
        Geometry::Vertices(vertices) => {
            state.feed_text("vertices");
            state.feed_u64(vertices.len() as u64);
            for vertex in vertices.iter() {
                feed_vertex(state, vertex);
            }
        }
        Geometry::Model {
            model,
            mesh,
            primitive,
        } => {
            state.feed_text("model");
            state.feed_text(model.as_str());
            state.feed_u32(*mesh);
            state.feed_u32(*primitive);
        }
    }
    match entry.asset.skin() {
        Some(skin) => {
            state.feed_bool(true);
            state.feed_u32(skin.joint_bound());
        }
        None => state.feed_bool(false),
    }
}

fn feed_vertex(state: &mut StateHasher, vertex: &Vertex) {
    for value in vertex.position {
        state.feed_f32(value);
    }
    for value in vertex.normal {
        state.feed_f32(value);
    }
    for value in vertex.uv {
        state.feed_f32(value);
    }
    for value in vertex.uv1 {
        state.feed_f32(value);
    }
    for value in vertex.color {
        state.feed_f32(value);
    }
    for value in vertex.tangent {
        state.feed_f32(value);
    }
}

fn feed_material(state: &mut StateHasher, entry: &MaterialEntry) {
    state.feed_text(&entry.id);
    for spec in FACTORS {
        state.feed_text(spec.field.name());
        match entry.asset.factors.factor(spec.field) {
            FactorValue::Number(bits) => {
                state.feed_u32(bits);
            }
            FactorValue::Vector3(bits) => {
                for bits in bits {
                    state.feed_u32(bits);
                }
            }
            FactorValue::Bool(value) => state.feed_bool(value),
            FactorValue::Mode(mode) => state.feed_text(mode.name()),
        }
    }
    for slot in TextureSlot::ALL {
        match entry.asset.texture(slot) {
            Some(texture) => {
                state.feed_bool(true);
                state.feed_text(texture.image.as_str());
                state.feed_text(texture.coordinate.name());
                state.feed_f32(texture.transform.offset.x);
                state.feed_f32(texture.transform.offset.y);
                state.feed_f32(texture.transform.rotation);
                state.feed_f32(texture.transform.scale.x);
                state.feed_f32(texture.transform.scale.y);
            }
            None => state.feed_bool(false),
        }
    }
}

fn feed_model(state: &mut StateHasher, entry: &ModelEntry) {
    state.feed_text(&entry.id);
    feed_path(state, &entry.path);
}

fn feed_skin(state: &mut StateHasher, entry: &SkinEntry) {
    state.feed_text(&entry.id);
    state.feed_text(entry.asset.model_of().as_str());
    state.feed_u32(entry.asset.index());
    state.feed_u64(entry.asset.joints().len() as u64);
    for joint in entry.asset.joints() {
        state.feed_text(joint.as_str());
    }
}

fn feed_animation(state: &mut StateHasher, entry: &AnimationEntry) {
    state.feed_text(&entry.id);
    state.feed_text(entry.asset.model_of().as_str());
    state.feed_u32(entry.asset.index());
    state.feed_u64(entry.asset.targets().len() as u64);
    for target in entry.asset.targets() {
        state.feed_text(target.as_str());
    }
}

pub(crate) fn feed_graph(state: &mut StateHasher, entry: &GraphEntry) {
    state.feed_text(&entry.id);
    feed_graph_asset(state, &entry.asset);
}

fn feed_graph_asset(state: &mut StateHasher, asset: &GraphAsset) {
    state.feed_text(asset.entry());
    state.feed_u64(asset.parameters().len() as u64);
    for parameter in asset.parameters() {
        feed_graph_parameter(state, parameter);
    }
    state.feed_u64(asset.states().len() as u64);
    for held in asset.states() {
        feed_graph_state(state, held);
    }
    state.feed_u64(asset.transitions().len() as u64);
    for transition in asset.transitions() {
        feed_graph_transition(state, transition);
    }
}

fn feed_graph_parameter(state: &mut StateHasher, parameter: &GraphParameter) {
    state.feed_text(parameter.name());
    feed_parameter_value(state, parameter.default());
}

fn feed_graph_state(state: &mut StateHasher, held: &GraphState) {
    state.feed_text(held.id());
    state.feed_text(held.clip().as_str());
    state.feed_f32(held.speed());
    state.feed_bool(held.looped());
}

fn feed_graph_transition(state: &mut StateHasher, transition: &GraphTransition) {
    state.feed_text(transition.from());
    state.feed_text(transition.to());
    state.feed_f32(transition.fade());
    state.feed_f32(transition.exit());
    state.feed_u64(transition.conditions().len() as u64);
    for condition in transition.conditions() {
        feed_graph_condition(state, condition);
    }
}

fn feed_graph_condition(state: &mut StateHasher, condition: &GraphCondition) {
    state.feed_text(condition.parameter());
    state.feed_text(condition.comparison().name());
    feed_parameter_value(state, condition.value());
}

fn feed_parameter_value(state: &mut StateHasher, value: Parameter) {
    state.feed_text(value.name());
    match value {
        Parameter::Number(value) => state.feed_f32(value),
        Parameter::Boolean(value) => state.feed_bool(value),
    }
}

fn feed_sound(state: &mut StateHasher, entry: &SoundEntry) {
    state.feed_text(&entry.id);
    feed_path(state, &entry.path);
    state.feed_bool(entry.stream);
}

fn feed_environment(state: &mut StateHasher, entry: &EnvironmentEntry) {
    state.feed_text(&entry.id);
    match &entry.source {
        EnvironmentSource::Panorama(path) => {
            state.feed_text("panorama");
            feed_path(state, path);
        }
        EnvironmentSource::Atmosphere(atmosphere) => {
            state.feed_text("atmosphere");
            feed_atmosphere(state, atmosphere);
        }
        EnvironmentSource::Capture => state.feed_text("capture"),
    }
}

fn feed_atmosphere(state: &mut StateHasher, atmosphere: &Atmosphere) {
    state.feed_f32(atmosphere.sun_elevation);
    state.feed_f32(atmosphere.sun_azimuth);
    state.feed_f32(atmosphere.sun_intensity);
    state.feed_f32(atmosphere.rayleigh);
    state.feed_f32(atmosphere.mie);
    state.feed_f32(atmosphere.mie_anisotropy);
    state.feed_f32(atmosphere.ozone);
    state.feed_vec3(atmosphere.ground_albedo);
    state.feed_f32(atmosphere.altitude);
}

fn feed_node(state: &mut StateHasher, node: &Node) {
    state.feed_text(&node.id);
    match &node.parent {
        Some(parent) => {
            state.feed_bool(true);
            state.feed_text(parent);
        }
        None => state.feed_bool(false),
    }
    feed_transform(state, node.transform);
    match node.prefab() {
        Some(prefab) => {
            state.feed_bool(true);
            feed_path(state, prefab);
        }
        None => state.feed_bool(false),
    }
    match node.model() {
        Some(model) => {
            state.feed_bool(true);
            state.feed_text(model.as_str());
        }
        None => state.feed_bool(false),
    }
    match node.owner() {
        Some(owner) => {
            state.feed_bool(true);
            state.feed_text(owner);
        }
        None => state.feed_bool(false),
    }
    state.feed_u64(node.overrides().len() as u64);
    for entry in node.overrides() {
        feed_override(state, entry);
    }
    state.feed_u64(node.additions().len() as u64);
    for addition in node.additions() {
        feed_node(state, addition);
    }
    state.feed_u64(node.removals().len() as u64);
    for removal in node.removals() {
        state.feed_text(removal);
    }
    let components = node.components().collect::<Vec<_>>();
    state.feed_u64(components.len() as u64);
    for (name, component) in components {
        state.feed_text(name);
        state.feed_text(&component.observed().write());
    }
}

fn feed_transform(state: &mut StateHasher, transform: dome_math::Transform) {
    state.feed_vec3(transform.translation);
    state.feed_quat(transform.rotation);
    state.feed_vec3(transform.scale);
}

fn feed_override(state: &mut StateHasher, entry: &InstanceOverride) {
    state.feed_text(&entry.node);
    state.feed_text(&entry.path);
    feed_value(state, &entry.value);
}

fn feed_value(state: &mut StateHasher, value: &Value) {
    state.feed_text(value.kind());
    match value {
        Value::Number(value) => state.feed_f32(*value),
        Value::Bool(value) => state.feed_bool(*value),
        Value::Text(value) => state.feed_text(value),
        Value::Vector(value) => state.feed_vec3(*value),
        Value::Color(value) => state.feed_vec4(*value),
    }
}

impl crate::owner::Owners {
    pub(crate) fn feed_state(&self, state: &mut StateHasher) {
        let mut entries = self.entries().iter().collect::<Vec<_>>();
        entries.sort_by(|left, right| {
            (left.kind.name(), left.id.as_str()).cmp(&(right.kind.name(), right.id.as_str()))
        });
        state.feed_u64(entries.len() as u64);
        for entry in entries {
            state.feed_text(entry.kind.name());
            state.feed_text(&entry.id);
            feed_path(state, &entry.source);
        }
        state.feed_u64(self.declarations().len() as u64);
        for (source, assets) in self.declarations() {
            feed_path(state, source);
            state.feed_u64(assets.len() as u64);
            for (kind, id) in assets {
                state.feed_text(kind.name());
                state.feed_text(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::AnimationAsset;
    use crate::component::{Component, Schema};
    use crate::material::MaterialAsset;
    use crate::mesh::MeshAsset;
    use crate::reference::{AnimationId, ModelId, NodeId};
    use crate::shape::Shape;
    use crate::skin::SkinAsset;
    use dome_material::TextureTransform;
    use dome_math::{Transform, Vec3};
    use dome_toml::Toml;
    use std::sync::Arc;

    struct Empty;

    impl Schema for Empty {
        fn specs(&self) -> &[&'static crate::component::ComponentSpec] {
            &[]
        }

        fn spec(&self, _name: &str) -> Option<&'static crate::component::ComponentSpec> {
            None
        }

        fn parse(
            &self,
            _name: &str,
            _value: Toml,
            _what: &str,
        ) -> Result<Box<dyn Component>, String> {
            Err(String::from("the empty schema parses no component"))
        }

        fn create(&self, _scene: &Scene, _name: &str) -> Result<Box<dyn Component>, String> {
            Err(String::from("the empty schema creates no component"))
        }
    }

    fn digest(scene: &Scene) -> u64 {
        let mut state = StateHasher::new();
        scene.feed_state(&mut state);
        state.finish()
    }

    fn sample() -> Scene {
        let mut scene = Scene::new(".", Arc::new(Empty));
        Arc::make_mut(&mut scene.images).push(ImageEntry::new("img", "assets/a.png"));
        Arc::make_mut(&mut scene.meshes)
            .push(MeshEntry::new("mesh", MeshAsset::shape(Shape::Cube)));
        Arc::make_mut(&mut scene.materials)
            .push(MaterialEntry::new("mat", MaterialAsset::default()));
        Arc::make_mut(&mut scene.models).push(ModelEntry::new("model", "assets/a.glb"));
        Arc::make_mut(&mut scene.skins).push(SkinEntry::new(
            "skin",
            SkinAsset::project(ModelId::new("model"), 0, 1, |_| Ok(NodeId::new("a"))).unwrap(),
        ));
        Arc::make_mut(&mut scene.animations).push(AnimationEntry::new(
            "anim",
            AnimationAsset::model(ModelId::new("model"), 0, vec![NodeId::new("a")]),
        ));
        Arc::make_mut(&mut scene.sounds).push(SoundEntry::new("sound", "assets/a.wav"));
        Arc::make_mut(&mut scene.environments).push(EnvironmentEntry::with_atmosphere(
            "env",
            dome_render::environment::Atmosphere::default(),
        ));
        Arc::make_mut(&mut scene.graphs).push(GraphEntry::new(
            "graph",
            GraphAsset::new(
                "idle",
                Vec::new(),
                vec![GraphState::new("idle", AnimationId::new("anim"), 1.0, true).unwrap()],
                Vec::new(),
            ),
        ));
        scene.add_prefab(Path::new("prefabs/a.toml"));
        let mut node = Node::new("a");
        node.set_transform(Transform::from_translation(Vec3::X));
        let mut child = Node::new("b");
        child.parent = Some(String::from("a"));
        scene.replace_nodes(vec![node, child]);
        scene
    }

    #[test]
    fn identical_scenes_share_a_digest_across_revisions() {
        let first = sample();
        let second = sample();
        assert_ne!(first.revision(), second.revision());
        assert_eq!(digest(&first), digest(&second));
    }

    #[test]
    fn every_scene_table_reaches_the_digest() {
        let base = digest(&sample());
        let mut scene = sample();
        Arc::make_mut(&mut scene.images)
            .get_mut("img")
            .unwrap()
            .source = ImageSource::Path("assets/b.png".into());
        assert_ne!(base, digest(&scene), "image");
        let mut scene = sample();
        Arc::make_mut(&mut scene.meshes)
            .get_mut("mesh")
            .unwrap()
            .asset
            .geometry = Geometry::Shape(Shape::Sphere);
        assert_ne!(base, digest(&scene), "mesh");
        let mut scene = sample();
        Arc::make_mut(&mut scene.materials)
            .get_mut("mat")
            .unwrap()
            .asset
            .roughness = 0.5;
        assert_ne!(base, digest(&scene), "material factor");
        let mut scene = sample();
        Arc::make_mut(&mut scene.materials)
            .get_mut("mat")
            .unwrap()
            .asset
            .textures[0] = Some(
            crate::material::MaterialTexture::new(crate::reference::ImageId::new("img")).transform(
                TextureTransform {
                    rotation: 0.5,
                    ..TextureTransform::IDENTITY
                },
            ),
        );
        assert_ne!(base, digest(&scene), "material texture");
        let mut scene = sample();
        Arc::make_mut(&mut scene.models)
            .get_mut("model")
            .unwrap()
            .path = "assets/b.glb".into();
        assert_ne!(base, digest(&scene), "model");
        let mut scene = sample();
        Arc::make_mut(&mut scene.skins)
            .get_mut("skin")
            .unwrap()
            .asset =
            SkinAsset::project(ModelId::new("model"), 0, 1, |_| Ok(NodeId::new("b"))).unwrap();
        assert_ne!(base, digest(&scene), "skin");
        let mut scene = sample();
        Arc::make_mut(&mut scene.animations)
            .get_mut("anim")
            .unwrap()
            .asset = AnimationAsset::model(ModelId::new("model"), 0, vec![NodeId::new("b")]);
        assert_ne!(base, digest(&scene), "animation");
        let mut scene = sample();
        Arc::make_mut(&mut scene.sounds)
            .get_mut("sound")
            .unwrap()
            .path = "assets/b.wav".into();
        assert_ne!(base, digest(&scene), "sound");
        let mut scene = sample();
        Arc::make_mut(&mut scene.environments)
            .get_mut("env")
            .unwrap()
            .source = EnvironmentSource::Capture;
        assert_ne!(base, digest(&scene), "environment");
        let mut scene = sample();
        Arc::make_mut(&mut scene.graphs)
            .get_mut("graph")
            .unwrap()
            .asset = GraphAsset::new(
            "idle",
            Vec::new(),
            vec![GraphState::new("idle", AnimationId::new("anim"), 2.0, true).unwrap()],
            Vec::new(),
        );
        assert_ne!(base, digest(&scene), "graph");
        let mut scene = sample();
        scene.add_prefab(Path::new("prefabs/b.toml"));
        assert_ne!(base, digest(&scene), "prefab");
        let mut scene = sample();
        let mut node = Node::new("a");
        node.set_transform(Transform::from_translation(Vec3::Y));
        let mut child = Node::new("b");
        child.parent = Some(String::from("a"));
        scene.replace_nodes(vec![node, child]);
        assert_ne!(base, digest(&scene), "node transform");
        let mut scene = sample();
        scene.views = crate::ViewLayout::Columns;
        assert_ne!(base, digest(&scene), "views layout");
        let mut scene = sample();
        scene.views = crate::ViewLayout::Stereo { separation: 0.064 };
        assert_ne!(base, digest(&scene), "stereo separation");
        let mut scene = sample();
        scene.views = crate::ViewLayout::Stereo { separation: 0.032 };
        assert_ne!(
            digest(&sample_with_views(crate::ViewLayout::Stereo {
                separation: 0.064
            })),
            digest(&scene),
            "stereo separation value"
        );
    }

    fn sample_with_views(views: crate::ViewLayout) -> Scene {
        let mut scene = sample();
        scene.views = views;
        scene
    }

    #[test]
    fn table_order_does_not_change_the_digest() {
        let build = |reverse: bool| {
            let mut scene = Scene::new(".", Arc::new(Empty));
            let mut entries = vec![
                SoundEntry::new("first", "assets/a.wav"),
                SoundEntry::new("second", "assets/b.wav"),
            ];
            if reverse {
                entries.reverse();
            }
            for entry in entries {
                Arc::make_mut(&mut scene.sounds).push(entry);
            }
            scene
        };
        assert_eq!(digest(&build(false)), digest(&build(true)));
    }
}
