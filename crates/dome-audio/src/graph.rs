use crate::bus::{AudioBus, AudioCompressor, AudioFilter, AudioReverb};
use dome_ecs::{Entity, State, StateHasher, WorldView};
use std::collections::VecDeque;
use std::sync::Arc;

pub(crate) const MAX_BUSES: usize = 32;
pub(crate) const BLOCK_FRAMES: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BusParams {
    pub(crate) gain_db: f32,
    pub(crate) mute: bool,
    pub(crate) send_db: f32,
    pub(crate) filter: AudioFilter,
    pub(crate) compressor: AudioCompressor,
    pub(crate) reverb: AudioReverb,
}

impl Default for BusParams {
    fn default() -> Self {
        Self {
            gain_db: 0.0,
            mute: false,
            send_db: 0.0,
            filter: AudioFilter::bypassed(),
            compressor: AudioCompressor::bypassed(),
            reverb: AudioReverb::bypassed(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BusNode {
    pub(crate) id: Arc<str>,
    parent: Option<usize>,
    send: Option<usize>,
}

impl BusNode {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn parent(&self) -> Option<usize> {
        self.parent
    }

    pub(crate) fn send(&self) -> Option<usize> {
        self.send
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Layout {
    buses: Vec<BusNode>,
    order: Vec<usize>,
    root: usize,
    synthetic: bool,
}

impl Layout {
    pub(crate) fn master() -> Self {
        Self {
            buses: vec![BusNode {
                id: Arc::from(""),
                parent: None,
                send: None,
            }],
            order: vec![0],
            root: 0,
            synthetic: true,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.buses.len()
    }

    pub(crate) fn buses(&self) -> &[BusNode] {
        &self.buses
    }

    pub(crate) fn order(&self) -> &[usize] {
        &self.order
    }

    pub(crate) fn root(&self) -> usize {
        self.root
    }

    pub(crate) fn synthetic(&self) -> bool {
        self.synthetic
    }

    pub(crate) fn index(&self, id: &str) -> Option<usize> {
        self.buses.iter().position(|bus| *bus.id == *id)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BusLink<'a> {
    pub id: &'a str,
    pub parent: Option<&'a str>,
    pub send: Option<&'a str>,
}

struct Topology {
    parents: Vec<Option<usize>>,
    sends: Vec<Option<usize>>,
    root: usize,
    order: Vec<usize>,
}

pub fn validate_buses(links: &[BusLink<'_>]) -> Result<(), String> {
    if links.is_empty() {
        return Ok(());
    }
    topology(links).map(|_| ())
}

pub(crate) fn compile(world: &WorldView) -> (Layout, Vec<Entity>) {
    let mut held = world
        .iter::<AudioBus>()
        .map(|(entity, bus)| (entity, bus.clone()))
        .collect::<Vec<_>>();
    if held.is_empty() {
        return (Layout::master(), Vec::new());
    }
    assert!(
        held.len() <= MAX_BUSES,
        "a scene holds {} audio buses where the mixer holds {MAX_BUSES}",
        held.len(),
    );
    held.sort_by(|left, right| left.1.id().cmp(right.1.id()));
    let links = held
        .iter()
        .map(|(_, bus)| BusLink {
            id: bus.id(),
            parent: bus.parent(),
            send: bus.send(),
        })
        .collect::<Vec<_>>();
    let layout = layout_of(&links).unwrap_or_else(|error| panic!("{error}"));
    let entities = held.iter().map(|(entity, _)| *entity).collect();
    (layout, entities)
}

fn layout_of(links: &[BusLink<'_>]) -> Result<Layout, String> {
    let topology = topology(links)?;
    let buses = links
        .iter()
        .enumerate()
        .map(|(index, link)| BusNode {
            id: Arc::from(link.id),
            parent: topology.parents[index],
            send: topology.sends[index],
        })
        .collect();
    Ok(Layout {
        buses,
        order: topology.order,
        root: topology.root,
        synthetic: false,
    })
}

pub(crate) fn params(
    world: &WorldView,
    layout: &Layout,
    entities: &[Entity],
    out: &mut Vec<BusParams>,
) {
    out.clear();
    if layout.synthetic() {
        out.push(BusParams::default());
        return;
    }
    assert_eq!(
        entities.len(),
        layout.len(),
        "the audio layout holds {} buses for {} entities",
        layout.len(),
        entities.len(),
    );
    let buses = world.column::<AudioBus>();
    let filters = world.column::<AudioFilter>();
    let compressors = world.column::<AudioCompressor>();
    let reverbs = world.column::<AudioReverb>();
    for entity in entities {
        let bus = buses
            .and_then(|column| column.get(*entity))
            .unwrap_or_else(|| {
                panic!(
                    "the audio layout names the bus of entity {}, which holds none",
                    entity.index(),
                )
            });
        out.push(BusParams {
            gain_db: bus.gain_db(),
            mute: bus.mute(),
            send_db: bus.send_db(),
            filter: filters
                .and_then(|column| column.get(*entity))
                .copied()
                .unwrap_or_else(AudioFilter::bypassed),
            compressor: compressors
                .and_then(|column| column.get(*entity))
                .copied()
                .unwrap_or_else(AudioCompressor::bypassed),
            reverb: reverbs
                .and_then(|column| column.get(*entity))
                .copied()
                .unwrap_or_else(AudioReverb::bypassed),
        });
    }
}

fn topology(links: &[BusLink<'_>]) -> Result<Topology, String> {
    if links.len() > MAX_BUSES {
        return Err(format!(
            "the audio buses hold {} buses where the mixer holds {MAX_BUSES}",
            links.len(),
        ));
    }
    let mut parents = Vec::with_capacity(links.len());
    let mut sends = Vec::with_capacity(links.len());
    for (index, link) in links.iter().enumerate() {
        if links[..index].iter().any(|held| held.id == link.id) {
            return Err(format!("the audio buses hold {} twice", link.id));
        }
        if link.id.is_empty() {
            return Err(String::from("an audio bus holds no name"));
        }
        parents.push(resolve(links, link.parent, "parent", link.id)?);
        sends.push(resolve(links, link.send, "send", link.id)?);
    }
    let roots = parents.iter().filter(|parent| parent.is_none()).count();
    if roots != 1 {
        return Err(format!(
            "the audio buses hold {roots} roots where one bus holds none",
        ));
    }
    let root = parents
        .iter()
        .position(Option::is_none)
        .expect("one audio bus holds no parent");
    let mut incoming = vec![0u32; links.len()];
    for (parent, send) in parents.iter().zip(&sends) {
        for target in [*parent, *send].into_iter().flatten() {
            incoming[target] += 1;
        }
    }
    let mut ready = incoming
        .iter()
        .enumerate()
        .filter(|(_, count)| **count == 0)
        .map(|(index, _)| index)
        .collect::<VecDeque<_>>();
    let mut order = Vec::with_capacity(links.len());
    while let Some(index) = ready.pop_front() {
        order.push(index);
        for target in [parents[index], sends[index]].into_iter().flatten() {
            incoming[target] -= 1;
            if incoming[target] == 0 {
                ready.push_back(target);
            }
        }
    }
    if order.len() != links.len() {
        return Err(String::from("the audio buses close a cycle"));
    }
    Ok(Topology {
        parents,
        sends,
        root,
        order,
    })
}

fn resolve(
    links: &[BusLink<'_>],
    name: Option<&str>,
    kind: &str,
    id: &str,
) -> Result<Option<usize>, String> {
    let Some(name) = name else {
        return Ok(None);
    };
    links
        .iter()
        .position(|link| link.id == name)
        .map(Some)
        .ok_or_else(|| format!("the audio bus {id} {kind}s to {name}, which it does not hold"))
}

impl State for BusParams {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_f32(self.gain_db);
        state.feed_bool(self.mute);
        state.feed_f32(self.send_db);
        self.filter.feed_state(state);
        self.compressor.feed_state(state);
        self.reverb.feed_state(state);
    }
}

impl State for BusNode {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_text(&self.id);
        self.parent.feed_state(state);
        self.send.feed_state(state);
    }
}

impl State for Layout {
    fn feed_state(&self, state: &mut StateHasher) {
        self.buses.feed_state(state);
        state.feed_u64(self.order.len() as u64);
        for held in &self.order {
            held.feed_state(state);
        }
        state.feed_u64(self.root as u64);
        state.feed_bool(self.synthetic);
    }
}

#[cfg(test)]
pub(crate) mod state_tests {
    use super::*;
    use crate::FilterKind;
    use dome_ecs::{State, StateHasher};

    pub(crate) fn sample_layout() -> Layout {
        Layout {
            buses: vec![
                BusNode {
                    id: Arc::from("master"),
                    parent: None,
                    send: Some(1),
                },
                BusNode {
                    id: Arc::from("reverb"),
                    parent: Some(0),
                    send: None,
                },
            ],
            order: vec![1, 0],
            root: 0,
            synthetic: false,
        }
    }

    fn digest<T: State>(value: &T) -> u64 {
        let mut state = StateHasher::new();
        value.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn every_layout_field_reaches_the_digest() {
        let base = sample_layout();
        let before = digest(&base);
        let mut held = sample_layout();
        held.buses.push(BusNode {
            id: Arc::from("extra"),
            parent: None,
            send: None,
        });
        assert_ne!(before, digest(&held), "buses");
        let mut held = sample_layout();
        held.order.push(1);
        assert_ne!(before, digest(&held), "order");
        let mut held = sample_layout();
        held.root = 1;
        assert_ne!(before, digest(&held), "root");
        let mut held = sample_layout();
        held.synthetic = !held.synthetic;
        assert_ne!(before, digest(&held), "synthetic");

        let node = BusNode {
            id: Arc::from("master"),
            parent: None,
            send: Some(1),
        };
        let before = digest(&node);
        assert_ne!(
            before,
            digest(&BusNode {
                id: Arc::from("other"),
                parent: None,
                send: Some(1),
            }),
            "id"
        );
        assert_ne!(
            before,
            digest(&BusNode {
                id: Arc::from("master"),
                parent: Some(1),
                send: Some(1),
            }),
            "parent"
        );
        assert_ne!(
            before,
            digest(&BusNode {
                id: Arc::from("master"),
                parent: None,
                send: None,
            }),
            "send"
        );
    }

    #[test]
    fn every_bus_params_field_reaches_the_digest() {
        let base = BusParams::default();
        let before = digest(&base);
        assert_ne!(
            before,
            digest(&BusParams {
                gain_db: -1.0,
                ..BusParams::default()
            }),
            "gain_db"
        );
        assert_ne!(
            before,
            digest(&BusParams {
                mute: true,
                ..BusParams::default()
            }),
            "mute"
        );
        assert_ne!(
            before,
            digest(&BusParams {
                send_db: -1.0,
                ..BusParams::default()
            }),
            "send_db"
        );
        assert_ne!(
            before,
            digest(&BusParams {
                filter: AudioFilter::new(true, FilterKind::HighPass, 1000.0, 0.7, 0.0),
                ..BusParams::default()
            }),
            "filter"
        );
        assert_ne!(
            before,
            digest(&BusParams {
                compressor: AudioCompressor::new(true, -12.0, 4.0, 10.0, 100.0, 1.0),
                ..BusParams::default()
            }),
            "compressor"
        );
        assert_ne!(
            before,
            digest(&BusParams {
                reverb: AudioReverb::new(true, 0.5, 0.3, 0.3),
                ..BusParams::default()
            }),
            "reverb"
        );
    }
}
