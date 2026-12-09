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
            let stale = probe.stale(*transform) && !self.captures.claimed(entity, *transform);
            if !stale && !self.damage.pending(entity) {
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
        let instances = self
            .instance_buffer
            .buffer()
            .binding(0, u64::from(inputs.instances.max(1)) * INSTANCE_BYTES);
        if inputs.opaque > 0 {
            let hzb = self
                .hzb
                .as_ref()
                .expect("a captured scene culls against the depth pyramid of its frame");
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
        let materials = self
            .material_records
            .buffer()
            .binding(0, self.material_bytes());
        let palette = self.palettes.binding();
        let geometry_scene = crate::batch::geometry_scene(
            &self.shadow,
            &crate::batch::GeometryScene {
                palette,
                materials,
                instances,
            },
        );
        let capture_scene = crate::batch::draw_scene(
            &self.capture_draw,
            &crate::batch::DrawScene {
                light: self.light.binding(0, LIGHT_BYTES),
                cascades: self.captures.cascades(),
                materials,
                palette,
                heads: self.captures.heads_view(),
                nodes: self.captures.nodes(),
                settings: self.captures.settings_view(),
                probes: self.probes.record(inputs.probe_count),
                lighting: self.captures.lighting(),
                point_light: self.captures.point_lights(),
                instances,
                motion: self.captures.motion_view(),
                control: self.captures.control(),
            },
            &self.shading,
            (&self.captures.shadow, &self.captures.shadow_sampler),
            (self.point_shadows.atlas(), self.point_shadows.sampler()),
            (self.probes.textures(), self.probes.samplers()),
        );
        let pages = self.materials.page_count();
        let tables = (0..pages)
            .map(|page| {
                crate::batch::table(
                    &self.capture_draw,
                    self.materials.textures(page),
                    self.materials.samplers(page),
                )
            })
            .collect::<Vec<_>>();
        let face_view_groups = (0..crate::abi::CUBE_FACES)
            .map(|face| {
                crate::batch::view_group(
                    &self.capture_draw,
                    self.captures.view(face),
                    self.captures.visible_view(face),
                )
            })
            .collect::<Vec<_>>();
        let shadow_view_group = crate::batch::view_group(
            &self.shadow,
            self.captures.view(crate::capture::SHADOW_VIEW),
            self.captures.visible_view(crate::capture::SHADOW_VIEW),
        );
        let batch_groups = inputs
            .batches
            .iter()
            .map(|batch| crate::batch::batch_group(&self.shadow, &self.meshes, batch.mesh))
            .collect::<Vec<_>>();
        if inputs.opaque > 0 {
            submission.render(
                Pass::depth_only("capture shadow", &self.captures.shadow),
                |render| {
                    for (at, batch) in inputs
                        .batches
                        .iter()
                        .enumerate()
                        .take(inputs.opaque as usize)
                    {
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
        {
            let opaque = inputs.batches.len().min(inputs.opaque as usize);
            submission.render(
                Pass::new("capture atlas", &self.captures.atlas, [0.0, 0.0, 0.0, 1.0])
                    .depth(&self.captures.depth, DepthOps::CLEAR),
                |render| {
                    for face in 0..crate::abi::CUBE_FACES {
                        let viewport = Viewport::new(
                            (face * crate::capture::PROBE_RESOLUTION) as f32,
                            0.0,
                            crate::capture::PROBE_RESOLUTION as f32,
                            crate::capture::PROBE_RESOLUTION as f32,
                        );
                        let sky = [
                            self.sky.bind_group(
                                0,
                                &[Binding::buffer(program::SKY_VIEW, self.captures.sky(face))],
                            ),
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
                    }
                },
            );
        }
        let convert = [
            self.captures.convert.bind_group(
                0,
                &[Binding::buffer(
                    program::CAPTURE_SETUP,
                    self.captures.setup(),
                )],
            ),
            self.captures.convert.bind_group(
                1,
                &[
                    Binding::texture(program::CAPTURE_ATLAS, &self.captures.atlas),
                    Binding::sampler(program::CAPTURE_SAMPLER, &self.captures.sampler),
                ],
            ),
        ];
        let panorama = self.captures.panorama(&self.device);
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
        self.captures.begin(crate::capture::Pending {
            entity: probe.entity,
            probe: marker,
            intensity: probe.environment.intensity,
            background: probe.environment.background,
            blend: probe.environment.blend,
            panorama,
            request,
        });
    }

    pub(super) fn settle_captures(&mut self) {
        let baked = {
            let Some(request) = self
                .captures
                .pending_mut()
                .map(|pending| &mut pending.request)
            else {
                return;
            };
            let Some(job) = request.job() else {
                return;
            };
            let baked = self.baker.take(job);
            if baked.is_some() {
                request.claim();
            }
            baked
        };
        let Some(baked) = baked else {
            return;
        };
        self.captures.settle(baked, self.shading.sampler());
    }
}
