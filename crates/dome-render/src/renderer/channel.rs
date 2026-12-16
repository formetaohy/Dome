use super::capture::CaptureBake;
use super::*;
use dome_gpu::Binding;

pub(super) struct ChannelFrame<'a> {
    pub(super) clear: [f32; 4],
    pub(super) collection: &'a Collection<'a>,
    pub(super) cluster_bytes: u64,
    pub(super) cluster_x: u32,
    pub(super) cluster_y: u32,
    pub(super) cluster_view: ViewRecord,
    pub(super) sky: bool,
    pub(super) depth: Texture,
    pub(super) cascades: [Cascade; CASCADE_COUNT as usize],
    pub(super) pose: Pose,
    pub(super) near: f32,
    pub(super) far: f32,
    pub(super) vertical: f32,
    pub(super) texture: Texture,
    pub(super) blended: bool,
    pub(super) probe: Option<Probe>,
    pub(super) travel: Travel,
    pub(super) capture_rotation: Mat4,
    pub(super) capture_intensity: f32,
    pub(super) lighting: bool,
    pub(super) base_bytes: u64,
    pub(super) argument_bytes: u64,
    pub(super) workgroups: [u32; 3],
    pub(super) resolved: Option<Texture>,
    pub(super) bake: Option<CaptureBake>,
    pub(super) frame: u32,
    pub(super) geometry: Option<BindGroup>,
    pub(super) draw: Option<BindGroup>,
    pub(super) depth_view: Option<BindGroup>,
    pub(super) main_view: Option<BindGroup>,
    pub(super) pool: Option<BindGroup>,
}

const MIN_REFLECTION_GENERATIONS: u32 = 2;
const MAX_REFLECTION_GENERATIONS: u32 = 4;
const RELAX_STREAK: u32 = 3;

fn smooth_gain_display(previous: Option<f32>, gain: f32) -> f32 {
    match previous {
        None => gain,
        Some(previous) => {
            previous + (gain - previous) * crate::abi::REFLECTION_GAIN_DISPLAY_SMOOTHING
        }
    }
}

fn next_reflection_generations(current: u32, gain: f32, streak: u32) -> (u32, u32) {
    if gain > crate::abi::REFLECTION_GAIN_ESCALATE {
        ((current + 1).min(MAX_REFLECTION_GENERATIONS), 0)
    } else if gain < crate::abi::REFLECTION_GAIN_RELAX {
        let streak = streak + 1;
        if streak >= RELAX_STREAK {
            (current.saturating_sub(1).max(MIN_REFLECTION_GENERATIONS), 0)
        } else {
            (
                current.clamp(MIN_REFLECTION_GENERATIONS, MAX_REFLECTION_GENERATIONS),
                streak,
            )
        }
    } else {
        (
            current.clamp(MIN_REFLECTION_GENERATIONS, MAX_REFLECTION_GENERATIONS),
            0,
        )
    }
}

impl Renderer {
    pub(super) fn prepare_stage(
        &mut self,
        submission: &mut Submission,
        frame: &mut ChannelFrame<'_>,
    ) {
        let collection = frame.collection;
        if collection.total == 0 {
            self.cluster_view = None;
            self.cluster_lights.clear();
            submission.clear(&self.cluster_reserved, 0, RESERVED_BYTES);
            submission.clear(&self.cluster_tally, 0, crate::statistics::REGION_BYTES);
            self.main_ids.clear();
            return;
        }
        let points = collection.lights;
        let batches = collection.batches;
        let records = collection.batch_records;
        let slots = collection.slots;
        let total = collection.total;
        let cluster_view = frame.cluster_view;
        let cluster_bytes = frame.cluster_bytes;
        let lighting = !points.is_empty()
            && !self.cluster_view.is_some_and(|held| {
                held == cluster_view && self.cluster_lights.as_slice() == points
            });
        frame.lighting = lighting;
        if lighting {
            submission.clear(self.cluster_ranges.buffer(), 0, cluster_bytes);
            submission.clear(&self.cluster_reserved, 0, RESERVED_BYTES);
        }
        if lighting || points.is_empty() {
            submission.clear(&self.cluster_tally, 0, crate::statistics::REGION_BYTES);
        }
        let argument_bytes = (records.len().max(1) as u64) * ARGUMENT_BYTES;
        frame.argument_bytes = argument_bytes;
        assert!(
            collection
                .uploads
                .records
                .iter()
                .all(|record| record.material < self.materials.records().len() as u32),
            "a rendered instance names a material this renderer does not hold"
        );
        let reallocated = self.upload(&collection.uploads, records, collection.batch_runs, slots);
        self.main_ids.clear();
        self.main_ids.extend(batches.iter().map(|batch| batch.id));
        let lost = reallocated || self.shadow_stale;
        self.shadow_stale = false;
        self.vsm.prepare(
            &self.queue,
            ShadowPrepare {
                cascades: &frame.cascades,
                points: collection.casting,
                instances: &self.instances,
                swept: collection.swept,
                palette_base: self.palettes.base(),
                total,
                lost,
                frame: frame.frame,
            },
        );
        frame.base_bytes = (records.len().max(1) as u64) * BATCH_BYTES;
        frame.workgroups = [total.div_ceil(WORKGROUP), 1, 1];
        submission.clear(
            self.depth_arguments.buffer(),
            0,
            records.len().max(1) as u64 * ARGUMENT_BYTES,
        );
    }

