use crate::registry::Registry;
use crate::runtime::edit::set_runtime_property;
use dome_ecs::World;
use dome_scene::{
    FieldMetadata, FieldRange, FieldType, LengthRange, ObjectFields, ObjectSpec, ReferenceKind,
    Value,
};
use dome_toml::Toml;
use std::path::Path;

pub(crate) const FORMAT: &str = "dome_writes";
const NODE_REFERENCE: &[ReferenceKind] = &[ReferenceKind::Node];
pub(crate) static ROOT_META: [FieldMetadata<'static>; 2] = [
    FieldMetadata {
        name: "format",
        kind: FieldType::Text,
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "writes",
        kind: FieldType::Objects(LengthRange::any()),
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
];
pub(crate) static WRITE_META: [FieldMetadata<'static>; 4] = [
    FieldMetadata {
        name: "frame",
        kind: FieldType::Whole,
        range: Some(FieldRange::non_negative()),
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "node",
        kind: FieldType::Text,
        range: None,
        domain: None,
        references: NODE_REFERENCE,
        allow_empty: false,
    },
    FieldMetadata {
        name: "path",
        kind: FieldType::Text,
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "value",
        kind: FieldType::Value,
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
];
pub(crate) const ROOT_FIELDS: &[&str] = &[ROOT_META[0].name, ROOT_META[1].name];
pub(crate) const WRITE_FIELDS: &[&str] = &[
    WRITE_META[0].name,
    WRITE_META[1].name,
    WRITE_META[2].name,
    WRITE_META[3].name,
];

fn empty_object() -> Toml {
    Toml::object(std::iter::empty::<(&str, Toml)>())
}

static ROOT_SPEC: ObjectSpec = ObjectSpec {
    fields: &ROOT_META,
    required: ROOT_FIELDS,
    defaults: empty_object,
    domains: &[],
    format: Some(FORMAT),
    one_of: &[],
    objects: &[],
    scene_section: None,
};

pub(crate) fn root_spec() -> &'static ObjectSpec {
    &ROOT_SPEC
}

pub(crate) fn root_format() -> &'static str {
    ROOT_SPEC
        .format
        .expect("the writes root spec declares its format")
}

