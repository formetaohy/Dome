use crate::assets::Assets;
use crate::component::{SceneComponent, component_access};
use dome_audio::AudioSource as Playing;
use dome_ecs::{Entity, World};
use dome_scene::Scene;
use dome_scene::SceneValue;
use dome_scene::field::{Axis, no_axis, number};
use dome_scene::{AudioBusId, SoundId};
use dome_scene::{
    ComponentField, ComponentSpec, FieldDefault, FieldRange, ObjectFields, Reach, ReferenceKind,
    RuntimeField,
};
use dome_scene::{Effect, Value};
use dome_toml::Toml;

static RUNTIME_FIELDS: &[RuntimeField] = &[
    RuntimeField::writable_boolean("playing"),
    RuntimeField::writable_number("gain", FieldRange::non_negative()),
];
static OBSERVED_FIELDS: &[&str] = &["sound", "bus", "playing", "gain"];

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "audio_source",
    required: false,
    objects: &[],
    domains: &[],
    fields: &[
        ComponentField::required("sound")
            .text()
            .reference(ReferenceKind::Sound),
        ComponentField::default("bus", FieldDefault::Text(""))
            .text()
            .reference(ReferenceKind::AudioBus)
            .allow_empty(),
        ComponentField::required("gain").number(FieldRange::non_negative()),
        ComponentField::required("looping").boolean(),
        ComponentField::required("spatial").boolean(),
        ComponentField::required("min_distance").number(FieldRange::positive()),
        ComponentField::required("max_distance").number(FieldRange::positive()),
        ComponentField::required("pitch").number(FieldRange::positive()),
        ComponentField::default("priority", FieldDefault::Whole(0))
            .whole(FieldRange::between(0.0, 100.0)),
        ComponentField::required("autoplay").boolean(),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_derived: &[],
    observed_conditions: &[],
    reach: Reach::None,
};

#[derive(Clone, Debug, PartialEq)]
pub struct AudioSourceRef {
    pub sound: SoundId,
    pub bus: Option<AudioBusId>,
    pub gain: f32,
    pub looping: bool,
    pub spatial: bool,
    pub min_distance: f32,
    pub max_distance: f32,
    pub pitch: f32,
    pub priority: u8,
    pub autoplay: bool,
    pub playing: bool,
}

impl AudioSourceRef {
    pub fn new(sound: SoundId) -> Self {
        Self {
            sound,
            bus: None,
            gain: 1.0,
            looping: false,
            spatial: true,
            min_distance: 1.0,
            max_distance: 50.0,
            pitch: 1.0,
            priority: 0,
            autoplay: true,
            playing: false,
        }
    }
}

