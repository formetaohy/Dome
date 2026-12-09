use super::*;

pub(super) struct ChannelFrame<'a> {
    pub(super) clear: [f32; 4],
    pub(super) collection: &'a Collection<'a>,
    pub(super) cluster_bytes: u64,
    pub(super) cluster_x: u32,
    pub(super) cluster_y: u32,
    pub(super) cluster_view: ViewRecord,
    pub(super) sky: bool,
    pub(super) depth_history: bool,
    pub(super) probe_count: u32,
    pub(super) depth: Texture,
    pub(super) cascades: [Cascade; CASCADE_COUNT as usize],
    pub(super) cascade_side: u32,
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
            collection,
            cluster_bytes,
            cluster_x,
            cluster_y,
            cluster_view,
            sky,
            depth_history,
            probe_count,
            depth,
            cascades,
            cascade_side,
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
            submission.clear(self.lighting.buffer(), 0, cluster_bytes);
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
        let reallocated = self.upload(&collection.uploads, records, slots);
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
        for index in 0..self.point_shadows.cells().len() {
            let cell = self.point_shadows.cells()[index];
            if self.point_shadows.dirty(cell) {
                plan.mark_cell(index);
            }
        }
        let instances = self
            .instance_buffer
            .buffer()
            .binding(0, self.instance_buffer.buffer().size());
        let buffers = self
            .batch_bases
            .buffer()
            .binding(0, (records.len().max(1) as u64) * BATCH_BYTES);
        let workgroups = [total.div_ceil(WORKGROUP), 1, 1];
        submission.clear(
            self.depth_arguments.buffer(),
            0,
            records.len().max(1) as u64 * ARGUMENT_BYTES,
        );
        for cascade in 0..CASCADE_COUNT {
            if plan.cascade(cascade as usize) {
                submission.clear(
                    self.shadow_arguments.buffer(),
                    u64::from(cascade) * self.shadow_span,
                    argument_bytes,
                );
            }
        }
        for index in 0..plan.cells().len() {
            let cell = self.point_shadows.cells()[plan.cells()[index] as usize];
            submission.clear(
                self.point_shadows.arguments_buffer(),
                u64::from(cell) * self.point_shadows.argument_span(),
                argument_bytes,
            );
        }
        {
            let mut compute =
                submission.timed_compute("cull", timings.map(|held| held.pass("cull")));
            if lighting {
                let group = self.light_clusters.bind_group(
                    0,
                    &[
                        Binding::buffer(
                            program::CLUSTER_VIEW,
                            self.views.binding(2 * VIEW_BYTES, VIEW_BYTES),
                        ),
                        Binding::buffer(
                            program::CLUSTER_POINTS,
                            self.point_light
                                .buffer()
                                .binding(0, u64::from(point_light_count) * POINT_LIGHT_BYTES),
                        ),
                        Binding::buffer(
                            program::CLUSTER_GRID,
                            self.lighting.buffer().binding(0, cluster_bytes),
                        ),
                    ],
                );
                compute.dispatch(
                    &self.light_clusters,
                    &group,
                    [cluster_x * cluster_y, LIGHT_SLICES, 1],
                );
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
                    .binding(0, u64::from(slots) * INDEX_BYTES),
                arguments: self.depth_arguments.buffer().binding(0, argument_bytes),
            };
            let depth_cull = if depth_history {
                hzb.history_cull(
                    &self.cull,
                    &self.hzb_sampler,
                    instances,
                    buffers,
                    depth_target,
                )
            } else {
                hzb.current_cull(
                    &self.cull,
                    &self.hzb_sampler,
                    instances,
                    buffers,
                    depth_target,
                )
            };
            compute.dispatch(&self.cull, &depth_cull, workgroups);
            for cascade in 0..CASCADE_COUNT {
                if !plan.cascade(cascade as usize) {
                    continue;
                }
                let group = hzb.current_cull(
                    &self.cull,
                    &self.hzb_sampler,
                    instances,
                    buffers,
                    CullTarget {
                        view: self
                            .shadow_views
                            .binding(u64::from(cascade) * VIEW_BYTES, VIEW_BYTES),
                        visible: self.shadow_visible.buffer().binding(
                            u64::from(cascade) * u64::from(slots) * INDEX_BYTES,
                            u64::from(slots) * INDEX_BYTES,
                        ),
                        arguments: self
                            .shadow_arguments
                            .buffer()
                            .binding(u64::from(cascade) * self.shadow_span, argument_bytes),
                    },
                );
                compute.dispatch(&self.cull, &group, workgroups);
            }
            for index in 0..plan.cells().len() {
                let at = plan.cells()[index] as usize;
                let cell = self.point_shadows.cells()[at];
                let group = hzb.current_cull(
                    &self.cull,
                    &self.hzb_sampler,
                    instances,
                    buffers,
                    CullTarget {
                        view: self.point_shadows.view(cell),
                        visible: self.point_shadows.visible_view(cell),
                        arguments: self.point_shadows.argument_view(cell),
                    },
                );
                compute.dispatch(&self.cull, &group, workgroups);
            }
        }
        if lighting {
            self.cluster = Some((cluster_view, points.to_vec()));
        }
        let materials_binding = self
            .material_records
            .buffer()
            .binding(0, self.material_bytes());
        let palette = self.palettes.binding();
        let geometry_scene = crate::batch::geometry_scene(
            &self.depth,
            &crate::batch::GeometryScene {
                palette,
                materials: materials_binding,
                instances,
            },
        );
        let draw_scene = crate::batch::draw_scene(
            &self.draw,
            &crate::batch::DrawScene {
                light: self.light.binding(0, LIGHT_BYTES),
                cascades: self
                    .cascades
                    .binding(0, u64::from(CASCADE_COUNT) * CASCADE_BYTES),
                materials: materials_binding,
                palette,
                heads: self.transparency.heads(),
                nodes: self.transparency.nodes(),
                settings: self.transparency.settings(),
                probes: self.probes.record(probe_count),
                lighting: self.lighting.buffer().binding(0, self.lighting_capacity),
                point_light: self
                    .point_light
                    .buffer()
                    .binding(0, self.point_light.buffer().size()),
                instances,
                motion: self.temporality.record(),
                control: self.transparency.control(),
            },
            &self.shading,
            (&self.shadow_map, &self.shadow_sampler),
            (self.point_shadows.atlas(), self.point_shadows.sampler()),
            (self.probes.textures(), self.probes.samplers()),
        );
        let pages = self.materials.page_count();
        let tables = (0..pages)
            .map(|page| {
                crate::batch::table(
                    &self.depth,
                    self.materials.textures(page),
                    self.materials.samplers(page),
                )
            })
            .collect::<Vec<_>>();
        let visible_bytes = u64::from(slots.max(1)) * INDEX_BYTES;
        let depth_view_group = crate::batch::view_group(
            &self.depth,
            self.views.binding(VIEW_BYTES, VIEW_BYTES),
            self.depth_visible.buffer().binding(0, visible_bytes),
        );
        let cascade_view_groups = (0..CASCADE_COUNT)
            .map(|cascade| {
                crate::batch::view_group(
                    &self.depth,
                    self.shadow_views
                        .binding(u64::from(cascade) * VIEW_BYTES, VIEW_BYTES),
                    self.shadow_visible.buffer().binding(
                        u64::from(cascade) * u64::from(slots) * INDEX_BYTES,
                        visible_bytes,
                    ),
                )
            })
            .collect::<Vec<_>>();
        let cell_view_groups = self
            .point_shadows
            .cells()
            .iter()
            .map(|cell| {
                crate::batch::view_group(
                    &self.depth,
                    self.point_shadows.view(*cell),
                    self.point_shadows.visible_view(*cell),
                )
            })
            .collect::<Vec<_>>();
        let main_view_group = crate::batch::view_group(
            &self.draw,
            self.views.binding(0, VIEW_BYTES),
            self.main_visible.buffer().binding(0, visible_bytes),
        );
        let batch_groups = batches
            .iter()
            .map(|batch| crate::batch::batch_group(&self.depth, &self.meshes, batch.mesh))
            .collect::<Vec<_>>();
        let batched = |at: usize, batch: &Batch| {
            [
                batch_groups[at].clone(),
                tables[batch.page as usize].clone(),
            ]
        };
        submission.render(
            Pass::depth_only("depth", scene_depth).timed(timings.map(|held| held.pass("depth"))),
            |render| {
                for (at, batch) in batches.iter().enumerate().take(depth_batches as usize) {
                    let pipeline = if batch.two_sided {
                        &self.depth_two_sided
                    } else {
                        &self.depth
                    };
                    let [batch_group, table] = batched(at, batch);
                    render.draw(Draw::indirect(
                        pipeline,
                        &[
                            geometry_scene.clone(),
                            table,
                            depth_view_group.clone(),
                            batch_group,
                        ],
                        self.meshes.index_binding(self.meshes.geometry(batch.mesh)),
                        self.depth_arguments
                            .buffer()
                            .binding(u64::from(batch.id) * ARGUMENT_BYTES, ARGUMENT_BYTES),
                    ));
                }
            },
        );
        let hzb = self
            .hzb
            .as_mut()
            .expect("a rendered frame owns its depth pyramid");
        hzb.build(
            submission,
            &self.hzb_base,
            &self.hzb_reduce,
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
            let main_cull = hzb.current_cull(
                &self.cull,
                &self.hzb_sampler,
                instances,
                buffers,
                CullTarget {
                    view: self.views.binding(0, VIEW_BYTES),
                    visible: self
                        .main_visible
                        .buffer()
                        .binding(0, u64::from(slots) * INDEX_BYTES),
                    arguments: self.main_arguments.buffer().binding(0, argument_bytes),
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
                        let viewport = cascade_viewport(cascade, cascade_side);
                        render.draw(clear_draw.viewport(viewport));
                        for (at, batch) in batches.iter().enumerate().take(depth_batches as usize) {
                            let pipeline = if batch.two_sided {
                                &self.shadow_two_sided
                            } else {
                                &self.shadow
                            };
                            let [batch_group, table] = batched(at, batch);
                            render.draw(
                                Draw::indirect(
                                    pipeline,
                                    &[
                                        geometry_scene.clone(),
                                        table,
                                        cascade_view_groups[cascade as usize].clone(),
                                        batch_group,
                                    ],
                                    self.meshes.index_binding(self.meshes.geometry(batch.mesh)),
                                    self.shadow_arguments.buffer().binding(
                                        u64::from(cascade) * self.shadow_span
                                            + u64::from(batch.id) * ARGUMENT_BYTES,
                                        ARGUMENT_BYTES,
                                    ),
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
            let opaque = depth_batches as usize;
            let cells = self.point_shadows.cells();
            submission.render(
                Pass::depth_keep("point-shadow", self.point_shadows.atlas())
                    .timed(timings.map(|held| held.pass("point-shadow"))),
                |render| {
                    for index in 0..plan.cells().len() {
                        let at = plan.cells()[index] as usize;
                        let cell = cells[at];
                        let viewport = self.point_shadows.viewport(cell);
                        render.draw(clear_draw.viewport(viewport));
                        for (slot, batch) in batches.iter().enumerate().take(opaque) {
                            let pipeline = if batch.two_sided {
                                &self.shadow_two_sided
                            } else {
                                &self.shadow
                            };
                            let [batch_group, table] = batched(slot, batch);
                            render.draw(
                                Draw::indirect(
                                    pipeline,
                                    &[
                                        geometry_scene.clone(),
                                        table,
                                        cell_view_groups[at].clone(),
                                        batch_group,
                                    ],
                                    self.meshes.index_binding(self.meshes.geometry(batch.mesh)),
                                    self.point_shadows.arguments(cell, batch.id),
                                )
                                .viewport(viewport),
                            );
                        }
                    }
                },
            );
        }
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
                for (at, batch) in batches.iter().enumerate() {
                    let pipeline = match (batch.blended, batch.two_sided) {
                        (false, false) => &self.draw,
                        (false, true) => &self.draw_two_sided,
                        (true, false) => &self.transparent_draw,
                        (true, true) => &self.transparent_draw_two_sided,
                    };
                    let [batch_group, table] = batched(at, batch);
                    render.draw(Draw::indirect(
                        pipeline,
                        &[
                            draw_scene.clone(),
                            table,
                            main_view_group.clone(),
                            batch_group,
                        ],
                        self.meshes.index_binding(self.meshes.geometry(batch.mesh)),
                        self.main_arguments
                            .buffer()
                            .binding(u64::from(batch.id) * ARGUMENT_BYTES, ARGUMENT_BYTES),
                    ));
                }
                if sky {
                    render.draw(Draw::new(&self.sky, &self.sky_groups, SKY_VERTICES));
                }
                if !self.line_groups.is_empty() {
                    render.draw(Draw::new(
                        &self.line_pipeline,
                        &self.line_groups,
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
        for index in 0..plan.cells().len() {
            let cell = self.point_shadows.cells()[plan.cells()[index] as usize];
            self.point_shadows.redrawn(cell);
        }
        self.shadow_plan = plan;
    }
}

fn cascade_viewport(cascade: u32, side: u32) -> Viewport {
    Viewport::new(
        (cascade % SHADOW_ATLAS_COLUMNS) as f32 * side as f32,
        (cascade / SHADOW_ATLAS_COLUMNS) as f32 * side as f32,
        side as f32,
        side as f32,
    )
}