    pub(super) fn cull_stage(
        &mut self,
        submission: &mut Submission,
        frame: &mut ChannelFrame<'_>,
        timings: Option<&Timestamps>,
    ) {
        let collection = frame.collection;
        let points = collection.lights;
        let slots = collection.slots;
        let point_light_count = points.len() as u32;
        let lighting = frame.lighting;
        let base_bytes = frame.base_bytes;
        let argument_bytes = frame.argument_bytes;
        let workgroups = frame.workgroups;
        {
            let mut compute =
                submission.timed_compute("cull", timings.map(|held| held.pass("cull")));
            let held = self.instance_buffer.buffer().clone();
            let instances = held.binding(0, held.size());
            if lighting {
                let group = self.cluster_group(
                    u64::from(point_light_count) * POINT_LIGHT_BYTES,
                    frame.cluster_bytes,
                );
                let cluster_workgroups = [frame.cluster_x * frame.cluster_y, LIGHT_SLICES, 1];
                compute.dispatch(&self.cluster_append, &group, cluster_workgroups);
            }
            let hzb = self
                .hzb
                .as_mut()
                .expect("a rendered frame owns its depth pyramid");
            let depth_target = CullTarget {
                view: self.views.binding(VIEW_BYTES, VIEW_BYTES),
                visible: self
                    .depth_visible
                    .buffer()
                    .binding(0, u64::from(slots).max(1) * INDEX_BYTES),
                arguments: self.depth_arguments.buffer().binding(0, argument_bytes),
                statistics: self.statistics.region(STATISTICS_DEPTH),
                lod: self
                    .lod_state
                    .buffer()
                    .binding(0, u64::from(slots.max(1)) * 4),
                lod_counts: self.statistics.region(self.lod_statistics),
                palette: self.palettes.binding(),
            };
            let depth_cull = hzb.current_cull(
                &self.depth_cull,
                &self.hzb_sampler,
                instances,
                groups::bases_binding(&self.batch_bases, base_bytes),
                depth_target,
            );
            compute.dispatch(&self.depth_cull, &depth_cull, workgroups);
        }
        if lighting {
            self.cluster_view = Some(frame.cluster_view);
            self.cluster_lights.clear();
            self.cluster_lights.extend_from_slice(points);
        }
    }

    pub(super) fn bind_stage(&mut self, frame: &mut ChannelFrame<'_>) {
        let collection = frame.collection;
        let batches = collection.batches;
        let depth_batches = collection.depth_batches;
        let slots = collection.slots;
        frame.geometry = Some(self.geometry_group());
        frame.draw = Some(self.lit_group());
        self.page_tables.clear();
        self.page_tables
            .resize(self.materials.page_count() as usize, None);
        for batch in batches {
            let at = batch.page as usize;
            if self.page_tables[at].is_none() {
                let group = self.page_group(batch.page);
                self.page_tables[at] = Some(group);
            }
        }
        frame.depth_view = Some(self.depth_view_group(slots));
        frame.main_view = Some(self.lit_view_group(slots));
        frame.pool = Some(self.pool_group());
        crate::frame::runs(
            batches,
            |at, _| at < depth_batches as usize,
            &mut self.opaque_runs,
        );
        crate::frame::runs(batches, |_, _| true, &mut self.all_runs);
    }

