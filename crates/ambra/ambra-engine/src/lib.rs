use ambra::{Hosts, Scripts, Trap, Type, Value};
use dome_app::{App, Exit, Time};
use dome_asset::Change;
use dome_ecs::{Entity, LocalTransform, Parent, World, children};
use dome_math::{Quat, Vec3};
use dome_schema::NodeMap;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

#[derive(Clone, Default)]
pub struct Faults {
    state: Rc<RefCell<State>>,
}

#[derive(Default)]
struct State {
    reported: Option<String>,
    first: Option<String>,
}

impl Faults {
    pub fn take(&self) -> Option<String> {
        self.state.borrow_mut().first.take()
    }

    fn clear_reported(&self) {
        self.state.borrow_mut().reported = None;
    }

    fn report(&self, root: &Path, outcome: Result<(), Trap>) {
        let Err(trap) = outcome else {
            return;
        };
        let message = format!("[ambra {}] {trap}", root.display());
        let mut state = self.state.borrow_mut();
        if state.first.is_none() {
            state.first = Some(message.clone());
        }
        if state.reported.as_deref() == Some(message.as_str()) {
            return;
        }
        eprintln!("{message}");
        state.reported = Some(message);
    }
}

pub fn validate(root: &Path) -> Result<(), String> {
    ambra::compile_folder(root, &hosts())
        .map(|_| ())
        .map_err(|error| format!("the ambra scripts of {} check: {error}", root.display()))
}

pub fn install(app: &mut App, root: &Path) -> Result<Faults, String> {
    let scripts = Rc::new(RefCell::new(load(root)?));
    let faults = Faults::default();
    let boot = Rc::clone(&scripts);
    let boot_faults = faults.clone();
    let boot_root = root.to_path_buf();
    app.add_startup(move |world: &mut World, _| {
        let outcome = boot.borrow_mut().boot(world);
        let failed = outcome.is_err();
        boot_faults.report(&boot_root, outcome);
        if failed {
            world.insert_resource(Exit);
        }
    });
    let update = Rc::clone(&scripts);
    let update_faults = faults.clone();
    let update_root = root.to_path_buf();
    app.add_system(move |world: &mut World| {
        update_faults.report(&update_root, update.borrow_mut().update(world));
    });
    let fixed = Rc::clone(&scripts);
    let fixed_faults = faults.clone();
    let fixed_root = root.to_path_buf();
    app.add_fixed(move |world: &mut World| {
        fixed_faults.report(&fixed_root, fixed.borrow_mut().fixed(world));
    });
    let reload = Rc::clone(&scripts);
    let reload_faults = faults.clone();
    let folder = root.to_path_buf();
    app.add_reload(move |world: &mut World, change: Change| {
        if !change.script {
            return;
        }
        match Scripts::load(&folder, hosts()) {
            Ok(mut fresh) => {
                ambra::reset(world);
                reload_faults.clear_reported();
                reload_faults.report(&folder, fresh.boot(world));
                *reload.borrow_mut() = fresh;
            }
            Err(error) => eprintln!(
                "the ambra scripts of {} keep the version they checked: {error}",
                folder.display(),
            ),
        }
    });
    Ok(faults)
}

fn load(root: &Path) -> Result<Scripts, String> {
    Scripts::load(root, hosts())
        .map_err(|error| format!("the ambra scripts of {} check: {error}", root.display()))
}

