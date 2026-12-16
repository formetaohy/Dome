use crate::AnimationMachine;
use dome_ecs::{StateHasher, World};

pub fn feed_state(world: &World, state: &mut StateHasher) {
    let Some(column) = world.column::<AnimationMachine>() else {
        return;
    };
    let mut entries = column.iter().collect::<Vec<_>>();
    entries.sort_unstable_by_key(|(entity, _)| *entity);
    for (entity, machine) in entries {
        state.feed_entity(entity);
        machine.feed(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AnimationGraph, Clip, ClipSource, Interpolation, Parameter, ParameterDesc, Property,
        StateDesc, Track,
    };
    use dome_ecs::World;
    use std::sync::Arc;

    fn digest(world: &World) -> u64 {
        let mut state = StateHasher::new();
        feed_state(world, &mut state);
        state.finish()
    }

    fn fixture() -> (World, AnimationMachine) {
        let mut world = World::new();
        let target = world.spawn();
        let track = Track::new(
            "node",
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
        let graph = Arc::new(AnimationGraph::new(
            "graph",
            vec![ParameterDesc {
                name: String::from("speed"),
                default: Parameter::Number(0.0),
            }],
            vec![StateDesc {
                id: String::from("idle"),
                source,
                speed: 1.0,
                looped: true,
            }],
            Vec::new(),
            0,
        ));
        (world, AnimationMachine::new(graph, true, 0.2))
    }

    #[test]
    fn animation_machine_state_reaches_the_digest() {
        let (mut world, machine) = fixture();
        let entity = world.spawn();
        world.insert(entity, machine.clone());
        let rest = digest(&world);
        let mut advanced = machine.clone();
        assert!(advanced.advance(0.25));
        world.insert(entity, advanced);
        let moving = digest(&world);
        assert_ne!(rest, moving);
        let mut configured = machine.clone();
        configured
            .set_parameter("speed", Parameter::Number(2.0))
            .expect("the graph holds the speed parameter");
        world.insert(entity, configured);
        let tuned = digest(&world);
        assert_ne!(moving, tuned);
        let mut paused = machine.clone();
        paused.set_playing(false);
        world.insert(entity, paused);
        assert_ne!(tuned, digest(&world));
    }
}
