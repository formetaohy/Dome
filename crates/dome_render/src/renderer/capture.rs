use super::*;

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

    pub(super) fn capture(
        &mut self,
        probe: Option<Probe>,
        inputs: &CaptureInputs<'_>,
        travel: &Travel,
        rotation: Mat4,
        intensity: f32,
    ) {
        let Some(slot) = self.captures.free() else {
            return;
        };
        let Some(probe) = probe else {
            return;
        };
        let radius = probe.transform.scale.length();
        let shadow = shadow::probe(probe.transform.translation, radius, travel, radius);
        self.captures.prepare(&CaptureFrame {
            device: self.device.clone(),
            queue: self.queue.clone(),
            eye: probe.transform.translation,
            basis: probe.transform.rotation.normalize(),
            rotation,
            intensity,
            shadow,
            palette_base: self.palettes.posed(),
            records: inputs.records,
            instances: inputs.instances,
            slots: inputs.slots,
            points: inputs.points,
        });
        let mut submission = Submission::new(&self.device, "dome capture");
        if inputs.opaque > 0 {
            let hzb = self
                .hzb
                .as_ref()
                .expect("a captured scene culls against the depth pyramid of its frame");
            let instances = super::groups::instances_binding(&self.instance_buffer);
            let culled = inputs.instances.div_ceil(WORKGROUP);
            for view in 0..self.captures.view_count() {
                submission.clear(
                    self.captures.arguments_buffer(),
                    u64::from(view) * self.captures.argument_span_of(),
                    (inputs.records.len().max(1) as u64) * ARGUMENT_BYTES,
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
        if inputs.opaque > 0 && !inputs.points.is_empty() {
            let (offset, bytes) = self.captures.cluster_region();
            submission.clear(self.captures.lighting.buffer(), offset, bytes);
            let points = self.captures.point_lights();
            for face in 0..crate::abi::CUBE_FACES {
                let group = self.light_clusters.bind_group(
                    0,
                    &[
                        Binding::buffer(program::CLUSTER_VIEW, self.captures.view(face)),
                        Binding::buffer(program::CLUSTER_POINTS, points),
                        Binding::buffer(program::CLUSTER_GRID, self.captures.clusters(face)),
                    ],
                );
                submission.dispatch(
                    &self.light_clusters,
                    &group,
                    [
                        self.captures.cluster_columns() * self.captures.cluster_rows(),
                        LIGHT_SLICES,
                        1,
                    ],
                );
            }
        }
        let geometry_scene = self.geometry_group();
        let capture_scene = self.captured_group(inputs.probe_count);
        let pages = self.materials.page_count();
        let tables = (0..pages)
            .map(|page| self.page_group(page))
            .collect::<Vec<_>>();
        let face_view_groups = (0..crate::abi::CUBE_FACES)
            .map(|face| self.capture_view_group(face))
            .collect::<Vec<_>>();
        let face_sky_groups = (0..crate::abi::CUBE_FACES)
            .map(|face| self.capture_sky_group(face))
            .collect::<Vec<_>>();
        let shadow_view_group = self.capture_view_group(crate::capture::SHADOW_VIEW);
        let batch_groups = inputs
            .batches
            .iter()
            .map(|batch| self.batch_group(batch.id, batch.mesh))
            .collect::<Vec<_>>();
        let opaque = inputs.batches.len().min(inputs.opaque as usize);
        if opaque > 0 {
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
                                tables[batch.page as usize].clone(),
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
        self.captures.pool.reset(&mut submission);
        {
            let opaque = inputs.batches.len().min(inputs.opaque as usize);
            submission.render(
                Pass::new("capture atlas", &self.captures.atlas, [0.0, 0.0, 0.0, 1.0])
                    .depth(&self.captures.depth, DepthOps::CLEAR_STORED),
                |render| {
                    for face in 0..crate::abi::CUBE_FACES {
                        let viewport = Viewport::new(
                            (face * crate::capture::PROBE_RESOLUTION) as f32,
                            0.0,
                            crate::capture::PROBE_RESOLUTION as f32,
                            crate::capture::PROBE_RESOLUTION as f32,
                        );
                        let sky = [
                            face_sky_groups[face as usize].clone(),
                            self.sky_shade.clone(),
                        ];
                        render.draw(
                            Draw::new(&self.capture_sky, &sky, SKY_VERTICES).viewport(viewport),
                        );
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
                                        tables[batch.page as usize].clone(),
                                        face_view_groups[face as usize].clone(),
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
                                        tables[batch.page as usize].clone(),
                                        face_view_groups[face as usize].clone(),
                                        batch_groups[at].clone(),
                                    ],
                                    self.meshes.index_binding(geometry),
                                    self.captures.arguments(face, batch.id),
                                )
                                .viewport(viewport),
                            );
                        }
                    }
                },
            );
        }
        let resolve = [self.capture_resolve_data(), self.capture_resolve_source()];
        submission.render(
            Pass::new(
                "capture transparency",
                &self.captures.resolved,
                [0.0, 0.0, 0.0, 1.0],
            ),
            |render| {
                render.draw(Draw::new(&self.captures.resolve, &resolve, SKY_VERTICES));
            },
        );
        let panorama = self.captures.panorama(slot);
        let resolved = self.captures.resolved.clone();
        let convert = [self.conversion_group(), self.atlas_group(&resolved)];
        submission.render(
            Pass::new("capture panorama", &panorama, [0.0, 0.0, 0.0, 1.0]),
            |render| {
                render.draw(Draw::new(&self.captures.convert, &convert, 3));
            },
        );
        self.issue(
            submission
                .submit(&self.queue)
                .unwrap_or_else(|failure| panic!("{failure}")),
        );
        let sampler = self.shading.sampler().clone();
        let request = self.bake(&panorama, &sampler);
        let mut marker = probe.probe;
        marker.captured(probe.transform);
        self.damage.covered(probe.entity);
        self.captures.stamp(probe.entity);
        self.captures.begin(
            slot,
            crate::capture::Pending {
                entity: probe.entity,
                probe: marker,
                intensity: probe.environment.intensity,
                background: probe.environment.background,
                blend: probe.environment.blend,
                panorama,
                request,
            },
        );
    }

    pub(super) fn settle_captures(&mut self) {
        for slot in 0..self.captures.slot_count() {
            let baked = {
                let Some(pending) = self.captures.pending(slot) else {
                    continue;
                };
                let Some(job) = pending.request.job() else {
                    continue;
                };
                let baked = self.baker.take(job);
                if baked.is_some() {
                    pending.request.claim();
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
