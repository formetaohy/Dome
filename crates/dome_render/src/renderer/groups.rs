use super::*;
use dome_gpu::{BindGroup, Binding, BufferBinding, Resident};

pub(super) fn instances_binding(buffer: &Growing) -> BufferBinding<'_> {
    let held = buffer.buffer();
    held.binding(0, held.size())
}

pub(super) fn bases_binding(buffer: &Growing, bytes: u64) -> BufferBinding<'_> {
    buffer.buffer().binding(0, bytes)
}

pub(super) struct Slots {
    held: Vec<Resident>,
}

impl Slots {
    fn new() -> Self {
        Self { held: Vec::new() }
    }

    pub(super) fn forget_from(&mut self, from: u32) {
        self.held.truncate(from as usize);
    }

    pub(super) fn at(&mut self, index: u32) -> &mut Resident {
        let at = index as usize;
        if self.held.len() <= at {
            self.held.resize_with(at + 1, Resident::default);
        }
        &mut self.held[at]
    }
}

pub(super) struct Groups {
    geometry: Resident,
    lit: Resident,
    captured: Resident,
    pages: Slots,
    depth_view: Resident,
    lit_view: Resident,
    cascade_views: Slots,
    cell_views: Slots,
    capture_views: Slots,
    cube_cull: Slots,
    cluster: Resident,
    capture_cluster: Slots,
    pool: Resident,
    conversion: Resident,
    atlas: Resident,
    resolve_data: Resident,
    resolve_source: Resident,
    sky_view: Resident,
    capture_skies: Slots,
    lines: Resident,
}

impl Groups {
    pub(super) fn new() -> Self {
        Self {
            geometry: Resident::default(),
            lit: Resident::default(),
            captured: Resident::default(),
            pages: Slots::new(),
            depth_view: Resident::default(),
            lit_view: Resident::default(),
            cascade_views: Slots::new(),
            cell_views: Slots::new(),
            capture_views: Slots::new(),
            cube_cull: Slots::new(),
            cluster: Resident::default(),
            capture_cluster: Slots::new(),
            pool: Resident::default(),
            conversion: Resident::default(),
            atlas: Resident::default(),
            resolve_data: Resident::default(),
            resolve_source: Resident::default(),
            sky_view: Resident::default(),
            capture_skies: Slots::new(),
            lines: Resident::default(),
        }
    }
}

impl Renderer {
    pub(super) fn forget_pages(&mut self, pages: u32) {
        self.groups.pages.forget_from(pages);
    }

    pub(super) fn geometry_group(&mut self) -> BindGroup {
        let material_bytes = self.material_bytes();
        let entries = crate::batch::GeometryScene {
            palette: self.palettes.binding(),
            materials: self.material_records.buffer().binding(0, material_bytes),
            instances: instances_binding(&self.instance_buffer),
        }
        .entries();
        let layout = self.depth.group_layout(0);
        self.groups
            .geometry
            .resolve(layout, &entries, || self.depth.bind_group(0, &entries))
    }

    pub(super) fn lit_group(&mut self, probe_count: u32) -> BindGroup {
        let material_bytes = self.material_bytes();
        let scene = crate::batch::DrawScene {
            light: self.light.binding(0, LIGHT_BYTES),
            cascades: self
                .cascades
                .binding(0, u64::from(CASCADE_COUNT) * CASCADE_BYTES),
            materials: self.material_records.buffer().binding(0, material_bytes),
            palette: self.palettes.binding(),
            heads: self.transparency.heads(),
            nodes: self.transparency.nodes(),
            settings: self.transparency.settings(),
            probes: self.probes.record(probe_count),
            ranges: self
                .cluster_ranges
                .buffer()
                .binding(0, self.cluster_range_capacity),
            light_ids: self.cluster_ids.binding(0, CLUSTER_ARENA_BYTES),
            point_light: self
                .point_light
                .buffer()
                .binding(0, self.point_light.buffer().size()),
            instances: instances_binding(&self.instance_buffer),
            motion: self.temporality.record(),
            control: self.transparency.control(),
        };
        let entries = scene.entries(
            &self.shading,
            (&self.shadow_map, &self.shadow_sampler),
            (self.point_shadows.atlas(), self.point_shadows.sampler()),
            (self.probes.textures(), self.probes.samplers()),
        );
        let layout = self.draw.group_layout(0);
        self.groups
            .lit
            .resolve(layout, &entries, || self.draw.bind_group(0, &entries))
    }

