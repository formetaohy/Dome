use crate::assets::Assets;
use dome_math::Vec3;
use dome_physics::{ALL_LAYERS, Collider, CollisionFilter, DEFAULT_ROLLING_FRICTION, Shape};
use dome_scene::MeshId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeKind {
    Sphere,
    Cuboid,
    Capsule,
    Mesh,
}

impl ShapeKind {
    pub const ALL: [Self; 4] = [Self::Sphere, Self::Cuboid, Self::Capsule, Self::Mesh];
    pub const NAMES: &'static [&'static str] = &Self::names();

    const fn names() -> [&'static str; 4] {
        let all = Self::ALL;
        let mut names = [""; 4];
        let mut index = 0;
        while index < 4 {
            names[index] = all[index].name();
            index += 1;
        }
        names
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Sphere => "sphere",
            Self::Cuboid => "cuboid",
            Self::Capsule => "capsule",
            Self::Mesh => "mesh",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|held| held.name() == name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ColliderRef {
    pub shape: ShapeKind,
    pub mesh: Option<MeshId>,
    pub radius: f32,
    pub half_extents: Vec3,
    pub half_height: f32,
    pub center: Vec3,
    pub friction: f32,
    pub rolling_friction: f32,
    pub restitution: f32,
    pub sensor: bool,
    pub layer: u16,
    pub mask: u16,
}

impl ColliderRef {
    pub fn new() -> Self {
        Self {
            shape: ShapeKind::Cuboid,
            mesh: None,
            radius: 0.5,
            half_extents: Vec3::splat(0.5),
            half_height: 0.5,
            center: Vec3::ZERO,
            friction: 0.5,
            rolling_friction: DEFAULT_ROLLING_FRICTION,
            restitution: 0.0,
            sensor: false,
            layer: CollisionFilter::DEFAULT.layer(),
            mask: ALL_LAYERS,
        }
    }

    pub fn collider(&self, assets: &dyn Assets) -> Collider {
        let shape = match self.shape {
            ShapeKind::Sphere => Shape::sphere(self.radius),
            ShapeKind::Cuboid => Shape::cuboid(self.half_extents),
            ShapeKind::Capsule => Shape::capsule(self.radius, self.half_height),
            ShapeKind::Mesh => {
                let mesh = self
                    .mesh
                    .as_ref()
                    .unwrap_or_else(|| panic!("a mesh collider names no mesh"));
                Shape::mesh(assets.mesh_shape(mesh.as_str()))
            }
        };
        let mut collider = Collider::new(shape);
        collider.set_center(self.center);
        collider.set_friction(self.friction);
        collider.set_rolling_friction(self.rolling_friction);
        collider.set_restitution(self.restitution);
        collider.set_sensor(self.sensor);
        collider.set_filter(CollisionFilter::new(self.layer, self.mask));
        collider
    }

    pub(crate) fn observe(collider: &Collider) -> Self {
        let mut held = Self::new();
        held.shape = match collider.shape() {
            Shape::Sphere { .. } => ShapeKind::Sphere,
            Shape::Cuboid { .. } => ShapeKind::Cuboid,
            Shape::Capsule { .. } => ShapeKind::Capsule,
            Shape::Mesh { .. } => ShapeKind::Mesh,
        };
        held.mesh = None;
        match collider.shape() {
            Shape::Sphere { radius } => held.radius = radius,
            Shape::Cuboid { half_extents } => held.half_extents = half_extents,
            Shape::Capsule {
                radius,
                half_height,
            } => {
                held.radius = radius;
                held.half_height = half_height;
            }
            Shape::Mesh { .. } => {}
        }
        held.center = collider.center();
        held.friction = collider.friction();
        held.rolling_friction = collider.rolling_friction();
        held.restitution = collider.restitution();
        held.sensor = collider.is_sensor();
        held.layer = collider.filter().layer();
        held.mask = collider.filter().mask();
        held
    }
}

impl Default for ColliderRef {
    fn default() -> Self {
        Self::new()
    }
}
