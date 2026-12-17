use super::channel::ChannelFrame;
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Resource {
    Statistics,
    Tally,
    CapturePool,
    TransparencyPool,
    Views,
    Cascades,
    Light,
    Sky,
    Points,
    Material,
    Geometry,
    Lines,
    Probes,
    Palette,
    Instances,
    Bases,
    ClusterRanges,
    ClusterArena,
    ClusterReserved,
    DepthVisible,
    DepthArguments,
    MainVisible,
    MainArguments,
    ShadowVisible,
    ShadowArguments,
    SceneDepth,
    Hzb,
    ShadowMap,
    Hdr,
    Lit,
    Motion,
    History,
    Resolved,
    PostChain,
    Output,
    CaptureAtlas,
    CapturePanorama,
    CaptureDepth,
    CaptureShadow,
    AmbientOcclusion,
}

impl Resource {
    fn index(self) -> usize {
        match self {
            Resource::Statistics => 0,
            Resource::Tally => 1,
            Resource::CapturePool => 2,
            Resource::TransparencyPool => 3,
            Resource::Views => 4,
            Resource::Cascades => 5,
            Resource::Light => 6,
            Resource::Sky => 7,
            Resource::Points => 8,
            Resource::Material => 9,
            Resource::Geometry => 10,
            Resource::Lines => 11,
            Resource::Probes => 12,
            Resource::Palette => 13,
            Resource::Instances => 14,
            Resource::Bases => 15,
            Resource::ClusterRanges => 16,
            Resource::ClusterArena => 17,
            Resource::ClusterReserved => 18,
            Resource::DepthVisible => 19,
            Resource::DepthArguments => 20,
            Resource::MainVisible => 21,
            Resource::MainArguments => 22,
            Resource::ShadowVisible => 23,
            Resource::ShadowArguments => 24,
            Resource::SceneDepth => 25,
            Resource::Hzb => 26,
            Resource::ShadowMap => 27,
            Resource::Hdr => 28,
            Resource::Lit => 29,
            Resource::Motion => 30,
            Resource::History => 31,
            Resource::Resolved => 32,
            Resource::PostChain => 33,
            Resource::Output => 34,
            Resource::CaptureAtlas => 35,
            Resource::CapturePanorama => 36,
            Resource::CaptureDepth => 37,
            Resource::CaptureShadow => 38,
            Resource::AmbientOcclusion => 39,
        }
    }

    const COUNT: usize = 40;
}

const INPUT: &[Resource] = &[
    Resource::Views,
    Resource::Cascades,
    Resource::Light,
    Resource::Sky,
    Resource::Points,
    Resource::Material,
    Resource::Geometry,
    Resource::Lines,
    Resource::Probes,
    Resource::Palette,
    Resource::Instances,
    Resource::Bases,
    Resource::Hzb,
    Resource::ShadowMap,
    Resource::History,
    Resource::Motion,
    Resource::CaptureAtlas,
    Resource::CapturePanorama,
    Resource::CaptureDepth,
    Resource::CaptureShadow,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
    Read,
    Write,
    ReadWrite,
}

impl Access {
    fn reads(self) -> bool {
        matches!(self, Access::Read | Access::ReadWrite)
    }

    fn writes(self) -> bool {
        matches!(self, Access::Write | Access::ReadWrite)
    }
}

use Access::{Read, ReadWrite, Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Reset,
    Prepare,
    Cull,
    Bind,
    Depth,
    Hzb,
    Visibility,
    Ssao,
    SsaoBlur,
    Shadow,
    TransparencyPrepare,
    Forward,
    Sky,
    TransparencyResolve,
    Temporal,
    Bloom,
    Tonemap,
    TransparencyFeedback,
    Sample,
    Capture,
    Overflow,
}

#[derive(Clone, Copy)]
struct Step {
    kind: Kind,
    first: u32,
    count: u32,
}

#[derive(Default)]
pub(super) struct Graph {
    step: Vec<Step>,
    access: Vec<(Resource, Access)>,
    order: [Vec<Kind>; 4],
    edge: Vec<(usize, usize)>,
    variant: usize,
}

impl Graph {
    fn step(&mut self, kind: Kind, access: &[(Resource, Access)]) {
        let first = self.access.len() as u32;
        self.access.extend_from_slice(access);
        self.step.push(Step {
            kind,
            first,
            count: access.len() as u32,
        });
    }