component_access!(
    AudioSourceRef;
    "sound": |held: &AudioSourceRef| Some(Value::Text(String::from(held.sound.as_str()))) => Some(|held: &mut AudioSourceRef, axis, value| {
        held.sound = SoundId::write(&held.sound, axis, value, "the sound of the audio source")?;
        Ok(Effect::Structure)
    }),
    "bus": |held: &AudioSourceRef| Some(Value::Text(held.bus.as_ref().map_or(String::new(), |bus| bus.as_str().to_owned()))) => Some(|held: &mut AudioSourceRef, axis, value| {
        no_axis(axis, "the audio source bus")?;
        let id = value.text()?;
        held.bus = if id.is_empty() {
            None
        } else {
            if !dome_scene::valid_id(id) {
                return Err(format!("the audio source bus holds the id {id}"));
            }
            Some(AudioBusId::new(id))
        };
        Ok(Effect::Structure)
    }),
    "gain": |held: &AudioSourceRef| Some(Value::Number(held.gain)) => Some(|held: &mut AudioSourceRef, axis, value| {
        no_axis(axis, "the audio source gain")?;
        held.gain = number(value, "the audio source gain")?;
        Ok(Effect::Value)
    }),
    "looping": |held: &AudioSourceRef| Some(Value::Bool(held.looping)) => Some(|held: &mut AudioSourceRef, axis, value| {
        no_axis(axis, "the audio source looping")?;
        held.looping = value.boolean()?;
        Ok(Effect::Value)
    }),
    "spatial": |held: &AudioSourceRef| Some(Value::Bool(held.spatial)) => Some(|held: &mut AudioSourceRef, axis, value| {
        no_axis(axis, "the audio source spatial")?;
        held.spatial = value.boolean()?;
        Ok(Effect::Value)
    }),
    "min_distance": |held: &AudioSourceRef| Some(Value::Number(held.min_distance)) => Some(|held: &mut AudioSourceRef, axis, value| {
        no_axis(axis, "the audio source minimum distance")?;
        let distance = number(value, "the audio source minimum distance")?;
        if distance >= held.max_distance {
            return Err(format!("the audio source holds the minimum distance {distance}"));
        }
        held.min_distance = distance;
        Ok(Effect::Value)
    }),
    "max_distance": |held: &AudioSourceRef| Some(Value::Number(held.max_distance)) => Some(|held: &mut AudioSourceRef, axis, value| {
        no_axis(axis, "the audio source maximum distance")?;
        let distance = number(value, "the audio source maximum distance")?;
        if distance <= held.min_distance {
            return Err(format!("the audio source holds the maximum distance {distance}"));
        }
        held.max_distance = distance;
        Ok(Effect::Value)
    }),
    "pitch": |held: &AudioSourceRef| Some(Value::Number(held.pitch)) => Some(|held: &mut AudioSourceRef, axis, value| {
        no_axis(axis, "the audio source pitch")?;
        held.pitch = number(value, "the audio source pitch")?;
        Ok(Effect::Value)
    }),
    "priority": |held: &AudioSourceRef| Some(Value::Number(f32::from(held.priority))) => Some(|held: &mut AudioSourceRef, axis, value| {
        no_axis(axis, "the audio source priority")?;
        held.priority = SPEC.whole("priority", value, "the audio source")? as u8;
        Ok(Effect::Value)
    }),
    "autoplay": |held: &AudioSourceRef| Some(Value::Bool(held.autoplay)) => Some(|held: &mut AudioSourceRef, axis, value| {
        no_axis(axis, "the audio source autoplay")?;
        held.autoplay = value.boolean()?;
        Ok(Effect::Value)
    }),
    "playing": |held: &AudioSourceRef| Some(Value::Bool(held.playing)) => None,
);

