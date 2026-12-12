use super::capture::CaptureBake;
use super::*;
use dome_gpu::Binding;

pub(super) struct ChannelFrame<'a> {
    pub(super) clear: [f32; 4],
    pub(super) frame: u64,
    pub(super) collection: &'a Collection<'a>,
    pub(super) cluster_bytes: u64,
    pub(super) cluster_x: u32,
    pub(super) cluster_y: u32,
    pub(super) cluster_view: ViewRecord,
    pub(super) sky: bool,
    pub(super) probe_count: u32,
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
    pub(super) plan: ShadowPlan,
    pub(super) lighting: bool,
    pub(super) base_bytes: u64,
    pub(super) argument_bytes: u64,
    pub(super) workgroups: [u32; 3],
    pub(super) resolved: Option<Texture>,
    pub(super) bake: Option<CaptureBake>,
    pub(super) geometry: Option<BindGroup>,
    pub(super) draw: Option<BindGroup>,
    pub(super) depth_view: Option<BindGroup>,
    pub(super) main_view: Option<BindGroup>,
    pub(super) pool: Option<BindGroup>,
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
        let mut plan = std::mem::take(&mut self.shadow_plan);
        plan.begin();
        self.cascade_shadows.resize(CASCADE_COUNT as usize);
        if lost {
            self.cascade_shadows.invalidate();
        }
        for (cascade, held) in frame.cascades.iter().enumerate() {
            self.cascade_shadows
                .plan(cascade, held.key, held.clip, collection.swept);
        }
        self.vsm.prepare(
            &self.queue,
            ShadowPrepare {
                cascades: &frame.cascades,
                instances: &self.instances,
                swept: collection.swept,
                palette_base: self.palettes.base(),
                total,
                lost,
            },
        );
        for task in self.vsm.tasks() {
            plan.mark_cascade(task.cascade);
        }
        self.point_shadows.prepare(
            &self.device,
            &self.queue,
            &PointShadowFrame {
                casting: collection.casting,
                adopted: collection.adopted,
                instances: total,
                slots,
                palette_base: self.palettes.base(),
                ids: records.len() as u32,
                swept: collection.swept,
                lost,
            },
        );
        self.point_shadows
            .schedule(&mut plan, crate::abi::POINT_SHADOW_REDRAWS);
        frame.plan = plan;
        frame.base_bytes = (records.len().max(1) as u64) * BATCH_BYTES;
        frame.workgroups = [total.div_ceil(WORKGROUP), 1, 1];
        submission.clear(
            self.depth_arguments.buffer(),
            0,
            records.len().max(1) as u64 * ARGUMENT_BYTES,
        );
        for cell in frame.plan.cells() {
            submission.clear(
                self.point_shadows.arguments_buffer(),
                self.point_shadows.arguments_offset(*cell),
                self.point_shadows.arguments_bytes(),
            );
        }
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
        let plan = &frame.plan;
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
            };
            let depth_cull = hzb.current_cull(
                &self.depth_cull,
                &self.hzb_sampler,
                instances,
                groups::bases_binding(&self.batch_bases, base_bytes),
                depth_target,
            );
            compute.dispatch(&self.depth_cull, &depth_cull, workgroups);
            for cell in plan.cells() {
                let cell = *cell;
                let group = self.cube_cull_group(
                    cell,
                    instances,
                    base_bytes,
                    STATISTICS_CELL + cell / crate::abi::POINT_SHADOW_FACES,
                );
                compute.dispatch(&self.cube_cull, &group, workgroups);
            }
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
        let probe_count = frame.probe_count;
        let plan = &frame.plan;
        frame.geometry = Some(self.geometry_group());
        frame.draw = Some(self.lit_group(probe_count));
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
        self.cell_views.clear();
        self.cell_views.resize(
            (self.point_shadows.rows() * crate::abi::POINT_SHADOW_FACES) as usize,
            None,
        );
        for cell in plan.cells() {
            let group = self.cell_view_group(*cell);
            self.cell_views[*cell as usize] = Some(group);
        }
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
                },
            );
            compute.dispatch(&self.cull, &main_cull, frame.workgroups);
        }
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
        for (at, task) in self.vsm.tasks().iter().enumerate() {
            let (origin_x, origin_y) = self.vsm.page_viewport(task.phys);
            let viewport = Viewport::new(
                origin_x,
                origin_y,
                crate::abi::PAGE_TEXELS as f32,
                crate::abi::PAGE_TEXELS as f32,
            );
            submission.clear(self.shadow_arguments.buffer(), 0, frame.argument_bytes);
            {
                let mut compute = submission.timed_compute("shadow cull", None);
                let hzb = self
                    .hzb
                    .as_mut()
                    .expect("a rendered frame owns its depth pyramid");
                let target = CullTarget {
                    view: self.vsm.page_view_binding(at),
                    visible: self
                        .shadow_visible
                        .buffer()
                        .binding(0, u64::from(slots.max(1)) * INDEX_BYTES),
                    arguments: self
                        .shadow_arguments
                        .buffer()
                        .binding(0, frame.argument_bytes),
                    statistics: self
                        .statistics
                        .region(STATISTICS_CASCADE + task.cascade as u32),
                    lod: self.vsm.table_binding(),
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
            let view_group = self.shadow.bind_group(
                2,
                &crate::batch::view_entries(
                    self.vsm.page_view_binding(at),
                    self.shadow_visible
                        .buffer()
                        .binding(0, u64::from(slots.max(1)) * INDEX_BYTES),
                ),
            );
            submission.render(Pass::depth_keep("shadow", self.vsm.depth()), |render| {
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
                                u64::from(run.start) * ARGUMENT_BYTES,
                                u64::from(run.count) * ARGUMENT_BYTES,
                            ),
                            run.count,
                        )
                        .viewport(viewport),
                    );
                }
            });
        }
        let _ = timings;
        let mut compute = submission.timed_compute("shadow blur", None);
        let horizontal = self.blur_horizontal.bind_group(
            0,
            &[
                Binding::texture(program::VSM_SOURCE, self.vsm.depth()),
                Binding::texture(program::VSM_DEST, self.vsm.moments_a()),
            ],
        );
        compute.dispatch(
            &self.blur_horizontal,
            &horizontal,
            [crate::abi::POOL_SIZE / 16, crate::abi::POOL_SIZE / 16, 1],
        );
        let vertical = self.blur_vertical.bind_group(
            0,
            &[
                Binding::texture(program::VSM_SOURCE, self.vsm.moments_a()),
                Binding::texture(program::VSM_DEST, self.vsm.moments_b()),
            ],
        );
        compute.dispatch(
            &self.blur_vertical,
            &vertical,
            [crate::abi::POOL_SIZE / 16, crate::abi::POOL_SIZE / 16, 1],
        );
    }

    pub(super) fn point_shadow_stage(
        &mut self,
        submission: &mut Submission,
        frame: &mut ChannelFrame<'_>,
        timings: Option<&Timestamps>,
    ) {
        if !frame.plan.any_cell() {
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
        let plan = &frame.plan;
        let clear_draw = Draw::new(&self.shadow_clear, &[], CLEAR_VERTICES);
        submission.render(
            Pass::depth_keep("point-shadow", self.point_shadows.atlas())
                .timed(timings.map(|held| held.pass("point-shadow"))),
            |render| {
                for cell in plan.cells() {
                    let cell = *cell;
                    let viewport = self.point_shadows.viewport(cell);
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
                                    self.cell_views[cell as usize]
                                        .clone()
                                        .expect("a planned cell holds its view group"),
                                    pool.clone(),
                                ],
                                self.meshes.index_binding(),
                                self.point_shadows.arguments(cell, run.start, run.count),
                                run.count,
                            )
                            .viewport(viewport),
                        );
                    }
                }
            },
        );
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
        let sky_groups = self.sky_groups();
        let clear = frame.clear;
        let sky = frame.sky;
        let scene_depth = frame.depth.clone();
        let drawn = frame.frame;
        let plan = std::mem::take(&mut frame.plan);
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
                for run in &self.all_runs {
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
                if sky {
                    render.draw(Draw::new(&self.sky, &sky_groups, SKY_VERTICES));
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
        for cascade in 0..CASCADE_COUNT as usize {
            if plan.cascade(cascade) {
                self.cascade_shadows.redraw(cascade);
            }
        }
        for cell in plan.cells() {
            self.point_shadows.redrawn(*cell, drawn);
        }
        self.shadow_plan = plan;
    }

    pub(super) fn sky_stage(
        &mut self,
        submission: &mut Submission,
        frame: &mut ChannelFrame<'_>,
        timings: Option<&Timestamps>,
    ) {
        let sky_groups = self.sky_groups();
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
                    render.draw(Draw::new(&self.sky, &sky_groups, SKY_VERTICES));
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
