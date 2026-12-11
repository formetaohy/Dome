use super::*;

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
    pub(super) shadow_atlas: u32,
}

impl Renderer {
    pub(super) fn channels(
        &mut self,
        submission: &mut Submission,
        frame: ChannelFrame<'_>,
        timings: Option<&Timestamps>,
    ) {
        let ChannelFrame {
            clear,
            frame,
            collection,
            cluster_bytes,
            cluster_x,
            cluster_y,
            cluster_view,
            sky,
            probe_count,
            depth,
            cascades,
            shadow_atlas,
        } = frame;
        let points = collection.lights;
        let batches = collection.batches;
        let records = collection.batch_records;
        let slots = collection.slots;
        let total = collection.total;
        let depth_batches = collection.depth_batches;
        let scene_depth = &depth;
        let point_light_count = points.len() as u32;
        let lighting = !points.is_empty()
            && !self.cluster_view.is_some_and(|held| {
                held == cluster_view && self.cluster_lights.as_slice() == points
            });
        if lighting {
            submission.clear(self.cluster_ranges.buffer(), 0, cluster_bytes);
            submission.clear(&self.cluster_reserved, 0, RESERVED_BYTES);
        }
        if lighting || points.is_empty() {
            submission.clear(&self.cluster_tally, 0, crate::statistics::REGION_BYTES);
        }
        let argument_bytes = (records.len().max(1) as u64) * ARGUMENT_BYTES;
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
        for (cascade, held) in cascades.iter().enumerate() {
            if self
                .cascade_shadows
                .plan(cascade, held.key, held.clip, collection.swept)
                != Due::Clean
            {
                plan.mark_cascade(cascade);
            }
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
        let base_bytes = (records.len().max(1) as u64) * BATCH_BYTES;
        let workgroups = [total.div_ceil(WORKGROUP), 1, 1];
        submission.clear(
            self.depth_arguments.buffer(),
            0,
            records.len().max(1) as u64 * ARGUMENT_BYTES,
        );
        for cascade in 0..CASCADE_COUNT {
            if !plan.cascade(cascade as usize) {
                continue;
            }
            let at = u64::from(cascade) * self.shadow_span;
            submission.clear(self.shadow_arguments.buffer(), at, argument_bytes);
            submission.clear(self.shadow_rest_arguments.buffer(), at, argument_bytes);
        }
        for cell in plan.cells() {
            submission.clear(
                self.point_shadows.arguments_buffer(),
                self.point_shadows.arguments_offset(*cell),
                self.point_shadows.arguments_bytes(),
            );
        }
        {
            let mut compute =
                submission.timed_compute("cull", timings.map(|held| held.pass("cull")));
            let held = self.instance_buffer.buffer().clone();
            let instances = held.binding(0, held.size());
            if lighting {
                let group = self.cluster_group(
                    u64::from(point_light_count) * POINT_LIGHT_BYTES,
                    cluster_bytes,
                );
                let workgroups = [cluster_x * cluster_y, LIGHT_SLICES, 1];
                compute.dispatch(&self.cluster_append, &group, workgroups);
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
            };
            let depth_cull = hzb.current_cull(
                &self.depth_cull,
                &self.hzb_sampler,
                instances,
                groups::bases_binding(&self.batch_bases, base_bytes),
                depth_target,
            );
            compute.dispatch(&self.depth_cull, &depth_cull, workgroups);
            for cascade in 0..CASCADE_COUNT {
                if !plan.cascade(cascade as usize) {
                    continue;
                }
                let target = shadow_target(
                    ShadowTarget {
                        views: &self.shadow_views,
                        visible: &self.shadow_visible,
                        arguments: &self.shadow_arguments,
                        rest_visible: &self.shadow_rest_visible,
                        rest_arguments: &self.shadow_rest_arguments,
                        span: self.shadow_span,
                        statistics: &self.statistics,
                    },
                    Phase::Occluder,
                    cascade,
                    slots,
                    argument_bytes,
                );
                let group = self
                    .cascade_hzb
                    .as_mut()
                    .expect("a shadowed frame owns its cascade pyramids")
                    .cull(
                        cascade,
                        &self.shadow_occluder,
                        &self.hzb_sampler,
                        instances,
                        groups::bases_binding(&self.batch_bases, base_bytes),
                        target,
                    );
                compute.dispatch(&self.shadow_occluder, &group, workgroups);
            }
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
            self.cluster_view = Some(cluster_view);
            self.cluster_lights.clear();
            self.cluster_lights.extend_from_slice(points);
        }
        let geometry_scene = self.geometry_group();
        let draw_scene = self.lit_group(probe_count);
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
        let depth_view_group = self.depth_view_group(slots);
        let mut occluder_views: [Option<BindGroup>; CASCADE_COUNT as usize] =
            std::array::from_fn(|_| None);
        let mut remainder_views: [Option<BindGroup>; CASCADE_COUNT as usize] =
            std::array::from_fn(|_| None);
        for cascade in 0..CASCADE_COUNT {
            if !plan.cascade(cascade as usize) {
                continue;
            }
            occluder_views[cascade as usize] =
                Some(self.cascade_view_group(Phase::Occluder, cascade, slots));
            remainder_views[cascade as usize] =
                Some(self.cascade_view_group(Phase::Remainder, cascade, slots));
        }
        self.cell_views.clear();
        self.cell_views.resize(
            (self.point_shadows.rows() * crate::abi::POINT_SHADOW_FACES) as usize,
            None,
        );
        for cell in plan.cells() {
            let group = self.cell_view_group(*cell);
            self.cell_views[*cell as usize] = Some(group);
        }
        let main_view_group = self.lit_view_group(slots);
        let pool_group = self.pool_group();
        crate::frame::runs(
            batches,
            |at, _| at < depth_batches as usize,
            &mut self.opaque_runs,
        );
        crate::frame::runs(batches, |_, _| true, &mut self.all_runs);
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
                            geometry_scene.clone(),
                            self.page_tables[run.page as usize]
                                .clone()
                                .expect("a drawn run names a page its tables hold"),
                            depth_view_group.clone(),
                            pool_group.clone(),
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
            scene_depth,
            &self.hzb_sampler,
            timings,
        );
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
                groups::bases_binding(&self.batch_bases, base_bytes),
                CullTarget {
                    view: self.views.binding(0, VIEW_BYTES),
                    visible: self
                        .main_visible
                        .buffer()
                        .binding(0, u64::from(slots).max(1) * INDEX_BYTES),
                    arguments: self.main_arguments.buffer().binding(0, argument_bytes),
                    statistics: self.statistics.region(STATISTICS_DRAW),
                },
            );
            compute.dispatch(&self.cull, &main_cull, workgroups);
        }
        if plan.any_cascade() {
            let clear_draw = Draw::new(&self.shadow_clear, &[], CLEAR_VERTICES);
            submission.render(
                Pass::depth_keep("shadow", &self.shadow_map)
                    .timed(timings.map(|held| held.pass("shadow"))),
                |render| {
                    for cascade in 0..CASCADE_COUNT {
                        if !plan.cascade(cascade as usize) {
                            continue;
                        }
                        let viewport = cascade_viewport(&cascades[cascade as usize], shadow_atlas);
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
                                        geometry_scene.clone(),
                                        self.page_tables[run.page as usize]
                                            .clone()
                                            .expect("a drawn run names a page its tables hold"),
                                        occluder_views[cascade as usize]
                                            .clone()
                                            .expect("a planned cascade holds its occluder view"),
                                        pool_group.clone(),
                                    ],
                                    self.meshes.index_binding(),
                                    self.shadow_arguments.buffer().binding(
                                        u64::from(cascade) * self.shadow_span
                                            + u64::from(run.start) * ARGUMENT_BYTES,
                                        u64::from(run.count) * ARGUMENT_BYTES,
                                    ),
                                    run.count,
                                )
                                .viewport(viewport),
                            );
                        }
                    }
                },
            );
            for cascade in 0..CASCADE_COUNT {
                if !plan.cascade(cascade as usize) {
                    continue;
                }
                self.cascade_hzb
                    .as_mut()
                    .expect("a shadowed frame owns its cascade pyramids")
                    .build(
                        submission,
                        cascade,
                        HzbPipelines {
                            base: &self.hzb_base,
                            reduce: &self.hzb_reduce,
                        },
                        &self.shadow_map,
                        &self.hzb_sampler,
                        timings,
                    );
            }
            {
                let mut compute = submission.timed_compute(
                    "shadow visibility",
                    timings.map(|held| held.pass("shadow visibility")),
                );
                let instances = groups::instances_binding(&self.instance_buffer);
                for cascade in 0..CASCADE_COUNT {
                    if !plan.cascade(cascade as usize) {
                        continue;
                    }
                    let target = shadow_target(
                        ShadowTarget {
                            views: &self.shadow_views,
                            visible: &self.shadow_visible,
                            arguments: &self.shadow_arguments,
                            rest_visible: &self.shadow_rest_visible,
                            rest_arguments: &self.shadow_rest_arguments,
                            span: self.shadow_span,
                            statistics: &self.statistics,
                        },
                        Phase::Remainder,
                        cascade,
                        slots,
                        argument_bytes,
                    );
                    let group = self
                        .cascade_hzb
                        .as_mut()
                        .expect("a shadowed frame owns its cascade pyramids")
                        .cull(
                            cascade,
                            &self.shadow_remainder,
                            &self.hzb_sampler,
                            instances,
                            groups::bases_binding(&self.batch_bases, base_bytes),
                            target,
                        );
                    compute.dispatch(&self.shadow_remainder, &group, workgroups);
                }
            }
            submission.render(
                Pass::depth_keep("shadow remainder", &self.shadow_map)
                    .timed(timings.map(|held| held.pass("shadow remainder"))),
                |render| {
                    for cascade in 0..CASCADE_COUNT {
                        if !plan.cascade(cascade as usize) {
                            continue;
                        }
                        let viewport = cascade_viewport(&cascades[cascade as usize], shadow_atlas);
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
                                        geometry_scene.clone(),
                                        self.page_tables[run.page as usize]
                                            .clone()
                                            .expect("a drawn run names a page its tables hold"),
                                        remainder_views[cascade as usize]
                                            .clone()
                                            .expect("a planned cascade holds its remainder view"),
                                        pool_group.clone(),
                                    ],
                                    self.meshes.index_binding(),
                                    self.shadow_rest_arguments.buffer().binding(
                                        u64::from(cascade) * self.shadow_span
                                            + u64::from(run.start) * ARGUMENT_BYTES,
                                        u64::from(run.count) * ARGUMENT_BYTES,
                                    ),
                                    run.count,
                                )
                                .viewport(viewport),
                            );
                        }
                    }
                },
            );
        }
        if plan.any_cell() {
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
                                        geometry_scene.clone(),
                                        self.page_tables[run.page as usize]
                                            .clone()
                                            .expect("a drawn run names a page its tables hold"),
                                        self.cell_views[cell as usize]
                                            .clone()
                                            .expect("a planned cell holds its view group"),
                                        pool_group.clone(),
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
        let line = self.line_group.clone();
        let sky_groups = self.sky_groups();
        self.transparency.prepare(submission);
        submission.render(
            Pass::new(
                "forward",
                self.post.hdr(),
                [clear[0], clear[1], clear[2], 0.0],
            )
            .cleared(self.temporality.target(), [0.0, 0.0, 0.0, 0.0])
            .depth(scene_depth, DepthOps::KEEP)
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
                            draw_scene.clone(),
                            self.page_tables[run.page as usize]
                                .clone()
                                .expect("a drawn run names a page its tables hold"),
                            main_view_group.clone(),
                            pool_group.clone(),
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
            self.point_shadows.redrawn(*cell, frame);
        }
        self.shadow_plan = plan;
    }
}