impl SceneComponent for AudioSourceRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access.write_world().declare_component_write::<Playing>()
    }

    fn install(
        &self,
        _scene: &Scene,
        _node: &str,
        world: &mut World,
        entity: Entity,
        assets: &dyn Assets,
    ) {
        let sound = assets.sound(self.sound.as_str());
        let mut source = Playing::new(self.sound.as_str(), sound);
        source.set_bus(self.bus.as_ref().map_or("", |bus| bus.as_str()));
        source.set_gain(self.gain);
        source.set_looping(self.looping);
        source.set_spatial(self.spatial);
        source.set_distances(self.min_distance, self.max_distance);
        source.set_pitch(self.pitch);
        source.set_priority(self.priority);
        if self.autoplay {
            source.play();
        }
        world.insert(entity, source);
    }

    fn validate(&self, scene: &Scene, node: &str) -> Result<(), String> {
        let what = format!("the audio source of node {node}");
        self.sound.validate(scene, &what)?;
        if let Some(bus) = &self.bus {
            bus.validate(scene, &what)?;
        }
        if self.max_distance <= self.min_distance {
            return Err(format!(
                "the audio source of node {node} holds the maximum distance {}",
                self.max_distance,
            ));
        }
        Ok(())
    }

    fn create(scene: &Scene) -> Result<Self, String> {
        let sound = scene
            .sounds()
            .first()
            .ok_or_else(|| String::from("the scene holds no sound to play"))?;
        let mut source = Self::new(SoundId::new(sound.id.as_str()));
        source.bus = scene
            .asset_ids(ReferenceKind::AudioBus)
            .first()
            .map(|bus| AudioBusId::new(*bus));
        Ok(source)
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ObjectFields::of_component(&SPEC, value, what)?;
        let sound = SoundId::new(fields.take_reference("sound")?);
        let bus = fields.take_optional_reference("bus")?.map(AudioBusId::new);
        let gain = fields.take_number("gain")?;
        let looping = fields.take_bool("looping")?;
        let spatial = fields.take_bool("spatial")?;
        let min_distance = fields.take_number("min_distance")?;
        let max_distance = fields.take_number("max_distance")?;
        let pitch = fields.take_number("pitch")?;
        let priority = u8::try_from(fields.take_whole("priority")?)
            .expect("the audio source priority range fits a u8");
        let autoplay = fields.take_bool("autoplay")?;
        fields.done()?;
        Ok(Self {
            sound,
            bus,
            gain,
            looping,
            spatial,
            min_distance,
            max_distance,
            pitch,
            priority,
            autoplay,
            playing: false,
        })
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        world.get::<Playing>(entity).map(|source| Self {
            sound: SoundId::new(source.name()),
            bus: (!source.bus().is_empty()).then(|| AudioBusId::new(source.bus())),
            gain: source.gain(),
            looping: source.looping(),
            spatial: source.spatial(),
            min_distance: source.min_distance(),
            max_distance: source.max_distance(),
            pitch: source.pitch(),
            priority: source.priority(),
            autoplay: false,
            playing: source.is_playing(),
        })
    }

    fn remove(world: &mut World, entity: Entity) {
        world.remove::<Playing>(entity);
    }

    fn references(&self, kind: ReferenceKind, id: &str) -> bool {
        (kind == ReferenceKind::Sound && self.sound.as_str() == id)
            || (kind == ReferenceKind::AudioBus
                && self.bus.as_ref().is_some_and(|bus| bus.as_str() == id))
    }

    fn remap(&mut self, prefix: &str) {
        self.bus = self
            .bus
            .as_ref()
            .map(|bus| AudioBusId::new(format!("{prefix}{bus}")));
    }

    fn remap_runtime(&mut self, prefix: &str, nodes: &std::collections::BTreeSet<String>) {
        if let Some(bus) = &self.bus
            && nodes.contains(bus.as_str())
        {
            self.bus = Some(AudioBusId::new(format!("{prefix}{bus}")));
        }
    }

    fn refresh(
        &self,
        scene: &Scene,
        node: &str,
        world: &mut World,
        entity: Entity,
        assets: &dyn Assets,
    ) {
        let sound = assets.sound(self.sound.as_str());
        match world
            .get::<Playing>(entity)
            .filter(|held| held.name() == self.sound.as_str())
        {
            Some(held) => {
                let mut source = held.clone();
                source.set_source(sound);
                world.insert(entity, source);
            }
            None => self.install(scene, node, world, entity, assets),
        }
    }

    fn write_world(
        world: &mut World,
        entity: Entity,
        field: &str,
        axis: Option<Axis>,
        value: &Value,
    ) -> Result<(), String> {
        let mut source = world
            .get::<Playing>(entity)
            .cloned()
            .ok_or_else(|| format!("the runtime node {} holds no audio source", entity.index()))?;
        match field {
            "playing" => {
                no_axis(axis, "the audio source playing state")?;
                if value.boolean()? {
                    source.play();
                } else {
                    source.stop();
                }
            }
            "gain" => {
                no_axis(axis, "the audio source gain")?;
                source.set_gain(number(value, "the audio source gain")?);
            }
            _ => {
                return Err(format!(
                    "the runtime audio source holds no property {field}",
                ));
            }
        }
        world.insert(entity, source);
        Ok(())
    }
}