    pub(super) fn build(&mut self, empty: bool, blended: bool) {
        self.variant = usize::from(empty) * 2 + usize::from(blended);
        if !self.order[self.variant].is_empty() {
            return;
        }
        self.step.clear();
        self.access.clear();
        self.edge.clear();
        self.step(
            Kind::Reset,
            &[
                (Resource::Statistics, Write),
                (Resource::CapturePool, Write),
            ],
        );
        if empty {
            self.step(
                Kind::Prepare,
                &[(Resource::ClusterReserved, Write), (Resource::Tally, Write)],
            );
            self.step(
                Kind::TransparencyPrepare,
                &[(Resource::TransparencyPool, Write)],
            );
            self.step(
                Kind::Sky,
                &[
                    (Resource::Sky, Read),
                    (Resource::Lines, Read),
                    (Resource::Hdr, Write),
                    (Resource::Motion, Write),
                ],
            );
        } else {
            self.step(
                Kind::Prepare,
                &[
                    (Resource::ClusterRanges, Write),
                    (Resource::ClusterReserved, Write),
                    (Resource::Tally, Write),
                    (Resource::Instances, Write),
                    (Resource::Bases, Write),
                    (Resource::DepthArguments, Write),
                    (Resource::ShadowArguments, Write),
                ],
            );
            self.step(
                Kind::Cull,
                &[
                    (Resource::Instances, Read),
                    (Resource::Views, Read),
                    (Resource::Bases, Read),
                    (Resource::Hzb, Read),
                    (Resource::Points, Read),
                    (Resource::ClusterReserved, ReadWrite),
                    (Resource::ClusterRanges, ReadWrite),
                    (Resource::ClusterArena, Write),
                    (Resource::DepthVisible, Write),
                    (Resource::DepthArguments, ReadWrite),
                    (Resource::Statistics, Write),
                ],
            );
            self.step(Kind::Bind, &[]);
            self.step(
                Kind::Depth,
                &[
                    (Resource::DepthVisible, Read),
                    (Resource::DepthArguments, Read),
                    (Resource::Geometry, Read),
                    (Resource::Palette, Read),
                    (Resource::SceneDepth, Write),
                ],
            );
            self.step(
                Kind::Hzb,
                &[(Resource::SceneDepth, Read), (Resource::Hzb, Write)],
            );
            self.step(
                Kind::Ssao,
                &[
                    (Resource::SceneDepth, Read),
                    (Resource::AmbientOcclusion, Write),
                ],
            );
            self.step(
                Kind::SsaoBlur,
                &[
                    (Resource::SceneDepth, Read),
                    (Resource::AmbientOcclusion, ReadWrite),
                ],
            );
            self.step(
                Kind::Visibility,
                &[
                    (Resource::Instances, Read),
                    (Resource::Views, Read),
                    (Resource::Bases, Read),
                    (Resource::Hzb, Read),
                    (Resource::MainVisible, Write),
                    (Resource::MainArguments, Write),
                    (Resource::Statistics, Write),
                ],
            );
            self.step(
                Kind::Shadow,
                &[
                    (Resource::Instances, Read),
                    (Resource::Bases, Read),
                    (Resource::Geometry, Read),
                    (Resource::Palette, Read),
                    (Resource::ShadowVisible, Write),
                    (Resource::ShadowArguments, ReadWrite),
                    (Resource::ShadowMap, Write),
                ],
            );
            self.step(
                Kind::TransparencyPrepare,
                &[(Resource::TransparencyPool, Write)],
            );
            self.step(
                Kind::Forward,
                &[
                    (Resource::Instances, Read),
                    (Resource::Views, Read),
                    (Resource::Cascades, Read),
                    (Resource::Light, Read),
                    (Resource::Sky, Read),
                    (Resource::Points, Read),
                    (Resource::Material, Read),
                    (Resource::Geometry, Read),
                    (Resource::Probes, Read),
                    (Resource::Palette, Read),
                    (Resource::MainVisible, Read),
                    (Resource::MainArguments, Read),
                    (Resource::ShadowMap, Read),
                    (Resource::AmbientOcclusion, Read),
                    (Resource::Hdr, Write),
                    (Resource::Motion, Write),
                    (Resource::TransparencyPool, ReadWrite),
                ],
            );
            if blended {
                self.step(
                    Kind::TransparencyResolve,
                    &[
                        (Resource::Hdr, Read),
                        (Resource::TransparencyPool, Read),
                        (Resource::Lit, Write),
                    ],
                );
            }
        }
        let source = if blended && !empty {
            Resource::Lit
        } else {
            Resource::Hdr
        };
        self.step(
            Kind::Temporal,
            &[
                (source, Read),
                (Resource::Motion, ReadWrite),
                (Resource::History, ReadWrite),
                (Resource::Resolved, Write),
            ],
        );
        self.step(
            Kind::Bloom,
            &[(Resource::Resolved, Read), (Resource::PostChain, Write)],
        );
        self.step(
            Kind::Tonemap,
            &[
                (Resource::Resolved, Read),
                (Resource::PostChain, Read),
                (Resource::Hdr, Read),
                (Resource::Output, Write),
            ],
        );
        self.step(
            Kind::TransparencyFeedback,
            &[(Resource::TransparencyPool, ReadWrite)],
        );
        self.step(
            Kind::Sample,
            &[
                (Resource::Statistics, ReadWrite),
                (Resource::Tally, Read),
                (Resource::TransparencyPool, Read),
            ],
        );
        self.step(
            Kind::Capture,
            &[
                (Resource::Instances, Read),
                (Resource::Bases, Read),
                (Resource::Palette, Read),
                (Resource::Sky, Read),
                (Resource::Light, Read),
                (Resource::CaptureAtlas, ReadWrite),
                (Resource::CapturePanorama, ReadWrite),
                (Resource::CaptureDepth, ReadWrite),
                (Resource::CaptureShadow, ReadWrite),
                (Resource::CapturePool, ReadWrite),
                (Resource::Statistics, Write),
            ],
        );
        self.step(
            Kind::Overflow,
            &[
                (Resource::CapturePool, Read),
                (Resource::Statistics, ReadWrite),
            ],
        );
    }