    pub(super) fn depth_stage(
        &mut self,
        submission: &mut Submission,
        frame: &mut ChannelFrame<'_>,
        timings: Option<&Timestamps>,
    ) {
        let geometry = frame
            .geometry
            .clone()
            .expect("a bound frame holds its geometry group");
        let depth_view = frame
            .depth_view
            .clone()
            .expect("a bound frame holds its depth view group");
        let pool = frame
            .pool
            .clone()
            .expect("a bound frame holds its pool group");
        let scene_depth = &frame.depth;
        submission.render(
            Pass::depth_only("depth", scene_depth).timed(timings.map(|held| held.pass("depth"))),
            |render| {
                for run in &self.opaque_runs {
                    let pipeline = if run.two_sided {
                        &self.depth_two_sided
                    } else {
                        &self.depth
                    };
                    render.draw(Draw::indirect(
                        pipeline,
                        &[
                            geometry.clone(),
                            self.page_tables[run.page as usize]
                                .clone()
                                .expect("a drawn run names a page its tables hold"),
                            depth_view.clone(),
                            pool.clone(),
                        ],
                        self.meshes.index_binding(),
                        self.depth_arguments.buffer().binding(
                            u64::from(run.start) * ARGUMENT_BYTES,
                            u64::from(run.count) * ARGUMENT_BYTES,
                        ),
                        run.count,
                    ));
                }
            },
        );
    }

    pub(super) fn hzb_stage(
        &mut self,
        submission: &mut Submission,
        frame: &mut ChannelFrame<'_>,
        timings: Option<&Timestamps>,
    ) {
        let pipelines = HzbPipelines {
            base: &self.hzb_base,
            reduce: &self.hzb_reduce,
        };
        let hzb = self
            .hzb
            .as_mut()
            .expect("a rendered frame owns its depth pyramid");
        hzb.build(
            submission,
            pipelines,
            &frame.depth,
            &self.hzb_sampler,
            timings,
        );
    }

    pub(super) fn visibility_stage(
        &mut self,
        submission: &mut Submission,
        frame: &mut ChannelFrame<'_>,
        timings: Option<&Timestamps>,
    ) {
        let records = frame.collection.batch_records;
        let slots = frame.collection.slots;
        submission.clear(
            self.main_arguments.buffer(),
            0,
            records.len().max(1) as u64 * ARGUMENT_BYTES,
        );
        {
            let mut compute =
                submission.timed_compute("visibility", timings.map(|held| held.pass("visibility")));
            let instances = groups::instances_binding(&self.instance_buffer);
            let hzb = self
                .hzb
                .as_mut()
                .expect("a rendered frame owns its depth pyramid");
            let main_cull = hzb.current_cull(
                &self.cull,
                &self.hzb_sampler,
                instances,
                groups::bases_binding(&self.batch_bases, frame.base_bytes),
                CullTarget {
                    view: self.views.binding(0, VIEW_BYTES),
                    visible: self
                        .main_visible
                        .buffer()
                        .binding(0, u64::from(slots).max(1) * INDEX_BYTES),
                    arguments: self
                        .main_arguments
                        .buffer()
                        .binding(0, frame.argument_bytes),
                    statistics: self.statistics.region(STATISTICS_DRAW),
                    lod: self
                        .lod_state
                        .buffer()
                        .binding(0, u64::from(slots.max(1)) * 4),
                    lod_counts: self.statistics.region(self.lod_statistics),
                    palette: self.palettes.binding(),
                },
            );
            compute.dispatch(&self.cull, &main_cull, frame.workgroups);
        }
    }

    pub(super) fn ssao_stage(
        &mut self,
        submission: &mut Submission,
        frame: &mut ChannelFrame<'_>,
        timings: Option<&Timestamps>,
    ) {
        let record = crate::temporality::SsaoRecord::new(
            frame.pose,
            frame.near,
            frame.far,
            frame.texture.width(),
            frame.texture.height(),
        );
        self.ssao_record
            .write(&self.queue, bytemuck::bytes_of(&record));
        let group = self.ssao.bind_group(
            0,
            &[
                Binding::buffer(
                    program::SSAO_FRAME,
                    self.ssao_record.binding(0, crate::temporality::SSAO_BYTES),
                ),
                Binding::texture(program::SSAO_DEPTH, &frame.depth),
                Binding::texture(program::SSAO_DEST, self.temporality.ao_raw()),
            ],
        );
        let mut compute = submission.timed_compute("ssao", timings.map(|held| held.pass("ssao")));
        compute.dispatch(
            &self.ssao,
            &group,
            [
                frame.texture.width().div_ceil(16),
                frame.texture.height().div_ceil(16),
                1,
            ],
        );
    }