    pub(super) fn captured_group(&mut self, probe_count: u32) -> BindGroup {
        let material_bytes = self.material_bytes();
        let scene = crate::batch::DrawScene {
            light: self.light.binding(0, LIGHT_BYTES),
            cascades: self.captures.cascades(),
            materials: self.material_records.buffer().binding(0, material_bytes),
            palette: self.palettes.binding(),
            heads: self.captures.heads_view(),
            nodes: self.captures.nodes(),
            settings: self.captures.settings_view(),
            probes: self.probes.record(probe_count),
            ranges: self.captures.ranges(),
            light_ids: self.captures.light_ids(),
            point_light: self.captures.point_lights(),
            instances: instances_binding(&self.instance_buffer),
            motion: self.captures.motion_view(),
            control: self.captures.control(),
        };
        let entries = scene.entries(
            &self.shading,
            (&self.captures.shadow, &self.captures.shadow_sampler),
            (self.point_shadows.atlas(), self.point_shadows.sampler()),
            (self.probes.textures(), self.probes.samplers()),
        );
        let layout = self.capture_draw.group_layout(0);
        self.groups.captured.resolve(layout, &entries, || {
            self.capture_draw.bind_group(0, &entries)
        })
    }

    pub(super) fn page_group(&mut self, page: u32) -> BindGroup {
        let entries = crate::batch::table_entries(
            self.materials.textures(page),
            self.materials.samplers(page),
        );
        let layout = self.depth.group_layout(1);
        let resident = self.groups.pages.at(page);
        resident.resolve(layout, &entries, || self.depth.bind_group(1, &entries))
    }

    pub(super) fn depth_view_group(&mut self, slots: u32) -> BindGroup {
        let bytes = u64::from(slots.max(1)) * INDEX_BYTES;
        let entries = crate::batch::view_entries(
            self.views.binding(0, VIEW_BYTES),
            self.depth_visible.buffer().binding(0, bytes),
        );
        let layout = self.depth.group_layout(2);
        self.groups
            .depth_view
            .resolve(layout, &entries, || self.depth.bind_group(2, &entries))
    }

    pub(super) fn lit_view_group(&mut self, slots: u32) -> BindGroup {
        let bytes = u64::from(slots.max(1)) * INDEX_BYTES;
        let entries = crate::batch::view_entries(
            self.views.binding(0, VIEW_BYTES),
            self.main_visible.buffer().binding(0, bytes),
        );
        let layout = self.draw.group_layout(2);
        self.groups
            .lit_view
            .resolve(layout, &entries, || self.draw.bind_group(2, &entries))
    }

    pub(super) fn cascade_view_group(
        &mut self,
        phase: Phase,
        cascade: u32,
        slots: u32,
    ) -> BindGroup {
        let bytes = u64::from(slots.max(1)) * INDEX_BYTES;
        let cascade_base = u64::from(cascade) * u64::from(slots) * INDEX_BYTES;
        let visible = match phase {
            Phase::Occluder => self.shadow_visible.buffer().binding(cascade_base, bytes),
            Phase::Remainder => self
                .shadow_rest_visible
                .buffer()
                .binding(cascade_base, bytes),
        };
        let record = u64::from(phase.record(cascade)) * VIEW_BYTES;
        let entries =
            crate::batch::view_entries(self.shadow_views.binding(record, VIEW_BYTES), visible);
        let layout = self.depth.group_layout(2);
        let at = phase.record(cascade);
        let resident = self.groups.cascade_views.at(at);
        resident.resolve(layout, &entries, || self.depth.bind_group(2, &entries))
    }