pub fn hosts() -> Hosts {
    let mut hosts = Hosts::new();
    hosts
        .function("log", &[Type::TEXT], Type::VOID, |arguments, _| {
            println!("[ambra] {}", arguments[0].text());
            Ok(Value::Unit)
        })
        .function("delta", &[], Type::FLOAT, |_, call| {
            Ok(Value::Float(seconds(call.world(), |time| time.delta())))
        })
        .function("elapsed", &[], Type::FLOAT, |_, call| {
            Ok(Value::Float(seconds(call.world(), |time| {
                time.elapsed().as_secs_f32()
            })))
        })
        .function("frame", &[], Type::INT, |_, call| {
            Ok(Value::Int(
                call.world()
                    .resource::<Time>()
                    .expect("the application keeps its time")
                    .frame() as i64,
            ))
        })
        .function("find", &[Type::TEXT], Type::ENTITY, |arguments, call| {
            let id = arguments[0].text();
            let entity = call
                .world()
                .resource::<NodeMap>()
                .and_then(|nodes| nodes.id(id))
                .ok_or_else(|| Trap::new(format!("the ambra script finds no scene node {id}")))?;
            Ok(Value::Entity(entity))
        })
        .function("alive", &[Type::ENTITY], Type::BOOL, |arguments, call| {
            Ok(Value::Bool(call.world().is_alive(arguments[0].entity())))
        })
        .function(
            "position",
            &[Type::ENTITY],
            Type::VECTOR,
            |arguments, call| {
                Ok(Value::Vector(
                    transform(call.world(), arguments[0].entity())?
                        .0
                        .translation,
                ))
            },
        )
        .function(
            "set_position",
            &[Type::ENTITY, Type::VECTOR],
            Type::VOID,
            |arguments, call| {
                let translation = arguments[1].vector();
                if !finite(translation) {
                    return Err(Trap::new(format!(
                        "the ambra script sets the position {translation:?}"
                    )));
                }
                call.edit::<LocalTransform>(arguments[0].entity(), |held| {
                    held.0.translation = translation;
                })
                .map(|()| Value::Unit)
            },
        )
        .function(
            "rotation",
            &[Type::ENTITY],
            Type::VECTOR,
            |arguments, call| {
                Ok(Value::Vector(dome_scene::field::euler(
                    transform(call.world(), arguments[0].entity())?.0.rotation,
                )))
            },
        )
        .function(
            "set_rotation",
            &[Type::ENTITY, Type::VECTOR],
            Type::VOID,
            |arguments, call| {
                let angles = arguments[1].vector();
                if !finite(angles) {
                    return Err(Trap::new(format!(
                        "the ambra script sets the rotation {angles:?}"
                    )));
                }
                call.edit::<LocalTransform>(arguments[0].entity(), |held| {
                    held.0.rotation = Quat::from_yaw_pitch_roll(
                        angles.x.to_radians(),
                        angles.y.to_radians(),
                        angles.z.to_radians(),
                    );
                })
                .map(|()| Value::Unit)
            },
        )
        .function("scale", &[Type::ENTITY], Type::VECTOR, |arguments, call| {
            Ok(Value::Vector(
                transform(call.world(), arguments[0].entity())?.0.scale,
            ))
        })
        .function(
            "set_scale",
            &[Type::ENTITY, Type::VECTOR],
            Type::VOID,
            |arguments, call| {
                let scale = arguments[1].vector();
                if !finite(scale) || scale.x == 0.0 || scale.y == 0.0 || scale.z == 0.0 {
                    return Err(Trap::new(format!(
                        "the ambra script sets the scale {scale:?}"
                    )));
                }
                call.edit::<LocalTransform>(arguments[0].entity(), |held| {
                    held.0.scale = scale;
                })
                .map(|()| Value::Unit)
            },
        )
        .function(
            "rotate_y",
            &[Type::ENTITY, Type::FLOAT],
            Type::VOID,
            |arguments, call| {
                let rotation = Quat::from_rotation_y(arguments[1].float() as f32);
                call.edit::<LocalTransform>(arguments[0].entity(), |held| {
                    held.0.rotation = rotation * held.0.rotation;
                })
                .map(|()| Value::Unit)
            },
        )
        .function(
            "parent",
            &[Type::ENTITY],
            Type::list(ambra::Kind::Entity),
            |arguments, call| {
                let parent = call.world().get::<Parent>(arguments[0].entity());
                Ok(Value::from_list(
                    parent
                        .map(|held| Value::Entity(held.entity()))
                        .into_iter()
                        .collect(),
                ))
            },
        )
        .function(
            "children",
            &[Type::ENTITY],
            Type::list(ambra::Kind::Entity),
            |arguments, call| {
                let held = children(call.world(), arguments[0].entity())
                    .iter()
                    .map(|child| Value::Entity(*child))
                    .collect();
                Ok(Value::from_list(held))
            },
        );
    hosts
}

fn transform(world: &World, entity: Entity) -> Result<&LocalTransform, Trap> {
    world.get::<LocalTransform>(entity).ok_or_else(|| {
        Trap::new(format!(
            "the ambra script reads the entity {} that holds no local transform",
            entity.index(),
        ))
    })
}

fn seconds(world: &World, span: impl FnOnce(&Time) -> f32) -> f64 {
    let time = world
        .resource::<Time>()
        .expect("the application keeps its time");
    f64::from(span(time))
}