    pub(super) fn ssao_blur_stage(
        &mut self,
        submission: &mut Submission,
        frame: &mut ChannelFrame<'_>,
        timings: Option<&Timestamps>,
    ) {
        let group = self.ssao_blur.bind_group(
            0,
            &[
                Binding::buffer(
                    program::SSAO_FRAME,
                    self.ssao_record.binding(0, crate::temporality::SSAO_BYTES),
                ),
                Binding::texture(program::SSAO_DEPTH, &frame.depth),
                Binding::texture(program::SSAO_BLUR_SOURCE, self.temporality.ao_raw()),
            ],
        );
        submission.render(
            Pass::new("ssao blur", self.temporality.ao(), [1.0, 1.0, 1.0, 1.0])
                .timed(timings.map(|held| held.pass("ssao blur"))),
            |render| {
                render.draw(Draw::new(&self.ssao_blur, &[group], 3));
            },
        );
    }

    pub(super) fn shadow_stage(
        &mut self,
        submission: &mut Submission,
        frame: &mut ChannelFrame<'_>,
        timings: Option<&Timestamps>,
    ) {
        if self.vsm.tasks().is_empty() {
            return;
        }
        let geometry = frame
            .geometry
            .clone()
            .expect("a bound frame holds its geometry group");
        let pool = frame
            .pool
            .clone()
            .expect("a bound frame holds its pool group");
        let slots = frame.collection.slots;
        let instances = groups::instances_binding(&self.instance_buffer);
        let clear_draw = Draw::new(&self.shadow_clear, &[], CLEAR_VERTICES);
        let segment_bytes = if self.shadow_span > 0 {
            self.shadow_span
        } else {
            frame
                .argument_bytes
                .next_multiple_of(self.device.binding_alignment().max(WORD_BYTES))
        };
        let visible_segment = if self.shadow_visible_span > 0 {
            self.shadow_visible_span
        } else {
            (u64::from(slots.max(1)) * INDEX_BYTES)
                .next_multiple_of(self.device.binding_alignment().max(WORD_BYTES))
        };
        let tasks = self.vsm.tasks();
        for (chunk_at, chunk) in tasks.chunks(crate::renderer::vsm::SHADOW_BATCH).enumerate() {
            let base = chunk_at * crate::renderer::vsm::SHADOW_BATCH;
            submission.clear(
                self.shadow_arguments.buffer(),
                0,
                chunk.len() as u64 * segment_bytes,
            );
            {
                let mut compute = submission.timed_compute("shadow cull", None);
                let hzb = self
                    .hzb
                    .as_mut()
                    .expect("a rendered frame owns its depth pyramid");
                for (offset, task) in chunk.iter().enumerate() {
                    let at = base + offset;
                    let target = CullTarget {
                        view: self.vsm.page_view_binding(at),
                        visible: self
                            .shadow_visible
                            .buffer()
                            .binding(u64::from(offset as u32) * visible_segment, visible_segment),
                        arguments: self
                            .shadow_arguments
                            .buffer()
                            .binding(u64::from(offset as u32) * segment_bytes, segment_bytes),
                        statistics: self.statistics.region(task.statistics),
                        lod: self.vsm.table_binding(),
                        lod_counts: self.statistics.region(self.lod_statistics),
                        palette: self.palettes.binding(),
                    };
                    let group = hzb.current_cull(
                        &self.shadow_occluder,
                        &self.hzb_sampler,
                        instances,
                        groups::bases_binding(&self.batch_bases, frame.base_bytes),
                        target,
                    );
                    compute.dispatch(&self.shadow_occluder, &group, frame.workgroups);
                }
            }
            submission.render(Pass::depth_keep("shadow", self.vsm.depth()), |render| {
                for (offset, task) in chunk.iter().enumerate() {
                    let at = base + offset;
                    let (origin_x, origin_y) = self.vsm.page_viewport(task.phys);
                    let viewport = Viewport::new(
                        origin_x,
                        origin_y,
                        crate::abi::PAGE_TEXELS as f32,
                        crate::abi::PAGE_TEXELS as f32,
                    );
                    let view_group = self.shadow.bind_group(
                        2,
                        &crate::batch::view_entries(
                            self.vsm.page_view_binding(at),
                            self.shadow_visible.buffer().binding(
                                u64::from(offset as u32) * visible_segment,
                                visible_segment,
                            ),
                        ),
                    );
                    render.draw(clear_draw.viewport(viewport));
                    for run in &self.opaque_runs {
                        let pipeline = if run.two_sided {
                            &self.shadow_two_sided
                        } else {
                            &self.shadow
                        };
                        render.draw(
                            Draw::indirect(
                                pipeline,
                                &[
                                    geometry.clone(),
                                    self.page_tables[run.page as usize]
                                        .clone()
                                        .expect("a drawn run names a page its tables hold"),
                                    view_group.clone(),
                                    pool.clone(),
                                ],
                                self.meshes.index_binding(),
                                self.shadow_arguments.buffer().binding(
                                    u64::from(offset as u32) * segment_bytes
                                        + u64::from(run.start) * ARGUMENT_BYTES,
                                    u64::from(run.count) * ARGUMENT_BYTES,
                                ),
                                run.count,
                            )
                            .viewport(viewport),
                        );
                    }
                }
            });
        }
        let _ = timings;
        let blur = self.vsm.blur_tasks(self.vsm.tasks());
        if !blur.is_empty() {
            self.write_blur_bounds(&blur);
            let mut compute = submission.timed_compute("shadow blur", None);
            for (at, bounds) in blur.iter().enumerate() {
                let bound = self.blur_bounds.binding(
                    at as u64 * BLUR_BOUND_STRIDE,
                    std::mem::size_of::<BlurBounds>() as u64,
                );
                let horizontal = self.blur_horizontal.bind_group(
                    0,
                    &[
                        Binding::texture(program::VSM_SOURCE, self.vsm.depth()),
                        Binding::texture(program::VSM_DEST, self.vsm.moments_a()),
                        Binding::buffer(program::VSM_BOUNDS, bound),
                    ],
                );
                compute.dispatch(
                    &self.blur_horizontal,
                    &horizontal,
                    [bounds.extent[0] / 16, bounds.extent[1] / 16, 1],
                );
            }
            for (at, bounds) in blur.iter().enumerate() {
                let bound = self.blur_bounds.binding(
                    at as u64 * BLUR_BOUND_STRIDE,
                    std::mem::size_of::<BlurBounds>() as u64,
                );
                let vertical = self.blur_vertical.bind_group(
                    0,
                    &[
                        Binding::texture(program::VSM_SOURCE, self.vsm.moments_a()),
                        Binding::texture(program::VSM_DEST, self.vsm.moments_b()),
                        Binding::buffer(program::VSM_BOUNDS, bound),
                    ],
                );
                compute.dispatch(
                    &self.blur_vertical,
                    &vertical,
                    [bounds.extent[0] / 16, bounds.extent[1] / 16, 1],
                );
            }
        }
    }

