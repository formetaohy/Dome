use super::*;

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
            if world.contains::<Hidden>(entity) {
                continue;
            }
            let Some(transform) = world.get::<Transform>(entity) else {
                continue;
            };
            let Some(environment) = world.get::<Environment>(entity) else {
                continue;
            };
            if self.captures.in_flight(entity) {
                continue;
            }
            if !probe.stale(*transform) && !self.damage.pending(entity) {
                continue;
            }
            let age = self.captures.age_of(entity).unwrap_or(0);
            let candidate = (
                age,
                entity,
                Probe {
                    entity,
                    transform: *transform,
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
    ) -> Option<CaptureBake> {
        if let Some(probe) = probe {
            let absorbed = self.damage.absorbed(probe.entity);
            self.captures.begin(probe, absorbed);
        }
        let slot = self.captures.next_face()?;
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
    ) -> Option<CaptureBake> {
        let face = self.captures.face(slot);
        let shadowed = self.captures.shadowed(slot);
        let (entity, transform) = {
            let probe = self.captures.probe(slot);
            (probe.entity, probe.transform)
        };
        let radius = transform.scale.length();
        let shadow = shadow::probe(transform.translation, radius, travel, radius);
        self.captures.prepare(&CaptureFrame {
            device: self.device.clone(),
            queue: self.queue.clone(),
            eye: transform.translation,
            basis: transform.rotation.normalize(),
            rotation,
            intensity,
            shadow,
            palette_base: self.palettes.posed(),
            records: inputs.records,
            instances: inputs.instances,
            slots: inputs.slots,
            points: inputs.points,
        });
        let argument_bytes = (inputs.records.len().max(1) as u64) * ARGUMENT_BYTES;
        if inputs.instances > 0 {
            let instances = super::groups::instances_binding(&self.instance_buffer);
            let culled = inputs.instances.div_ceil(WORKGROUP);
            let hzb = self
                .hzb
                .as_ref()
                .expect("a captured scene culls against the depth pyramid of its frame");
            for view in [face, crate::capture::SHADOW_VIEW] {
                if view == crate::capture::SHADOW_VIEW && !shadowed {
                    continue;
                }
                submission.clear(
                    self.captures.arguments_buffer(),
                    u64::from(view) * self.captures.argument_span_of(),
                    argument_bytes,
                );
                let group = hzb.current_cull(
                    &self.cull,
                    &self.hzb_sampler,
                    instances,
                    self.captures.bases(),
                    CullTarget {
                        view: self.captures.view(view),
                        visible: self.captures.visible_view(view),
                        arguments: self.captures.argument_view(view),
                        statistics: self.statistics.region(self.capture_statistics + view),
                    },
                );
                submission.dispatch(&self.cull, &group, [culled, 1, 1]);
            }
        }
        if inputs.instances > 0 && !inputs.points.is_empty() {
            let (offset, bytes) = self.captures.count_face(face);
            submission.clear(self.captures.cluster_counts.buffer(), offset, bytes);
            submission.clear(&self.captures.cluster_reserved, 0, RESERVED_BYTES);
            let points = self.captures.point_lights();
            let tally = self.statistics.region(self.capture_cluster_statistics);
            let group = self.cluster_count.bind_group(
                0,
                &[
                    Binding::buffer(program::CLUSTER_VIEW, self.captures.view(face)),
                    Binding::buffer(program::CLUSTER_POINTS, points),
                    Binding::buffer(program::CLUSTER_COUNTS, self.captures.counts(face)),
                    Binding::buffer(program::CLUSTER_STATS, tally),
                ],
            );
            let workgroups = [
                self.captures.cluster_columns() * self.captures.cluster_rows(),
                LIGHT_SLICES,
                1,
            ];
            submission.dispatch(&self.cluster_count, &group, workgroups);
            let group = self.cluster_scan.bind_group(
                0,
                &[
                    Binding::buffer(program::SCAN_VIEW, self.captures.view(face)),
                    Binding::buffer(program::SCAN_COUNTS, self.captures.counts(face)),
                    Binding::buffer(program::SCAN_RANGES, self.captures.face_ranges(face)),
                    Binding::buffer(program::SCAN_RESERVED, self.captures.reservation()),
                ],
            );
            submission.dispatch(&self.cluster_scan, &group, [1, 1, 1]);
            let group = self.cluster_scatter.bind_group(
                0,
                &[
                    Binding::buffer(program::SCATTER_VIEW, self.captures.view(face)),
                    Binding::buffer(program::SCATTER_POINTS, points),
                    Binding::buffer(program::SCATTER_COUNTS, self.captures.counts(face)),
                    Binding::buffer(program::SCATTER_RANGES, self.captures.face_ranges(face)),
                    Binding::buffer(program::SCATTER_IDS, self.captures.light_ids()),
                    Binding::buffer(program::SCATTER_STATS, tally),
                ],
            );
            submission.dispatch(&self.cluster_scatter, &group, workgroups);
        }
        let geometry_scene = self.geometry_group();
        let capture_scene = self.captured_group(inputs.probe_count);
        let mut tables = vec![None; self.materials.page_count() as usize];
        for batch in inputs.batches {
            let at = batch.page as usize;
            if tables[at].is_none() {
                tables[at] = Some(self.page_group(batch.page));
            }
        }
        let face_view_group = self.capture_view_group(face);
        let face_sky_group = self.capture_sky_group(face);
        let shadow_view_group = self.capture_view_group(crate::capture::SHADOW_VIEW);
        let batch_groups = inputs
            .batches
            .iter()
            .map(|batch| self.batch_group(batch.id, batch.mesh))
            .collect::<Vec<_>>();
        let opaque = inputs.batches.len().min(inputs.opaque as usize);
        if shadowed {
            submission.render(
                Pass::depth_only("capture shadow", &self.captures.shadow),
                |render| {
                    for (at, batch) in inputs.batches.iter().enumerate().take(opaque) {
                        let geometry = self.meshes.geometry(batch.mesh);
                        let pipeline = if batch.two_sided {
                            &self.shadow_two_sided
                        } else {
                            &self.shadow
                        };
                        render.draw(Draw::indirect(
                            pipeline,
                            &[
                                geometry_scene.clone(),
                                tables[batch.page as usize]
                                    .clone()
                                    .expect("a captured batch names a page its tables hold"),
                                shadow_view_group.clone(),
                                batch_groups[at].clone(),
                            ],
                            self.meshes.index_binding(geometry),
                            self.captures.shadow_arguments(batch.id),
                        ));
                    }
                },
            );
        }
        submission.clear(&self.captures.heads, 0, self.captures.heads.size());
        self.captures.pool.reset(submission);
        let viewport = crate::capture::face_viewport(face);
        let scissor = crate::capture::face_scissor(face);
        submission.render(
            Pass::keep("capture atlas", &self.captures.atlas)
                .depth(&self.captures.depth, DepthOps::KEEP),
            |render| {
                render.draw(Draw::new(&self.capture_clear, &[], CLEAR_VERTICES).scissor(scissor));
                let sky = [face_sky_group, self.sky_shade.clone()];
                render.draw(Draw::new(&self.capture_sky, &sky, SKY_VERTICES).viewport(viewport));
                for (at, batch) in inputs.batches.iter().enumerate().take(opaque) {
                    let geometry = self.meshes.geometry(batch.mesh);
                    let pipeline = if batch.two_sided {
                        &self.capture_draw_two_sided
                    } else {
                        &self.capture_draw
                    };
                    render.draw(
                        Draw::indirect(
                            pipeline,
                            &[
                                capture_scene.clone(),
                                tables[batch.page as usize]
                                    .clone()
                                    .expect("a captured batch names a page its tables hold"),
                                face_view_group.clone(),
                                batch_groups[at].clone(),
                            ],
                            self.meshes.index_binding(geometry),
                            self.captures.arguments(face, batch.id),
                        )
                        .viewport(viewport),
                    );
                }
                for (at, batch) in inputs.batches.iter().enumerate().skip(opaque) {
                    let geometry = self.meshes.geometry(batch.mesh);
                    let pipeline = if batch.two_sided {
                        &self.capture_blended_two_sided
                    } else {
                        &self.capture_blended
                    };
                    render.draw(
                        Draw::indirect(
                            pipeline,
                            &[
                                capture_scene.clone(),
                                tables[batch.page as usize]
                                    .clone()
                                    .expect("a captured batch names a page its tables hold"),
                                face_view_group.clone(),
                                batch_groups[at].clone(),
                            ],
                            self.meshes.index_binding(geometry),
                            self.captures.arguments(face, batch.id),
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
            return None;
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
        Some(CaptureBake {
            entity,
            slot,
            panorama,
        })
    }

    pub(super) fn settle_captures(&mut self) {
        for slot in 0..self.captures.slot_count() {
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
                let baked = self.baker.take(job);
                if baked.is_some() {
                    request.claim();
                }
                baked
            };
            let Some(baked) = baked else {
                continue;
            };
            self.captures.settle(slot, baked, self.shading.sampler());
        }
    }
}