static WRITE_SPEC: ObjectSpec = ObjectSpec {
    fields: &WRITE_META,
    required: WRITE_FIELDS,
    defaults: empty_object,
    domains: &[],
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

struct Write {
    frame: u64,
    node: String,
    path: String,
    value: Value,
}

pub struct WriteScript {
    what: String,
    writes: Vec<Write>,
    applied: usize,
}

impl WriteScript {
    pub fn parse(text: &str, what: impl Into<String>) -> Result<Self, String> {
        let what = what.into();
        let document = Toml::parse(text, &what)?;
        let mut document = ObjectFields::of(&ROOT_SPEC, document, &what)?;
        let format = document
            .take("format")?
            .string_value(&format!("the format of {what}"))?;
        let expected = root_format();
        if format != expected {
            return Err(format!("{what} holds the format {format}, not {expected}"));
        }
        let items = document
            .take("writes")?
            .array_items(&format!("the writes of {what}"))?;
        let mut writes: Vec<Write> = Vec::with_capacity(items.len());
        for (index, item) in items.into_iter().enumerate() {
            let held = format!("write {index} of {what}");
            let mut fields = ObjectFields::of(&WRITE_SPEC, item, &held)?;
            let frame = fields
                .take("frame")?
                .u64_value(&format!("the frame of {held}"))?;
            let node = dome_scene::parse_reference_field(
                &WRITE_META,
                "node",
                fields.take("node")?,
                &format!("the node of {held}"),
            )?;
            let path = fields
                .take("path")?
                .string_value(&format!("the path of {held}"))?;
            if path.is_empty() {
                return Err(format!("{held} names no path"));
            }
            let value = Value::parse(fields.take("value")?, &format!("the value of {held}"))?;
            fields.done()?;
            if let Some(previous) = writes.last()
                && frame < previous.frame
            {
                return Err(format!(
                    "{held} writes frame {frame} after frame {}",
                    previous.frame,
                ));
            }
            writes.push(Write {
                frame,
                node,
                path,
                value,
            });
        }
        document.done()?;
        Ok(Self {
            what,
            writes,
            applied: 0,
        })
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|error| {
            format!(
                "the write manifest {} reads no text: {error}",
                path.display()
            )
        })?;
        Self::parse(&text, format!("the write manifest {}", path.display()))
    }

    pub fn pending_frame(&self) -> Option<u64> {
        self.writes.get(self.applied).map(|write| write.frame)
    }

    pub fn last_frame(&self) -> Option<u64> {
        self.writes.last().map(|write| write.frame)
    }

    pub fn apply(
        &mut self,
        world: &mut World,
        registry: &Registry,
        frame: u64,
    ) -> Result<(), String> {
        while let Some(write) = self.writes.get(self.applied) {
            if write.frame > frame {
                break;
            }
            if write.frame < frame {
                return Err(format!(
                    "{} schedules {} at frame {}, which arrives at frame {frame}",
                    self.what, write.node, write.frame,
                ));
            }
            set_runtime_property(world, registry, &write.node, &write.path, &write.value).map_err(
                |error| {
                    format!(
                        "{} writes {}.{} at frame {frame}: {error}",
                        self.what, write.node, write.path,
                    )
                },
            )?;
            self.applied += 1;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SceneNode;
    use crate::observe_runtime;
    use dome_animation::{
        AnimationGraph, AnimationMachine, Clip, ClipSource, Interpolation, ParameterDesc, Property,
        StateDesc, Track,
    };
    use dome_ecs::LocalTransform;
    use dome_math::{Transform, Vec3};
    use dome_physics::{BodyKind, RigidBody};
    use dome_render::{Camera, PointLight};
    use std::sync::Arc;

    fn actor_graph(target: dome_ecs::Entity) -> Arc<AnimationGraph> {
        let track = Track::new(
            "actor",
            Property::Translation,
            Interpolation::Linear,
            vec![0.0, 1.0],
            vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        )
        .expect("a translation track holds two keys");
        let source = Arc::new(ClipSource::new(
            "clip",
            Arc::new(Clip::new(vec![track])),
            Arc::from([target]),
        ));
        Arc::new(AnimationGraph::new(
            "graph",
            vec![
                ParameterDesc {
                    name: String::from("speed"),
                    default: dome_animation::Parameter::Number(0.0),
                },
                ParameterDesc {
                    name: String::from("enabled"),
                    default: dome_animation::Parameter::Boolean(false),
                },
            ],
            vec![StateDesc {
                id: String::from("idle"),
                source,
                speed: 1.0,
                looped: true,
            }],
            Vec::new(),
            0,
        ))
    }

    fn fixture() -> World {
        let mut world = World::new();
        let cube = world.spawn();
        world.insert(
            cube,
            SceneNode {
                id: String::from("cube"),
            },
        );
        world.insert(cube, LocalTransform(Transform::IDENTITY));
        world.insert(cube, Camera::new(1.0, 0.1, 100.0));
        world.insert(cube, PointLight::new(Vec3::ONE, 1.0, 10.0));
        world.insert(cube, RigidBody::new(BodyKind::Dynamic));
        let actor = world.spawn();
        world.insert(
            actor,
            SceneNode {
                id: String::from("actor"),
            },
        );
        world.insert(actor, LocalTransform(Transform::IDENTITY));
        world.insert(actor, AnimationMachine::new(actor_graph(actor), true, 0.2));
        world
    }

    fn node_field(nodes: &[(String, Toml)], id: &str) -> Vec<(String, Toml)> {
        nodes
            .iter()
            .find(|(name, _)| name == id)
            .unwrap_or_else(|| panic!("the observation holds {id}"))
            .1
            .clone()
            .object_fields("a node")
            .unwrap()
    }

    fn field(fields: &[(String, Toml)], key: &str) -> Toml {
        fields
            .iter()
            .find(|(name, _)| name == key)
            .unwrap_or_else(|| panic!("the node holds {key}"))
            .1
            .clone()
    }

    #[test]
    fn a_write_script_drives_each_scheduled_frame() {
        let script = "\
format = \"dome_writes\"
[[writes]]
frame = 0
node = \"cube\"
path = \"transform.translation\"
value = [1.0, 2.0, 3.0]
[[writes]]
frame = 3
node = \"cube\"
path = \"camera.vertical_fov\"
value = 45.0
[[writes]]
frame = 3
node = \"cube\"
path = \"point_light.intensity\"
value = 5.0
[[writes]]
frame = 4
node = \"cube\"
path = \"body.linear_velocity.y\"
value = 2.0
[[writes]]
frame = 5
node = \"actor\"
path = \"animation.parameter.speed\"
value = 2.0
[[writes]]
frame = 6
node = \"actor\"
path = \"animation.playing\"
value = false
";
        let registry = Registry::default();
        let mut world = fixture();
        let mut held = WriteScript::parse(script, "the script").unwrap();
        assert_eq!(held.pending_frame(), Some(0));
        assert_eq!(held.last_frame(), Some(6));
        for frame in 0..=6 {
            held.apply(&mut world, &registry, frame).unwrap();
        }
        assert_eq!(held.pending_frame(), None);
        let observed = observe_runtime(&world, &registry);
        let nodes = observed
            .array_items("the nodes")
            .unwrap()
            .into_iter()
            .map(|node| {
                let fields = node.object_fields("a node").unwrap();
                let id = field(&fields, "id").string_value("id").unwrap();
                (id, Toml::object(fields))
            })
            .collect::<Vec<_>>();
        let cube = node_field(&nodes, "cube");
        let transform = field(&cube, "transform")
            .object_fields("transform")
            .unwrap();
        let translation = field(&transform, "translation")
            .array_items("translation")
            .unwrap()
            .into_iter()
            .map(|item| item.f32_value("translation").unwrap())
            .collect::<Vec<_>>();
        assert_eq!(translation, vec![1.0, 2.0, 3.0]);
        let camera = field(&cube, "camera").object_fields("camera").unwrap();
        assert_eq!(
            field(&camera, "vertical_fov").f32_value("fov").unwrap(),
            45.0
        );
        let light = field(&cube, "point_light")
            .object_fields("point light")
            .unwrap();
        assert_eq!(
            field(&light, "intensity").f32_value("intensity").unwrap(),
            5.0
        );
        let body = field(&cube, "body").object_fields("body").unwrap();
        let velocity = field(&body, "linear_velocity")
            .array_items("velocity")
            .unwrap()
            .into_iter()
            .map(|item| item.f32_value("velocity").unwrap())
            .collect::<Vec<_>>();
        assert_eq!(velocity, vec![0.0, 2.0, 0.0]);
        let actor = node_field(&nodes, "actor");
        let animation = field(&actor, "animation")
            .object_fields("animation")
            .unwrap();
        let parameters = field(&animation, "parameters")
            .object_fields("parameters")
            .unwrap();
        assert_eq!(field(&parameters, "speed").f32_value("speed").unwrap(), 2.0);
        assert!(
            !field(&animation, "playing")
                .boolean_value("playing")
                .unwrap()
        );
    }

    #[test]
    fn a_write_script_rejects_misordered_and_missed_frames() {
        let misordered = "\
format = \"dome_writes\"
[[writes]]
frame = 3
node = \"cube\"
path = \"camera.near\"
value = 0.2
[[writes]]
frame = 2
node = \"cube\"
path = \"camera.near\"
value = 0.3
";
        assert!(WriteScript::parse(misordered, "the script").is_err());
        let script = "\
format = \"dome_writes\"
[[writes]]
frame = 2
node = \"cube\"
path = \"camera.near\"
value = 0.2
";
        let registry = Registry::default();
        let mut world = fixture();
        let mut held = WriteScript::parse(script, "the script").unwrap();
        held.apply(&mut world, &registry, 0).unwrap();
        held.apply(&mut world, &registry, 1).unwrap();
        let error = held.apply(&mut world, &registry, 3).unwrap_err();
        assert!(error.contains("frame 2"), "{error}");
    }

    #[test]
    fn a_failed_write_names_its_frame_node_and_path() {
        let script = "\
format = \"dome_writes\"
[[writes]]
frame = 0
node = \"cube\"
path = \"camera.near\"
value = 0.000005
";
        let registry = Registry::default();
        let mut world = fixture();
        let mut held = WriteScript::parse(script, "the script").unwrap();
        let error = held.apply(&mut world, &registry, 0).unwrap_err();
        assert!(error.contains("frame 0"), "{error}");
        assert!(error.contains("cube.camera.near"), "{error}");
    }

    #[test]
    fn read_only_runtime_fields_read_but_reject_writes() {
        let registry = Registry::default();
        let mut world = fixture();
        let hero = world.spawn();
        world.insert(
            hero,
            SceneNode {
                id: String::from("hero"),
            },
        );
        world.insert(hero, LocalTransform(Transform::IDENTITY));
        world.insert(hero, dome_physics::Character::default());
        assert_eq!(
            crate::read_runtime_property(&world, &registry, "hero", "character.grounded"),
            Some(Value::Bool(false))
        );
        assert_eq!(
            crate::read_runtime_property(&world, &registry, "hero", "character.ground_normal"),
            Some(Value::Vector(Vec3::ZERO))
        );
        for path in ["character.grounded", "character.ground_normal.x"] {
            let value = if path.ends_with("grounded") {
                Value::Bool(true)
            } else {
                Value::Number(1.0)
            };
            let error = crate::set_runtime_property(&mut world, &registry, "hero", path, &value)
                .expect_err("a read-only runtime field rejects writes");
            assert!(error.contains("read-only"), "{error}");
            assert!(error.contains(path), "{error}");
        }
        crate::set_runtime_property(
            &mut world,
            &registry,
            "hero",
            "character.velocity",
            &Value::Vector(Vec3::new(1.0, 2.0, 3.0)),
        )
        .expect("a writable runtime field writes");
        assert_eq!(
            crate::read_runtime_property(&world, &registry, "hero", "character.velocity"),
            Some(Value::Vector(Vec3::new(1.0, 2.0, 3.0)))
        );
    }

    #[test]
    fn runtime_writes_validate_metadata_types_ranges_and_enums() {
        let registry = Registry::default();
        let mut world = fixture();
        let before = crate::read_runtime_property(&world, &registry, "cube", "camera.vertical_fov");
        let error = crate::set_runtime_property(
            &mut world,
            &registry,
            "cube",
            "camera.vertical_fov",
            &Value::Bool(true),
        )
        .expect_err("a boolean fits no number field");
        assert!(error.contains("camera.vertical_fov"), "{error}");
        let error = crate::set_runtime_property(
            &mut world,
            &registry,
            "cube",
            "camera.vertical_fov",
            &Value::Number(200.0),
        )
        .expect_err("the range rejects an outlying field value");
        assert!(error.contains("vertical_fov"), "{error}");
        let error = crate::set_runtime_property(
            &mut world,
            &registry,
            "cube",
            "camera.vertical_fov.x",
            &Value::Number(45.0),
        )
        .expect_err("a scalar field holds no axis");
        assert!(error.contains("vertical_fov.x"), "{error}");
        assert_eq!(
            crate::read_runtime_property(&world, &registry, "cube", "camera.vertical_fov"),
            before,
        );
        let error = crate::set_runtime_property(
            &mut world,
            &registry,
            "cube",
            "body.linear_velocity",
            &Value::Number(1.0),
        )
        .expect_err("a vector field reads no scalar without an axis");
        assert!(error.contains("linear_velocity"), "{error}");
        crate::set_runtime_property(
            &mut world,
            &registry,
            "cube",
            "body.linear_velocity.y",
            &Value::Number(3.0),
        )
        .expect("an axis writes one vector coordinate");
        assert_eq!(
            crate::read_runtime_property(&world, &registry, "cube", "body.linear_velocity"),
            Some(Value::Vector(Vec3::new(0.0, 3.0, 0.0))),
        );
        let filter = world.spawn();
        world.insert(
            filter,
            SceneNode {
                id: String::from("filter"),
            },
        );
        world.insert(filter, LocalTransform(Transform::IDENTITY));
        world.insert(
            filter,
            dome_audio::AudioFilter::new(true, dome_audio::FilterKind::LowPass, 1000.0, 0.7, 0.0),
        );
        let error = crate::set_runtime_property(
            &mut world,
            &registry,
            "filter",
            "audio_filter.kind",
            &Value::Text(String::from("comb")),
        )
        .expect_err("the enum domain rejects an unknown name");
        assert!(error.contains("audio_filter_kind"), "{error}");
        crate::set_runtime_property(
            &mut world,
            &registry,
            "filter",
            "audio_filter.kind",
            &Value::Text(String::from("high_pass")),
        )
        .expect("a declared enum name writes");
        assert_eq!(
            crate::read_runtime_property(&world, &registry, "filter", "audio_filter.kind"),
            Some(Value::Text(String::from("high_pass"))),
        );
    }

    #[test]
    fn a_write_manifest_rejects_unknown_documents() {
        let unknown_format = "format = \"other\"\nwrites = []\n";
        assert!(WriteScript::parse(unknown_format, "the script").is_err());
        let extra = "format = \"dome_writes\"\nwrites = []\nextra = 1\n";
        assert!(WriteScript::parse(extra, "the script").is_err());
        let missing = "format = \"dome_writes\"\n";
        assert!(WriteScript::parse(missing, "the script").is_err());
    }

    #[test]
    fn a_write_manifest_reads_the_write_schema_metadata() {
        let script = |item: &str| format!("format = \"dome_writes\"\n[[writes]]\n{item}\n");
        for (item, expected) in [
            (
                "frame = -1\nnode = \"cube\"\npath = \"camera.near\"\nvalue = 0.2\n",
                "frame",
            ),
            (
                "frame = 0.5\nnode = \"cube\"\npath = \"camera.near\"\nvalue = 0.2\n",
                "frame",
            ),
            (
                "frame = 0\nnode = \"bad id\"\npath = \"camera.near\"\nvalue = 0.2\n",
                "node",
            ),
            (
                "frame = 0\nnode = \"\"\npath = \"camera.near\"\nvalue = 0.2\n",
                "node",
            ),
            (
                "frame = 0\nnode = \"cube\"\npath = 1\nvalue = 0.2\n",
                "path",
            ),
            (
                "frame = 0\nnode = \"cube\"\npath = \"camera.near\"\nvalue = [1.0, 2.0]\n",
                "value",
            ),
        ] {
            let error = match WriteScript::parse(&script(item), "the script") {
                Ok(_) => panic!("the write schema rejects the field {expected}"),
                Err(error) => error,
            };
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn runtime_writes_validate_union_parameter_values() {
        let registry = Registry::default();
        let mut world = fixture();
        for value in [Value::Text(String::from("fast")), Value::Vector(Vec3::ONE)] {
            let error = crate::set_runtime_property(
                &mut world,
                &registry,
                "actor",
                "animation.parameter.speed",
                &value,
            )
            .expect_err("an animation parameter reads a number or a boolean");
            assert!(error.contains("number or boolean"), "{error}");
            assert!(error.contains("parameter.speed"), "{error}");
        }
        crate::set_runtime_property(
            &mut world,
            &registry,
            "actor",
            "animation.parameter.speed",
            &Value::Number(2.0),
        )
        .expect("a number animation parameter writes");
        crate::set_runtime_property(
            &mut world,
            &registry,
            "actor",
            "animation.parameter.enabled",
            &Value::Bool(true),
        )
        .expect("a boolean animation parameter writes");
    }
}