    pub(super) fn write_blur_bounds(&self, bounds: &[BlurBounds]) {
        let mut padded = vec![0u8; bounds.len() * BLUR_BOUND_STRIDE as usize];
        for (at, bound) in bounds.iter().enumerate() {
            let start = at * BLUR_BOUND_STRIDE as usize;
            padded[start..start + std::mem::size_of::<BlurBounds>()]
                .copy_from_slice(bytemuck::bytes_of(bound));
        }
        self.blur_bounds.write(&self.queue, &padded);
    }

    fn draw_run(
        &self,
        render: &mut dome_gpu::Render<'_>,
        run: &crate::frame::Run,
        draw: &BindGroup,
        main_view: &BindGroup,
        pool: &BindGroup,
    ) {
        let pipeline = match (run.blended, run.two_sided) {
            (false, false) => &self.draw,
            (false, true) => &self.draw_two_sided,
            (true, false) => &self.transparent_draw,
            (true, true) => &self.transparent_draw_two_sided,
        };
        render.draw(Draw::indirect(
            pipeline,
            &[
                draw.clone(),
                self.page_tables[run.page as usize]
                    .clone()
                    .expect("a drawn run names a page its tables hold"),
                main_view.clone(),
                pool.clone(),
            ],
            self.meshes.index_binding(),
            self.main_arguments.buffer().binding(
                u64::from(run.start) * ARGUMENT_BYTES,
                u64::from(run.count) * ARGUMENT_BYTES,
            ),
            run.count,
        ));
    }

