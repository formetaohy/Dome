use super::*;
use dome_gpu::Binding;

pub(super) struct CaptureBake {
    entity: Entity,
    slot: usize,
    panorama: Texture,
}

impl Renderer {
    pub(super) fn absorb_damage(&mut self, world: &mut World, collection: &Collection) {
        self.damage.absorb(
            world,
            collection.changed,
            (collection.entities, collection.spheres),
            &self.spheres,
        );
        self.spheres.clear();
        self.spheres.extend(
            collection
                .entities
                .iter()
                .copied()
                .zip(collection.spheres.iter().copied()),
        );
    }

    pub(super) fn stale_probe(&mut self, world: &World) -> Option<Probe> {
        self.captures.release_claims(world);
        self.captures.release_ages(world);
        let mut best: Option<(u64, Entity, Probe)> = None;
        for (entity, probe) in world.iter::<CaptureProbe>() {
            if world.contains::<EffectiveHidden>(entity) {
                continue;
            }
            let Some(transform) = world.get::<WorldTransform>(entity).map(|held| held.0) else {
                continue;
            };
            let Some(environment) = world.get::<Environment>(entity) else {
                continue;
            };
            if self.captures.in_flight(entity) {
                continue;
            }
            if !probe.stale(transform) && !self.damage.pending(entity) {
                continue;
            }
            let age = self.captures.age_of(entity).unwrap_or(0);
            let candidate = (
                age,
                entity,
                Probe {
                    entity,
                    transform,
                    probe: *probe,
                    environment: environment.clone(),
                },
            );
            if best.as_ref().is_none_or(|(held_age, held_entity, _)| {
                (candidate.0, candidate.1) < (*held_age, *held_entity)
            }) {
                best = Some(candidate);
            }
        }
        best.map(|(_, _, probe)| probe)
    }

    pub(super) fn captures_ready(&self) -> bool {
        self.captures.free().is_some() && self.captures.next_face().is_none()
    }

    pub(super) fn record_capture(
        &mut self,
        submission: &mut Submission,
        probe: Option<Probe>,
        inputs: &CaptureInputs<'_>,
        travel: &Travel,
        rotation: Mat4,
        intensity: f32,
    ) -> Result<Option<CaptureBake>, RenderFailure> {
        if let Some(probe) = probe {
            let absorbed = self.damage.absorbed(probe.entity);
            self.captures.begin(probe, absorbed);
        }
        let Some(slot) = self.captures.next_face() else {
            return Ok(None);
        };
        self.capture_face(submission, slot, inputs, travel, rotation, intensity)
    }

    pub(super) fn bake_capture(&mut self, bake: CaptureBake) {
        let settled = self.captures.damage_stamp(bake.slot) == self.damage.absorbed(bake.entity);
        let sampler = self.shading.sampler().clone();
        let request = self.bake(&bake.panorama, &sampler);
        self.captures.baked(bake.slot, request);
        if settled {
            self.damage.covered(bake.entity);
        }
        self.captures.stamp(bake.entity);
    }