    pub(super) fn compile(&mut self) {
        if !self.order[self.variant].is_empty() {
            return;
        }
        for (at, step) in self.step.iter().enumerate() {
            assert!(
                !self.step[..at].iter().any(|held| held.kind == step.kind),
                "a frame graph holds each step once: {:?}",
                step.kind,
            );
            let held = &self.access[step.first as usize..(step.first + step.count) as usize];
            for (slot, (resource, _)) in held.iter().enumerate() {
                let repeated = held[..slot].iter().any(|(seen, _)| seen == resource);
                assert!(
                    !repeated,
                    "a frame graph step declares a resource twice: {:?} {:?}",
                    step.kind, resource,
                );
            }
        }
        let mut writer: [Option<usize>; Resource::COUNT] = [None; Resource::COUNT];
        let mut readers: [Vec<usize>; Resource::COUNT] = std::array::from_fn(|_| Vec::new());
        for at in 0..self.step.len() {
            let step = self.step[at];
            for index in step.first..step.first + step.count {
                let (resource, access) = self.access[index as usize];
                let slot = resource.index();
                if access.reads() {
                    self.link(writer[slot], at);
                }
                if access.writes() {
                    self.link(writer[slot], at);
                    for reader in readers[slot].iter().copied() {
                        self.link(Some(reader), at);
                    }
                    writer[slot] = Some(at);
                    readers[slot].clear();
                }
                if access.reads() && !access.writes() {
                    readers[slot].push(at);
                }
            }
        }
        let mut placed = vec![false; self.step.len()];
        for _ in 0..self.step.len() {
            let next = (0..self.step.len()).find(|at| {
                !placed[*at]
                    && self
                        .edge
                        .iter()
                        .all(|(from, to)| *to != *at || placed[*from])
            });
            let Some(at) = next else {
                panic!("a frame graph holds a cycle its steps cannot order");
            };
            placed[at] = true;
            let kind = self.step[at].kind;
            self.order[self.variant].push(kind);
        }
        let mut produced = [false; Resource::COUNT];
        for resource in INPUT {
            produced[resource.index()] = true;
        }
        for kind in self.order[self.variant].iter().copied() {
            let step = self
                .step
                .iter()
                .find(|held| held.kind == kind)
                .expect("a compiled step comes from the declared steps");
            let held = &self.access[step.first as usize..(step.first + step.count) as usize];
            for (resource, access) in held.iter().copied() {
                assert!(
                    !access.reads() || produced[resource.index()],
                    "a frame graph step reads a resource no earlier step writes: {:?} {:?}",
                    kind,
                    resource,
                );
            }
            for (resource, access) in held.iter().copied() {
                if access.writes() {
                    produced[resource.index()] = true;
                }
            }
        }
    }