    pub(super) fn forward_stage(
        &mut self,
        submission: &mut Submission,
        frame: &mut ChannelFrame<'_>,
        timings: Option<&Timestamps>,
    ) {
        let draw = frame
            .draw
            .clone()
            .expect("a bound frame holds its lit group");
        let main_view = frame
            .main_view
            .clone()
            .expect("a bound frame holds its main view group");
        let pool = frame
            .pool
            .clone()
            .expect("a bound frame holds its pool group");
        let line = self.line_group.clone();
        let clear = frame.clear;
        let sky = frame.sky;
        let scene_depth = frame.depth.clone();
        let scene = self
            .all_runs
            .iter()
            .any(|run| run.transmissive || run.reflective);
        let sky_groups = if self.shading.live() {
            self.live_groups().to_vec()
        } else {
            self.sky_groups().to_vec()
        };
        let sky_pipeline = if self.shading.live() {
            &self.sky_live
        } else {
            &self.sky_behind
        };
        submission.render(
            Pass::new(
                "forward",
                self.post.hdr(),
                [clear[0], clear[1], clear[2], 0.0],
            )
            .cleared(self.temporality.target(), [0.0, 0.0, 0.0, 0.0])
            .depth(&scene_depth, DepthOps::KEEP)
            .timed(timings.map(|held| held.pass("forward"))),
            |render| {
                if sky {
                    render.draw(Draw::new(sky_pipeline, &sky_groups, SKY_VERTICES));
                }
                for run in &self.all_runs {
                    if scene && (run.transmissive || run.reflective || run.blended) {
                        continue;
                    }
                    self.draw_run(render, run, &draw, &main_view, &pool);
                }
                if let Some(line_group) = &line {
                    render.draw(Draw::new(
                        &self.line_pipeline,
                        std::slice::from_ref(line_group),
                        self.line_vertices,
                    ));
                }
            },
        );
        match self.reflection_gain.take() {
            Ok(Some(bytes)) => {
                if bytes.len() == 4 && self.reflection_pixels > 0 {
                    let sum = f32::from_le_bytes(bytes.as_chunks::<4>().0[0]);
                    let gain = sum / (3.0 * self.reflection_pixels as f32);
                    let (next, streak) = next_reflection_generations(
                        self.reflection_generations,
                        gain,
                        self.reflection_relax_streak,
                    );
                    self.reflection_generations = next;
                    self.reflection_relax_streak = streak;
                    self.reflection_gain_display =
                        Some(smooth_gain_display(self.reflection_gain_display, gain));
                }
            }
            Ok(None) => {}
            Err(failure) => panic!("{failure}"),
        }
        if scene {
            let reflective = self
                .all_runs
                .iter()
                .any(|run| run.reflective && !run.transmissive);
            self.post.transmit(submission, &scene_depth);
            if reflective {
                let generations = self
                    .reflection_generations
                    .clamp(MIN_REFLECTION_GENERATIONS, MAX_REFLECTION_GENERATIONS);
                let measure = self.reflection_gain.free();
                for generation in 0..generations {
                    submission.render(
                        Pass::keep("reflection", self.post.hdr())
                            .kept(self.temporality.target())
                            .depth(&scene_depth, DepthOps::KEEP),
                        |render| {
                            for run in &self.all_runs {
                                if run.reflective && !run.transmissive {
                                    self.draw_run(render, run, &draw, &main_view, &pool);
                                }
                            }
                        },
                    );
                    if generation + 1 == generations {
                        break;
                    }
                    if measure && generation + 2 == generations {
                        self.post.snapshot(submission);
                    }
                    self.post.transmit(submission, &scene_depth);
                }
                if measure {
                    self.reflection_pixels = frame.texture.width() * frame.texture.height();
                    self.post.measure(submission, &mut self.reflection_gain);
                }
            }
            submission.render(
                Pass::keep("transmission", self.post.hdr())
                    .kept(self.temporality.target())
                    .depth(&scene_depth, DepthOps::KEEP),
                |render| {
                    for run in &self.all_runs {
                        if run.transmissive || run.blended {
                            self.draw_run(render, run, &draw, &main_view, &pool);
                        }
                    }
                },
            );
        }
    }