    fn capture_face(
        &mut self,
        submission: &mut Submission,
        slot: usize,
        inputs: &CaptureInputs<'_>,
        travel: &Travel,
        rotation: Mat4,
        intensity: f32,
    ) -> Result<Option<CaptureBake>, RenderFailure> {
        let face = self.captures.face(slot);
        let shadowed = self.captures.shadowed(slot);
        let (entity, transform) = {
            let probe = self.captures.probe(slot);
            (probe.entity, probe.transform)
        };
        let radius = transform.extents().length();
        let mut shadow = shadow::probe(transform.translation(), radius, travel, radius);
        shadow.pages_x = crate::abi::PROBE_PAGES_X;
        shadow.base = probe_base(slot as u32);
        shadow.generation = probe_generation(&shadow.key);
        self.captures.prepare(&CaptureFrame {
            device: self.device.clone(),
            queue: self.queue.clone(),
            eye: transform.translation(),
            basis: transform.rotation(),
            rotation,
            intensity,
            shadow,
            palette_base: self.palettes.posed(),
            records: inputs.records,
            instances: inputs.instances,
            slots: inputs.slots,
            points: inputs.points,
            frame: inputs.frame,
        })?;
        let argument_bytes = (inputs.records.len().max(1) as u64) * ARGUMENT_BYTES;
        if inputs.instances > 0 {
            let instances = super::groups::instances_binding(&self.instance_buffer);
            let culled = inputs.instances.div_ceil(WORKGROUP);
            let hzb = self
                .hzb
                .as_mut()
                .expect("a captured scene culls against the depth pyramid of its frame");
            {
                let view = face;
                submission.clear(
                    self.captures.arguments_buffer(),
                    u64::from(view) * self.captures.argument_span_of(),
                    argument_bytes,
                );
                let group = hzb.current_cull(
                    &self.capture_cull,
                    &self.hzb_sampler,
                    instances,
                    self.captures.bases(),
                    CullTarget {
                        view: self.captures.view(view),
                        visible: self.captures.visible_view(view),
                        arguments: self.captures.argument_view(view),
                        statistics: self.statistics.region(self.capture_statistics + view),
                        lod: self
                            .lod_state
                            .buffer()
                            .binding(0, u64::from(inputs.slots.max(1)) * 4),
                        lod_counts: self.statistics.region(self.lod_statistics),
                        palette: self.palettes.binding(),
                    },
                );
                submission.dispatch(&self.capture_cull, &group, [culled, 1, 1]);
            }
        }
        if inputs.instances > 0 && !inputs.points.is_empty() {
            let (offset, bytes) = self.captures.face_clear(face);
            submission.clear(self.captures.cluster_ranges.buffer(), offset, bytes);
            submission.clear(&self.captures.cluster_reserved, 0, RESERVED_BYTES);
            let group = self.capture_cluster_group(face);
            let workgroups = [
                self.captures.cluster_columns() * self.captures.cluster_rows(),
                LIGHT_SLICES,
                1,
            ];
            submission.dispatch(&self.cluster_append, &group, workgroups);
        }
        let geometry_scene = self.geometry_group();
        let capture_scene = self.captured_group();
        self.page_tables.clear();
        self.page_tables
            .resize(self.materials.page_count() as usize, None);
        for batch in inputs.batches {
            let at = batch.page as usize;
            if self.page_tables[at].is_none() {
                let group = self.page_group(batch.page);
                self.page_tables[at] = Some(group);
            }
        }
        let face_view_group = self.capture_view_group(face);
        let face_sky_group = self.capture_sky_group(face);
        let opaque = inputs.batches.len().min(inputs.opaque as usize);
        let pool_group = self.pool_group();
        crate::frame::runs(inputs.batches, |at, _| at < opaque, &mut self.opaque_runs);
        crate::frame::runs(inputs.batches, |at, _| at >= opaque, &mut self.all_runs);
        if shadowed {
            let at = self.captures.shadow_at(slot) as usize;
            if at == 0 {
                self.vsm.prepare_probe(
                    &self.queue,
                    ProbePrepare {
                        slot: slot as u32,
                        cascade: &shadow,
                        statistics: self.capture_statistics + crate::capture::SHADOW_VIEW,
                        palette_base: self.palettes.posed(),
                        total: inputs.instances,
                        frame: inputs.frame,
                    },
                );
            }
            let instances = super::groups::instances_binding(&self.instance_buffer);
            let workgroups = [inputs.instances.div_ceil(WORKGROUP), 1, 1];
            if at == 0 {
                submission.clear(
                    self.captures.arguments_buffer(),
                    u64::from(crate::capture::SHADOW_VIEW) * self.captures.argument_span_of(),
                    argument_bytes,
                );
            }
            if at == 0 {
                let hzb = self
                    .hzb
                    .as_mut()
                    .expect("a captured scene culls against the depth pyramid of its frame");
                let group = hzb.current_cull(
                    &self.shadow_occluder,
                    &self.hzb_sampler,
                    instances,
                    self.captures.bases(),
                    CullTarget {
                        view: self.captures.view(crate::capture::SHADOW_VIEW),
                        visible: self.captures.visible_view(crate::capture::SHADOW_VIEW),
                        arguments: self.captures.argument_view(crate::capture::SHADOW_VIEW),
                        statistics: self
                            .statistics
                            .region(self.capture_statistics + crate::capture::SHADOW_VIEW),
                        lod: self.vsm.table_binding(),
                        lod_counts: self.statistics.region(self.lod_statistics),
                        palette: self.palettes.binding(),
                    },
                );
                let mut compute = submission.timed_compute("capture shadow cull", None);
                compute.dispatch(&self.shadow_occluder, &group, workgroups);
            }
            let clear_draw = Draw::new(&self.shadow_clear, &[], CLEAR_VERTICES);
            let tasks = self.vsm.probe_tasks();
            let end = (at + crate::abi::CAPTURE_SHADOW_BUDGET as usize).min(tasks.len());
            submission.render(
                Pass::depth_keep("capture shadow", self.vsm.depth()),
                |render| {
                    for (offset, task) in tasks[at..end].iter().enumerate() {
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
                                self.vsm.probe_page_view_binding(at + offset),
                                self.captures.visible_view(crate::capture::SHADOW_VIEW),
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
                                        geometry_scene.clone(),
                                        self.page_tables[run.page as usize]
                                            .clone()
                                            .expect("a captured run names a page its tables hold"),
                                        view_group.clone(),
                                        pool_group.clone(),
                                    ],
                                    self.meshes.index_binding(),
                                    self.captures.shadow_arguments(run.start, run.count),
                                    run.count,
                                )
                                .viewport(viewport),
                            );
                        }
                    }
                },
            );
            self.captures.advance_shadow(slot, end as u32);
            if end < tasks.len() {
                return Ok(None);
            }
            let blur = self.vsm.blur_tasks(self.vsm.probe_tasks());
            if !blur.is_empty() {
                self.write_blur_bounds(&blur);
                let mut compute = submission.timed_compute("capture shadow blur", None);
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
        submission.clear(&self.captures.heads, 0, self.captures.heads.size());
        let viewport = crate::capture::face_viewport(face);
        let scissor = crate::capture::face_scissor(face);
        submission.render(
            Pass::keep("capture atlas", &self.captures.atlas)
                .depth(&self.captures.depth, DepthOps::KEEP),
            |render| {
                render.draw(Draw::new(&self.capture_clear, &[], CLEAR_VERTICES).scissor(scissor));
                let sky = [face_sky_group, self.sky_shade.clone()];
                render.draw(Draw::new(&self.capture_sky, &sky, SKY_VERTICES).viewport(viewport));
                for run in &self.opaque_runs {
                    let pipeline = if run.two_sided {
                        &self.capture_draw_two_sided
                    } else {
                        &self.capture_draw
                    };
                    render.draw(
                        Draw::indirect(
                            pipeline,
                            &[
                                capture_scene.clone(),
                                self.page_tables[run.page as usize]
                                    .clone()
                                    .expect("a captured run names a page its tables hold"),
                                face_view_group.clone(),
                                pool_group.clone(),
                            ],
                            self.meshes.index_binding(),
                            self.captures.arguments(face, run.start, run.count),
                            run.count,
                        )
                        .viewport(viewport),
                    );
                }
                for run in &self.all_runs {
                    let pipeline = if run.two_sided {
                        &self.capture_blended_two_sided
                    } else {
                        &self.capture_blended
                    };
                    render.draw(
                        Draw::indirect(
                            pipeline,
                            &[
                                capture_scene.clone(),
                                self.page_tables[run.page as usize]
                                    .clone()
                                    .expect("a captured run names a page its tables hold"),
                                face_view_group.clone(),
                                pool_group.clone(),
                            ],
                            self.meshes.index_binding(),
                            self.captures.arguments(face, run.start, run.count),
                            run.count,
                        )
                        .viewport(viewport),
                    );
                }
            },
        );
        let resolve = [self.capture_resolve_data(), self.capture_resolve_source()];
        submission.render(
            Pass::keep("capture transparency", &self.captures.resolved),
            |render| {
                render.draw(
                    Draw::new(&self.captures.resolve, &resolve, SKY_VERTICES)
                        .scissor(crate::capture::face_scissor(face)),
                );
            },
        );
        self.captures.feedback(submission);
        self.captures.drawn_face(slot);
        if self.captures.face(slot) < crate::capture::CUBE_FACES {
            return Ok(None);
        }
        let panorama = self.captures.panorama(slot);
        let reach = self.captures.reach(slot);
        let resolved = self.captures.resolved.clone();
        let convert = [self.conversion_group(), self.atlas_group(&resolved)];
        submission.render(
            Pass::new("capture panorama", &panorama, [0.0, 0.0, 0.0, 1.0]).kept(&reach),
            |render| {
                render.draw(Draw::new(&self.captures.convert, &convert, 3));
            },
        );
        Ok(Some(CaptureBake {
            entity,
            slot,
            panorama,
        }))
    }

    pub(super) fn settle_captures_inner(&mut self, world: &World) -> Result<(), RenderFailure> {
        let mut remaining = crate::environment::IRRADIANCE_FRAME_BUDGET;
        for slot in 0..self.captures.slot_count() {
            let mut failure = None;
            let baked = {
                let Some(pending) = self.captures.pending(slot) else {
                    continue;
                };
                let Some(request) = pending.request.as_mut() else {
                    continue;
                };
                let Some(job) = request.job() else {
                    continue;
                };
                let (_, consumed) = self.baker.advance_capped(job, remaining);
                remaining = remaining.saturating_sub(consumed);
                match self.baker.take(job) {
                    Ok(baked) => {
                        if baked.is_some() {
                            request.claim();
                        }
                        baked
                    }
                    Err(error) => {
                        request.claim();
                        failure = Some(error);
                        None
                    }
                }
            };
            if let Some(error) = failure {
                self.captures.discard(slot);
                return Err(message_failure(
                    &self.device,
                    SubmitPoint::Capture,
                    error.to_string(),
                ));
            }
            let Some(baked) = baked else {
                continue;
            };
            if self.captures.matches(slot, world) {
                self.captures.settle(slot, baked, self.shading.sampler());
            } else {
                self.captures.discard(slot);
            }
        }
        Ok(())
    }
}