    fn link(&mut self, from: Option<usize>, to: usize) {
        let Some(from) = from else {
            return;
        };
        if from != to && !self.edge.contains(&(from, to)) {
            self.edge.push((from, to));
        }
    }

    pub(super) fn len(&self) -> usize {
        self.order[self.variant].len()
    }

    pub(super) fn kind(&self, at: usize) -> Kind {
        self.order[self.variant][at]
    }
}

impl Renderer {
    pub(super) fn run(
        &mut self,
        kind: Kind,
        submission: &mut Submission,
        frame: &mut ChannelFrame<'_>,
        timings: Option<&Timestamps>,
    ) -> Result<(), RenderFailure> {
        match kind {
            Kind::Reset => {
                if frame.primary_view {
                    self.statistics.reset(submission);
                    self.captures.pool.reset(submission);
                }
            }
            Kind::Prepare => self.prepare_stage(submission, frame),
            Kind::Cull => self.cull_stage(submission, frame, timings),
            Kind::Bind => self.bind_stage(frame),
            Kind::Depth => self.depth_stage(submission, frame, timings),
            Kind::Hzb => self.hzb_stage(submission, frame, timings),
            Kind::Visibility => self.visibility_stage(submission, frame, timings),
            Kind::Ssao => self.ssao_stage(submission, frame, timings),
            Kind::SsaoBlur => self.ssao_blur_stage(submission, frame, timings),
            Kind::Shadow => {
                if frame.primary_view {
                    self.shadow_stage(submission, frame, timings);
                }
            }
            Kind::TransparencyPrepare => self.transparency.prepare(submission),
            Kind::Forward => self.forward_stage(submission, frame, timings)?,
            Kind::Sky => self.sky_stage(submission, frame, timings),
            Kind::TransparencyResolve => {
                let depth = frame.depth.clone();
                self.transparency.resolve(
                    submission,
                    self.post.hdr(),
                    self.post.lit(),
                    self.temporality.target(),
                    &depth,
                    timings,
                );
            }
            Kind::Temporal => {
                let source = if frame.blended {
                    self.post.lit()
                } else {
                    self.post.hdr()
                };
                self.temporality.resolve(
                    &self.queue,
                    submission,
                    Frame {
                        source,
                        pose: frame.pose,
                        near: frame.near,
                        far: frame.far,
                        vertical: frame.vertical,
                    },
                    timings,
                );
                frame.resolved = Some(self.temporality.resolved().clone());
            }
            Kind::Bloom => {
                let resolved = frame
                    .resolved
                    .clone()
                    .expect("a temporal frame resolves before the bloom chain reads it");
                self.post.resolve(submission, &resolved, timings);
            }
            Kind::Tonemap => {
                let resolved = frame
                    .resolved
                    .clone()
                    .expect("a temporal frame resolves before the tonemap reads it");
                let cover = self.post.hdr().clone();
                let texture = frame.texture.clone();
                self.post.tonemap(
                    submission,
                    crate::post::TonemapTarget {
                        texture: &texture,
                        clear: frame.output_clear,
                        viewport: frame.output_viewport,
                        scissor: frame.output_scissor,
                    },
                    &resolved,
                    &cover,
                    timings,
                );
            }
            Kind::TransparencyFeedback => self.transparency.feedback(submission),
            Kind::Sample => {
                self.sample_clusters(submission);
                self.sample_transparency(submission);
            }
            Kind::Capture => {
                if !frame.primary_view {
                    return Ok(());
                }
                let probe = frame.probe.take();
                let collection = frame.collection;
                let inputs = if collection.total == 0 {
                    CaptureInputs {
                        batches: &[],
                        records: &[],
                        points: collection.lights,
                        instances: 0,
                        slots: 0,
                        opaque: 0,
                        frame: frame.frame,
                    }
                } else {
                    CaptureInputs {
                        batches: collection.batches,
                        records: collection.batch_records,
                        points: collection.lights,
                        instances: collection.total,
                        slots: collection.slots,
                        opaque: collection.depth_batches,
                        frame: frame.frame,
                    }
                };
                frame.bake = self.record_capture(
                    submission,
                    probe,
                    &inputs,
                    &frame.travel,
                    frame.capture_rotation,
                    frame.capture_intensity,
                )?;
            }
            Kind::Overflow => {
                if frame.primary_view {
                    self.sample_capture_overflow(submission);
                }
            }
        }
        Ok(())
    }
}
