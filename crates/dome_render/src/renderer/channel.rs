use super::*;

pub(super) struct ChannelFrame<'a> {
    pub(super) clear: [f32; 4],
    pub(super) frame: u64,
    pub(super) collection: &'a Collection<'a>,
    pub(super) cluster_bytes: u64,
    pub(super) cluster_counts_bytes: u64,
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
            cluster_counts_bytes,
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
            && !self
                .cluster
                .as_ref()
                .is_some_and(|(view, lights)| *view == cluster_view && lights == points);
        if lighting {
            submission.clear(self.cluster_counts.buffer(), 0, cluster_counts_bytes);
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
            let instances = groups::instances_binding(&self.instance_buffer);
            if lighting {
                let view = self.views.binding(2 * VIEW_BYTES, VIEW_BYTES);
                let points = self
                    .point_light
                    .buffer()
                    .binding(0, u64::from(point_light_count) * POINT_LIGHT_BYTES);
                let counts = self
                    .cluster_counts
                    .buffer()
                    .binding(0, cluster_counts_bytes);
                let tally = self
                    .cluster_tally
                    .binding(0, crate::statistics::REGION_BYTES);
                let group = self.cluster_count.bind_group(
                    0,
                    &[
                        Binding::buffer(program::CLUSTER_VIEW, view),
                        Binding::buffer(program::CLUSTER_POINTS, points),
                        Binding::buffer(program::CLUSTER_COUNTS, counts),
                        Binding::buffer(program::CLUSTER_STATS, tally),
                    ],
                );
                let workgroups = [cluster_x * cluster_y, LIGHT_SLICES, 1];
                compute.dispatch(&self.cluster_count, &group, workgroups);
                let counts = self
                    .cluster_counts
                    .buffer()
                    .binding(0, cluster_counts_bytes);
                let group = self.cluster_scan.bind_group(
                    0,
                    &[
                        Binding::buffer(program::SCAN_VIEW, view),
                        Binding::buffer(program::SCAN_COUNTS, counts),
                        Binding::buffer(
                            program::SCAN_RANGES,
                            self.cluster_ranges.buffer().binding(0, cluster_bytes),
                        ),
                        Binding::buffer(
                            program::SCAN_RESERVED,
                            self.cluster_reserved.binding(0, RESERVED_BYTES),
                        ),
                    ],
                );
                compute.dispatch(&self.cluster_scan, &group, [1, 1, 1]);
                let counts = self
                    .cluster_counts
                    .buffer()
                    .binding(0, cluster_counts_bytes);
                let group = self.cluster_scatter.bind_group(
                    0,
                    &[
                        Binding::buffer(program::SCATTER_VIEW, view),
                        Binding::buffer(program::SCATTER_POINTS, points),
                        Binding::buffer(program::SCATTER_COUNTS, counts),
                        Binding::buffer(
                            program::SCATTER_RANGES,
                            self.cluster_ranges.buffer().binding(0, cluster_bytes),
                        ),
                        Binding::buffer(
                            program::SCATTER_IDS,
                            self.cluster_ids.binding(0, CLUSTER_ARENA_BYTES),
                        ),
                        Binding::buffer(program::SCATTER_STATS, tally),
                    ],
                );
                compute.dispatch(&self.cluster_scatter, &group, workgroups);
            }
            let hzb = self
                .hzb
                .as_ref()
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
                let group = self
                    .cascade_hzb
                    .as_ref()
                    .expect("a shadowed frame owns its cascade pyramids")
                    .cull(
                        cascade,
                        &self.shadow_occluder,
                        &self.hzb_sampler,
                        instances,
                        groups::bases_binding(&self.batch_bases, base_bytes),
                        self.shadow_target(Phase::Occluder, cascade, slots, argument_bytes),
                    );
                compute.dispatch(&self.shadow_occluder, &group, workgroups);
            }
            for cell in plan.cells() {
                let cell = *cell;
                let group = self.cube_cull.bind_group(
                    0,
                    &[
                        Binding::buffer(program::CULL_VIEW, self.point_shadows.view(cell)),
                        Binding::buffer(program::CULL_INSTANCES, instances),
                        Binding::buffer(
                            program::CULL_VISIBLE,
                            self.point_shadows.visible_view(cell),
                        ),
                        Binding::buffer(
                            program::CULL_ARGUMENTS,
                            self.point_shadows.arguments_view(cell),
                        ),
                        Binding::buffer(
                            program::CULL_BASES,
                            groups::bases_binding(&self.batch_bases, base_bytes),
                        ),
                        Binding::buffer(
                            program::CULL_STATS,
                            self.statistics
                                .region(STATISTICS_CELL + cell / crate::abi::POINT_SHADOW_FACES),
                        ),
                    ],
                );
                compute.dispatch(&self.cube_cull, &group, workgroups);
            }
        }
        if lighting {
            self.cluster = Some((cluster_view, points.to_vec()));
        }
        let geometry_scene = self.geometry_group();
        let draw_scene = self.lit_group(probe_count);
        let mut tables = vec![None; self.materials.page_count() as usize];
        for batch in batches {
            let at = batch.page as usize;
            if tables[at].is_none() {
                tables[at] = Some(self.page_group(batch.page));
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
        let mut cell_view_groups: Vec<Option<BindGroup>> =
            vec![None; (self.point_shadows.rows() * crate::abi::POINT_SHADOW_FACES) as usize];
        for cell in plan.cells() {
            cell_view_groups[*cell as usize] = Some(self.cell_view_group(*cell));
        }
        let main_view_group = self.lit_view_group(slots);
        let pool_group = self.pool_group();
        let opaque_runs = crate::frame::runs(batches, |at, _| at < depth_batches as usize);
        let all_runs = crate::frame::runs(batches, |_, _| true);
        submission.render(
            Pass::depth_only("depth", scene_depth).timed(timings.map(|held| held.pass("depth"))),
            |render| {
                for run in &opaque_runs {
                    let pipeline = if run.two_sided {
                        &self.depth_two_sided
                    } else {
                        &self.depth
                    };
                    render.draw(Draw::indirect(
                        pipeline,
                        &[
                            geometry_scene.clone(),
                            tables[run.page as usize]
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
                .as_ref()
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
                        for run in &opaque_runs {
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
                                        tables[run.page as usize]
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
                    .as_ref()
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
                    let group = self
                        .cascade_hzb
                        .as_ref()
                        .expect("a shadowed frame owns its cascade pyramids")
                        .cull(
                            cascade,
                            &self.shadow_remainder,
                            &self.hzb_sampler,
                            instances,
                            groups::bases_binding(&self.batch_bases, base_bytes),
                            self.shadow_target(Phase::Remainder, cascade, slots, argument_bytes),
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
                        for run in &opaque_runs {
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
                                        tables[run.page as usize]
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
                        for run in &opaque_runs {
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
                                        tables[run.page as usize]
                                            .clone()
                                            .expect("a drawn run names a page its tables hold"),
                                        cell_view_groups[cell as usize]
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
                for run in &all_runs {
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
                            tables[run.page as usize]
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

    fn shadow_target(
        &self,
        phase: Phase,
        cascade: u32,
        slots: u32,
        argument_bytes: u64,
    ) -> CullTarget<'_> {
        let cascade_base = u64::from(cascade) * u64::from(slots) * INDEX_BYTES;
        let span = u64::from(slots).max(1) * INDEX_BYTES;
        let target = CullTarget {
            view: self
                .shadow_views
                .binding(u64::from(phase.record(cascade)) * VIEW_BYTES, VIEW_BYTES),
            visible: self.shadow_visible.buffer().binding(cascade_base, span),
            arguments: self
                .shadow_arguments
                .buffer()
                .binding(u64::from(cascade) * self.shadow_span, argument_bytes),
            statistics: self.statistics.region(STATISTICS_CASCADE + cascade),
        };
        match phase {
            Phase::Occluder => target,
            Phase::Remainder => CullTarget {
                visible: self
                    .shadow_rest_visible
                    .buffer()
                    .binding(cascade_base, span),
                arguments: self
                    .shadow_rest_arguments
                    .buffer()
                    .binding(u64::from(cascade) * self.shadow_span, argument_bytes),
                ..target
            },
        }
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
