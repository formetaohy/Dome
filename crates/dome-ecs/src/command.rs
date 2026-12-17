use crate::access::Access;
use crate::component::Component;
use crate::entity::Entity;
use crate::hierarchy::{clear_parent, set_parent};
use crate::resource::Resource;
use crate::world::World;
use std::any::TypeId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeferredEntity(u32);

impl DeferredEntity {
    pub(crate) fn ordinal(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EntityRef {
    Entity(Entity),
    Deferred(DeferredEntity),
}

impl From<Entity> for EntityRef {
    fn from(entity: Entity) -> Self {
        Self::Entity(entity)
    }
}

impl From<DeferredEntity> for EntityRef {
    fn from(entity: DeferredEntity) -> Self {
        Self::Deferred(entity)
    }
}

pub struct EntityResolver<'a> {
    entities: &'a [Entity],
}

impl EntityResolver<'_> {
    pub fn resolve(&self, entity: EntityRef) -> Entity {
        match entity {
            EntityRef::Entity(entity) => entity,
            EntityRef::Deferred(token) => *self
                .entities
                .get(token.ordinal() as usize)
                .unwrap_or_else(|| {
                    panic!(
                        "the deferred entity {} spawns earlier in its buffer",
                        token.ordinal()
                    )
                }),
        }
    }
}

type Deferred = Box<dyn FnOnce(&mut World, &EntityResolver<'_>) + Send>;

enum Command {
    Spawn { token: DeferredEntity },
    Run(Deferred),
}

#[derive(Default)]
pub struct CommandBuffer {
    commands: Vec<Command>,
    spawns: u32,
}

impl CommandBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    pub fn len(&self) -> usize {
        self.commands.len()
    }

    pub fn spawn(&mut self) -> DeferredEntity {
        let token = DeferredEntity(self.spawns);
        self.spawns = self
            .spawns
            .checked_add(1)
            .expect("a command buffer reserves one deferred entity per spawn");
        self.commands.push(Command::Spawn { token });
        token
    }

    pub fn push(&mut self, run: impl FnOnce(&mut World, &EntityResolver<'_>) + Send + 'static) {
        self.commands.push(Command::Run(Box::new(run)));
    }

    pub fn apply(mut self, world: &mut World) -> Applied {
        let mut entities = Vec::with_capacity(self.spawns as usize);
        for command in self.commands.drain(..) {
            match command {
                Command::Spawn { token } => {
                    let entity = world.spawn();
                    assert_eq!(
                        token.ordinal() as usize,
                        entities.len(),
                        "a command buffer spawns its entities in token order",
                    );
                    entities.push(entity);
                }
                Command::Run(run) => {
                    let resolver = EntityResolver {
                        entities: &entities,
                    };
                    run(world, &resolver);
                }
            }
        }
        assert_eq!(
            self.spawns as usize,
            entities.len(),
            "a command buffer applies every spawn it recorded",
        );
        Applied { entities }
    }
}

pub struct Applied {
    entities: Vec<Entity>,
}

impl Applied {
    pub fn entity(&self, token: DeferredEntity) -> Option<Entity> {
        self.entities.get(token.ordinal() as usize).copied()
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }
}

impl std::fmt::Debug for CommandBuffer {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("CommandBuffer")
            .field("commands", &self.commands.len())
            .field("spawns", &self.spawns)
            .finish()
    }
}

pub struct Commands<'a> {
    buffer: &'a mut CommandBuffer,
    access: Access,
}

impl<'a> Commands<'a> {
    pub(crate) fn new(buffer: &'a mut CommandBuffer, access: Access) -> Self {
        Self { buffer, access }
    }

    fn require_write_world(&self) {
        assert!(
            self.access.allows_write_world(),
            "a parallel command buffer writes the world without declaring write_world",
        );
    }

    fn require_write_component<T: Component>(&self) {
        assert!(
            self.access.allows_write_component(TypeId::of::<T>()),
            "a parallel command buffer writes the component column {} without declaring it",
            std::any::type_name::<T>(),
        );
    }

    fn require_write_resource<T: Resource>(&self) {
        assert!(
            self.access.allows_write_resource(TypeId::of::<T>()),
            "a parallel command buffer writes the resource {} without declaring it",
            std::any::type_name::<T>(),
        );
    }

    pub fn spawn(&mut self) -> DeferredEntity {
        self.require_write_world();
        self.buffer.spawn()
    }

    pub fn despawn(&mut self, entity: impl Into<EntityRef>) {
        self.require_write_world();
        let entity = entity.into();
        self.buffer.push(move |world, resolver| {
            world.despawn(resolver.resolve(entity));
        });
    }

    pub fn insert<T: Component>(&mut self, entity: impl Into<EntityRef>, value: T) {
        self.require_write_world();
        self.require_write_component::<T>();
        let entity = entity.into();
        self.buffer.push(move |world, resolver| {
            world.insert(resolver.resolve(entity), value);
        });
    }

    pub fn remove<T: Component>(&mut self, entity: impl Into<EntityRef>) {
        self.require_write_world();
        self.require_write_component::<T>();
        let entity = entity.into();
        self.buffer.push(move |world, resolver| {
            world.remove::<T>(resolver.resolve(entity));
        });
    }

    pub fn ensure_column<T: Component>(&mut self) {
        self.require_write_component::<T>();
        self.buffer.push(move |world, _| {
            world.ensure_column::<T>();
        });
    }

    pub fn set_parent(&mut self, child: impl Into<EntityRef>, parent: impl Into<EntityRef>) {
        self.require_write_world();
        let child = child.into();
        let parent = parent.into();
        self.buffer.push(move |world, resolver| {
            set_parent(world, resolver.resolve(child), resolver.resolve(parent));
        });
    }

    pub fn clear_parent(&mut self, child: impl Into<EntityRef>) {
        self.require_write_world();
        let child = child.into();
        self.buffer.push(move |world, resolver| {
            clear_parent(world, resolver.resolve(child));
        });
    }

    pub fn insert_resource<T: Resource>(&mut self, value: T) {
        self.require_write_resource::<T>();
        self.buffer.push(move |world, _| {
            world.insert_resource(value);
        });
    }

    pub fn remove_resource<T: Resource>(&mut self) {
        self.require_write_resource::<T>();
        self.buffer.push(move |world, _| {
            world.remove_resource::<T>();
        });
    }

    pub fn run(
        &mut self,
        access: Access,
        run: impl FnOnce(&mut World, &EntityResolver<'_>) + Send + 'static,
    ) {
        self.require_write_world();
        assert!(
            access.allows_write_world(),
            "a parallel command declares write_world for its world command",
        );
        assert!(
            self.access.covers(&access),
            "a parallel command runs with access its system does not declare",
        );
        self.buffer.push(run);
    }
}