    pub(super) fn cell_view_group(&mut self, cell: u32) -> BindGroup {
        let entries = crate::batch::view_entries(
            self.point_shadows.view(cell),
            self.point_shadows.visible_view(cell),
        );
        let layout = self.depth.group_layout(2);
        let resident = self.groups.cell_views.at(cell);
        resident.resolve(layout, &entries, || self.depth.bind_group(2, &entries))
    }

    pub(super) fn capture_view_group(&mut self, view: u32) -> BindGroup {
        let entries =
            crate::batch::view_entries(self.captures.view(view), self.captures.visible_view(view));
        let layout = self.capture_draw.group_layout(2);
        let resident = self.groups.capture_views.at(view);
        resident.resolve(layout, &entries, || {
            self.capture_draw.bind_group(2, &entries)
        })
    }

    pub(super) fn cluster_group(&mut self, point_bytes: u64, cluster_bytes: u64) -> BindGroup {
        let entries = [
            Binding::buffer(
                program::CLUSTER_VIEW,
                self.views.binding(2 * VIEW_BYTES, VIEW_BYTES),
            ),
            Binding::buffer(
                program::CLUSTER_POINTS,
                self.point_light.buffer().binding(0, point_bytes),
            ),
            Binding::buffer(
                program::CLUSTER_RANGES,
                self.cluster_ranges.buffer().binding(0, cluster_bytes),
            ),
            Binding::buffer(
                program::CLUSTER_IDS,
                self.cluster_ids.binding(0, CLUSTER_ARENA_BYTES),
            ),
            Binding::buffer(
                program::CLUSTER_RESERVED,
                self.cluster_reserved.binding(0, RESERVED_BYTES),
            ),
            Binding::buffer(
                program::CLUSTER_STATS,
                self.cluster_tally
                    .binding(0, crate::statistics::REGION_BYTES),
            ),
        ];
        let layout = self.cluster_append.group_layout(0);
        self.groups.cluster.resolve(layout, &entries, || {
            self.cluster_append.bind_group(0, &entries)
        })
    }

    pub(super) fn capture_cluster_group(&mut self, face: u32) -> BindGroup {
        let entries = [
            Binding::buffer(program::CLUSTER_VIEW, self.captures.view(face)),
            Binding::buffer(program::CLUSTER_POINTS, self.captures.point_lights()),
            Binding::buffer(program::CLUSTER_RANGES, self.captures.face_ranges(face)),
            Binding::buffer(program::CLUSTER_IDS, self.captures.light_ids()),
            Binding::buffer(program::CLUSTER_RESERVED, self.captures.reservation()),
            Binding::buffer(
                program::CLUSTER_STATS,
                self.statistics.region(self.capture_cluster_statistics),
            ),
        ];
        let layout = self.cluster_append.group_layout(0);
        let resident = self.groups.capture_cluster.at(face);
        resident.resolve(layout, &entries, || {
            self.cluster_append.bind_group(0, &entries)
        })
    }

    pub(super) fn cube_cull_group(
        &mut self,
        cell: u32,
        instances: BufferBinding<'_>,
        base_bytes: u64,
        stats: u32,
    ) -> BindGroup {
        let entries = [
            Binding::buffer(program::CULL_VIEW, self.point_shadows.view(cell)),
            Binding::buffer(program::CULL_INSTANCES, instances),
            Binding::buffer(program::CULL_VISIBLE, self.point_shadows.visible_view(cell)),
            Binding::buffer(
                program::CULL_ARGUMENTS,
                self.point_shadows.arguments_view(cell),
            ),
            Binding::buffer(
                program::CULL_BASES,
                bases_binding(&self.batch_bases, base_bytes),
            ),
            Binding::buffer(program::CULL_STATS, self.statistics.region(stats)),
        ];
        let layout = self.cube_cull.group_layout(0);
        let resident = self.groups.cube_cull.at(cell);
        resident.resolve(layout, &entries, || self.cube_cull.bind_group(0, &entries))
    }