struct ShadowTarget<'a> {
    views: &'a GpuBuffer,
    visible: &'a Growing,
    arguments: &'a Growing,
    rest_visible: &'a Growing,
    rest_arguments: &'a Growing,
    span: u64,
    statistics: &'a Statistics,
}

fn shadow_target<'a>(
    buffers: ShadowTarget<'a>,
    phase: Phase,
    cascade: u32,
    slots: u32,
    argument_bytes: u64,
) -> CullTarget<'a> {
    let ShadowTarget {
        views,
        visible,
        arguments,
        rest_visible,
        rest_arguments,
        span,
        statistics,
    } = buffers;
    let cascade_base = u64::from(cascade) * u64::from(slots) * INDEX_BYTES;
    let extent = u64::from(slots).max(1) * INDEX_BYTES;
    let target = CullTarget {
        view: views.binding(u64::from(phase.record(cascade)) * VIEW_BYTES, VIEW_BYTES),
        visible: visible.buffer().binding(cascade_base, extent),
        arguments: arguments
            .buffer()
            .binding(u64::from(cascade) * span, argument_bytes),
        statistics: statistics.region(STATISTICS_CASCADE + cascade),
    };
    match phase {
        Phase::Occluder => target,
        Phase::Remainder => CullTarget {
            visible: rest_visible.buffer().binding(cascade_base, extent),
            arguments: rest_arguments
                .buffer()
                .binding(u64::from(cascade) * span, argument_bytes),
            ..target
        },
    }
}

fn cascade_viewport(cascade: &Cascade, atlas: u32) -> Viewport {
    let extent = atlas as f32;
    Viewport::new(
        cascade.atlas_origin.x * extent,
        cascade.atlas_origin.y * extent,
        cascade.atlas_scale * extent,
        cascade.atlas_scale * extent,
    )
}