fn finite(vector: Vec3) -> bool {
    vector.x.is_finite() && vector.y.is_finite() && vector.z.is_finite()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_scene::{Changed, Scene};
    use dome_schema::{Assets, Registry, SceneSync};
    use std::sync::Arc;

    struct NoAssets;

    impl Assets for NoAssets {
        fn mesh(&self, id: &str) -> dome_render::Mesh {
            panic!("the prefab scene holds no mesh {id}")
        }

        fn material(&self, id: &str) -> dome_render::Material {
            panic!("the prefab scene holds no material {id}")
        }

        fn skin(&self, id: &str, node: &str) -> dome_scene::SkinData {
            panic!("the prefab scene holds no skin {id} for {node}")
        }

        fn animation(
            &self,
            id: &str,
            _targets: &[dome_scene::NodeId],
        ) -> Arc<dome_animation::Clip> {
            panic!("the prefab scene holds no animation {id}")
        }
    }

    fn scene_world() -> (World, Entity) {
        let text = "format = \"dome_prefab\"\nimages = []\nmeshes = []\nmaterials = []\n[[nodes]]\nid = \"cube\"\ntransform = { translation = [1.0, 2.0, 3.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }\n";
        let scene = Arc::new(
            Scene::parse(text, ".", "the script scene", Arc::new(Registry::default()))
                .expect("the script scene parses"),
        );
        let mut world = World::new();
        let mut sync = SceneSync::new(Arc::new(Registry::default()));
        sync.sync(&scene, &mut world, &NoAssets, &Changed::none());
        let cube = sync.id("cube").expect("the cube node syncs");
        (world, cube)
    }

    fn temp_scripts(name: &str, source: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("dome-ambra-engine-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("the scripts folder opens");
        std::fs::write(root.join("main.ama"), source).expect("the script writes");
        root
    }

    #[test]
    fn the_starter_script_checks_against_the_engine_hosts() {
        ambra::compile("main.ama", dome_project::STARTER_SCRIPT, &hosts())
            .expect("the starter script checks");
    }

    #[test]
    fn scripts_drive_engine_transforms_and_scene_queries() {
        let root = temp_scripts(
            "run",
            "component Spinner {\n    speed: float = 1.0,\n}\n\nboot {\n    let cube = find(\"cube\");\n    add(cube, Spinner { speed: 2.0 });\n    set_position(cube, vec3(4.0, 5.0, 6.0));\n    set_scale(cube, vec3(2.0, 2.0, 2.0));\n    set_rotation(cube, vec3(0.0, 90.0, 0.0));\n}\n\nsystem turn(spin: read Spinner) {\n    let angles = rotation(self);\n    set_rotation(self, angles);\n    let scaled = scale(self);\n    set_scale(self, scaled);\n    rotate_y(self, spin.speed);\n    let where = position(self);\n    set_position(self, where + vec3(0.0, 1.0, 0.0));\n    let roots = parent(self);\n    let kids = children(self);\n    if length(roots) > 0 || length(kids) > 0 {\n        set_position(self, vec3(0.0, 0.0, 0.0));\n    }\n}\n\nschedule update {\n    turn,\n}\n",
        );
        let mut scripts = Scripts::load(&root, hosts()).expect("the script loads");
        let (mut world, cube) = scene_world();
        scripts.boot(&mut world).expect("the script boots");
        let booted = world
            .get::<LocalTransform>(cube)
            .expect("the cube transforms")
            .0;
        assert_eq!(booted.translation, Vec3::new(4.0, 5.0, 6.0));
        assert_eq!(booted.scale, Vec3::new(2.0, 2.0, 2.0));
        let before = booted.rotation;
        scripts.update(&mut world).expect("the script updates");
        let moved = world
            .get::<LocalTransform>(cube)
            .expect("the cube transforms")
            .0;
        assert_eq!(moved.translation, Vec3::new(4.0, 6.0, 6.0));
        assert_ne!(moved.rotation, before);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn validation_reports_broken_script_files() {
        let root = temp_scripts("validate", "component Bad_Name {\n    speed: float,\n}\n");
        let error = validate(&root).expect_err("the broken script fails validation");
        assert!(
            error.contains("PascalCase") || error.contains("snake_case"),
            "{error}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