    pub(super) fn pool_group(&mut self) -> BindGroup {
        let entries = crate::batch::batch_entries(&self.meshes);
        let layout = self.depth.group_layout(3);
        self.groups
            .pool
            .resolve(layout, &entries, || self.depth.bind_group(3, &entries))
    }

    pub(super) fn conversion_group(&mut self) -> BindGroup {
        let entries = [Binding::buffer(
            program::CAPTURE_SETUP,
            self.captures.setup(),
        )];
        let layout = self.captures.convert.group_layout(0);
        self.groups.conversion.resolve(layout, &entries, || {
            self.captures.convert.bind_group(0, &entries)
        })
    }

    pub(super) fn atlas_group(&mut self, source: &Texture) -> BindGroup {
        let entries = [
            Binding::texture(program::CAPTURE_ATLAS, source),
            Binding::sampler(program::CAPTURE_SAMPLER, &self.captures.sampler),
            Binding::texture(program::CAPTURE_DEPTH, &self.captures.depth),
        ];
        let layout = self.captures.convert.group_layout(1);
        self.groups.atlas.resolve(layout, &entries, || {
            self.captures.convert.bind_group(1, &entries)
        })
    }

    pub(super) fn capture_resolve_data(&mut self) -> BindGroup {
        let entries = [
            Binding::buffer(program::RESOLVE_SETTINGS, self.captures.settings_view()),
            Binding::buffer(program::RESOLVE_HEADS, self.captures.heads_view()),
            Binding::buffer(program::RESOLVE_NODES, self.captures.nodes()),
            Binding::texture(program::RESOLVE_DEPTH, &self.captures.depth),
        ];
        let layout = self.captures.resolve.group_layout(0);
        self.groups.resolve_data.resolve(layout, &entries, || {
            self.captures.resolve.bind_group(0, &entries)
        })
    }

    pub(super) fn capture_resolve_source(&mut self) -> BindGroup {
        let entries = [
            Binding::texture(program::RESOLVE_SOURCE, &self.captures.atlas),
            Binding::sampler(program::RESOLVE_FILTER, &self.captures.sampler),
        ];
        let layout = self.captures.resolve.group_layout(1);
        self.groups.resolve_source.resolve(layout, &entries, || {
            self.captures.resolve.bind_group(1, &entries)
        })
    }

    pub(super) fn capture_sky_group(&mut self, face: u32) -> BindGroup {
        let entries = [Binding::buffer(program::SKY_VIEW, self.captures.sky(face))];
        let layout = self.capture_sky.group_layout(0);
        let resident = self.groups.capture_skies.at(face);
        resident.resolve(layout, &entries, || {
            self.capture_sky.bind_group(0, &entries)
        })
    }

    pub(super) fn sky_view_group(&mut self) -> BindGroup {
        let entries = [Binding::buffer(
            program::SKY_VIEW,
            self.sky_record.binding(0, SKY_BYTES),
        )];
        let layout = self.sky.group_layout(0);
        self.groups
            .sky_view
            .resolve(layout, &entries, || self.sky.bind_group(0, &entries))
    }

    pub(super) fn sky_shade_group(&self) -> BindGroup {
        self.sky_shade.clone()
    }

    pub(super) fn sky_groups(&mut self) -> [BindGroup; 2] {
        [self.sky_view_group(), self.sky_shade_group()]
    }

    pub(super) fn line_group(&mut self, bytes: u64) -> BindGroup {
        let entries = [
            Binding::buffer(program::LINE_VIEW, self.views.binding(0, VIEW_BYTES)),
            Binding::buffer(
                program::LINE_SEGMENTS,
                self.line_records.buffer().binding(0, bytes),
            ),
        ];
        let layout = self.line_pipeline.group_layout(0);
        self.groups.lines.resolve(layout, &entries, || {
            self.line_pipeline.bind_group(0, &entries)
        })
    }
}