    pub(super) fn sky_stage(
        &mut self,
        submission: &mut Submission,
        frame: &mut ChannelFrame<'_>,
        timings: Option<&Timestamps>,
    ) {
        let sky_groups = if self.shading.live() {
            self.live_groups().to_vec()
        } else {
            self.sky_groups().to_vec()
        };
        let sky_pipeline = if self.shading.live() {
            &self.sky_live
        } else {
            &self.sky
        };
        let line = self.line_group.clone();
        let clear = frame.clear;
        let sky = frame.sky;
        let depth = frame.depth.clone();
        submission.render(
            Pass::new("sky", self.post.hdr(), [clear[0], clear[1], clear[2], 0.0])
                .cleared(self.temporality.target(), [0.0, 0.0, 0.0, 0.0])
                .depth(&depth, DepthOps::CLEAR)
                .timed(timings.map(|held| held.pass("sky"))),
            |render| {
                if sky {
                    render.draw(Draw::new(sky_pipeline, &sky_groups, SKY_VERTICES));
                }
                if let Some(line_group) = &line {
                    render.draw(Draw::new(
                        &self.line_pipeline,
                        std::slice::from_ref(line_group),
                        self.line_vertices,
                    ));
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::{REFLECTION_GAIN_ESCALATE, REFLECTION_GAIN_RELAX};

    #[test]
    fn generations_escalate_on_high_gain_and_cap() {
        assert_eq!(
            next_reflection_generations(2, REFLECTION_GAIN_ESCALATE * 10.0, 0),
            (3, 0)
        );
        assert_eq!(
            next_reflection_generations(3, REFLECTION_GAIN_ESCALATE * 10.0, 2),
            (4, 0)
        );
        assert_eq!(
            next_reflection_generations(
                MAX_REFLECTION_GENERATIONS,
                REFLECTION_GAIN_ESCALATE * 10.0,
                0
            ),
            (MAX_REFLECTION_GENERATIONS, 0)
        );
    }

    #[test]
    fn generations_relax_after_a_streak_and_floor() {
        assert_eq!(next_reflection_generations(4, 0.0, 0), (4, 1));
        assert_eq!(next_reflection_generations(4, 0.0, 1), (4, 2));
        assert_eq!(next_reflection_generations(4, 0.0, 2), (3, 0));
        assert_eq!(
            next_reflection_generations(MIN_REFLECTION_GENERATIONS, 0.0, RELAX_STREAK - 1),
            (MIN_REFLECTION_GENERATIONS, 0)
        );
    }

    #[test]
    fn gain_display_smooths_toward_each_reading() {
        assert_eq!(smooth_gain_display(None, 0.03), 0.03);
        let mut shown = Some(0.0f32);
        let mut previous = 0.0f32;
        for _ in 0..50 {
            shown = Some(smooth_gain_display(shown, 1.0));
            let value = shown.unwrap();
            assert!(
                value > previous && value <= 1.0,
                "monotone approach {value}"
            );
            previous = value;
        }
        assert!(
            (previous - 1.0).abs() < 0.001,
            "converges to the reading: {previous}",
        );
        assert_eq!(
            smooth_gain_display(Some(0.0), 1.0),
            crate::abi::REFLECTION_GAIN_DISPLAY_SMOOTHING,
        );
        for start in [0.0f32, 0.0043, 0.025] {
            for target in [0.0f32, 0.0022, 0.025, 0.04] {
                let mut shown = Some(start);
                for _ in 0..80 {
                    shown = Some(smooth_gain_display(shown, target));
                    let value = shown.unwrap();
                    let (lo, hi) = if start <= target {
                        (start, target)
                    } else {
                        (target, start)
                    };
                    assert!(
                        (lo..=hi).contains(&value),
                        "approach from {start} to {target} overshoots at {value}",
                    );
                }
                assert!(
                    (shown.unwrap() - target).abs() < 0.000_001,
                    "steady state from {start} settles on {target}: {}",
                    shown.unwrap(),
                );
            }
        }
    }

    #[test]
    fn generations_hold_between_thresholds() {
        let mid = (REFLECTION_GAIN_ESCALATE + REFLECTION_GAIN_RELAX) * 0.5;
        assert_eq!(next_reflection_generations(2, mid, 0), (2, 0));
        assert_eq!(next_reflection_generations(3, mid, 1), (3, 0));
        assert_eq!(next_reflection_generations(4, mid, 2), (4, 0));
    }
}
