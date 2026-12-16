use super::*;

fn sampler_desc(desc: crate::SamplerDesc) -> dome_gpu::SamplerDesc {
    let filter = |filter: crate::FilterMode| match filter {
        crate::FilterMode::Linear => dome_gpu::FilterMode::Linear,
        crate::FilterMode::Nearest => dome_gpu::FilterMode::Nearest,
    };
    let address = |address: crate::AddressMode| match address {
        crate::AddressMode::Repeat => dome_gpu::AddressMode::Repeat,
        crate::AddressMode::MirrorRepeat => dome_gpu::AddressMode::MirrorRepeat,
        crate::AddressMode::ClampToEdge => dome_gpu::AddressMode::ClampToEdge,
    };
    dome_gpu::SamplerDesc {
        mag_filter: filter(desc.mag_filter),
        min_filter: filter(desc.min_filter),
        mip_filter: match desc.mip_filter {
            crate::MipFilter::None => dome_gpu::MipFilter::None,
            crate::MipFilter::Nearest => dome_gpu::MipFilter::Nearest,
            crate::MipFilter::Linear => dome_gpu::MipFilter::Linear,
        },
        address_mode_u: address(desc.address_mode_u),
        address_mode_v: address(desc.address_mode_v),
        compare: desc.compare.map(|function| match function {
            crate::CompareFunction::Never => dome_gpu::CompareFunction::Never,
            crate::CompareFunction::Less => dome_gpu::CompareFunction::Less,
            crate::CompareFunction::Equal => dome_gpu::CompareFunction::Equal,
            crate::CompareFunction::LessEqual => dome_gpu::CompareFunction::LessEqual,
            crate::CompareFunction::Greater => dome_gpu::CompareFunction::Greater,
            crate::CompareFunction::NotEqual => dome_gpu::CompareFunction::NotEqual,
            crate::CompareFunction::GreaterEqual => dome_gpu::CompareFunction::GreaterEqual,
            crate::CompareFunction::Always => dome_gpu::CompareFunction::Always,
        }),
    }
}

impl Renderer {
    pub fn set_interpolation(&mut self, phase: f32) {
        assert!(
            phase.is_finite() && (0.0..=1.0).contains(&phase),
            "a rendered frame interpolates at {phase} outside the span of its fixed step",
        );
        self.interpolation = phase;
    }

    pub(super) fn refresh_ambient(&mut self, environment: Option<&Environment>) {
        self.shading.follow(environment);
        let identity = self.shading.identity();
        if self.ambient == identity {
            return;
        }
        if let Some(atmosphere) = environment.and_then(|held| held.atmosphere.as_ref()) {
            self.atmospheres.bake(atmosphere);
            let record = atmosphere.record(crate::frame::vertical(), true);
            self.shading.write_live(&self.queue, &record);
        }
        self.sky_shade = self.shading.sky(&self.sky);
        self.ambient = identity;
    }

    pub fn mesh(
        &mut self,
        vertices: &[crate::abi::Vertex],
        indices: &[u32],
    ) -> Result<Mesh, GeometryError> {
        self.meshes.add(vertices, indices)
    }

    pub fn skinned_mesh(
        &mut self,
        vertices: &[crate::abi::Vertex],
        indices: &[u32],
        skin: &[SkinVertexRecord],
    ) -> Result<Mesh, GeometryError> {
        self.meshes.add_skinned(vertices, indices, skin)
    }

    pub fn morphed_mesh(
        &mut self,
        vertices: &[crate::abi::Vertex],
        indices: &[u32],
        skin: Option<&[SkinVertexRecord]>,
        morphs: &[crate::mesh::MorphTarget],
        weights: [f32; 4],
    ) -> Result<Mesh, GeometryError> {
        self.meshes
            .add_morphed(vertices, indices, skin, morphs, weights)
    }

    pub fn progress_mesh_uploads(&mut self, budget: u64) {
        let (_, updated) = self.meshes.advance(&self.queue, budget);
        if updated > 0 {
            self.shadow_stale = true;
            self.pick_frame = None;
        }
    }

    pub fn mesh_uploaded(&self, mesh: Mesh) -> bool {
        self.meshes.published(mesh)
    }

    pub fn retire_mesh(&mut self, mesh: Mesh) {
        match self.frames.back().map(|(frame, _)| *frame) {
            Some(frame) => self.retired.push((frame, Retired::Mesh(mesh))),
            None => self.meshes.remove(mesh),
        }
        self.pick_frame = None;
    }

    pub fn retire_material(&mut self, material: Material) {
        match self.frames.back().map(|(frame, _)| *frame) {
            Some(frame) => self.retired.push((frame, Retired::Material(material))),
            None => self.materials.remove(material),
        }
        self.pick_frame = None;
    }

    pub(super) fn settle_memory(&mut self) {
        self.meshes.reclaim(&self.queue);
        self.materials.reclaim();
        self.forget_pages(self.materials.page_count());
        self.batches.reclaim();
        self.memory.hold(
            self.meshes.footprint(),
            self.materials.footprint().joined(Footprint::of(
                self.material_records.bytes(),
                self.material_records.bytes(),
            )),
            self.batches.footprint(),
        );
    }

    pub(super) fn release_retired(&mut self) {
        let mut released = None;
        while let Some((frame, index)) = self.frames.front() {
            let complete = self
                .queue
                .complete(index.clone())
                .unwrap_or_else(|failure| panic!("{failure}"));
            if !complete {
                break;
            }
            released = Some(*frame);
            self.frames.pop_front();
        }
        let Some(released) = released else {
            return;
        };
        let mut kept = 0;
        while kept < self.retired.len() {
            if self.retired[kept].0 > released {
                kept += 1;
                continue;
            }
            let (_, resource) = self.retired.swap_remove(kept);
            match resource {
                Retired::Mesh(mesh) => self.meshes.remove(mesh),
                Retired::Material(material) => self.materials.remove(material),
            }
        }
    }

    pub fn update_mesh(
        &mut self,
        mesh: Mesh,
        vertices: &[crate::abi::Vertex],
        indices: &[u32],
    ) -> Result<Mesh, GeometryError> {
        self.meshes.update(mesh, vertices, indices, None)
    }

    pub fn update_skinned_mesh(
        &mut self,
        mesh: Mesh,
        vertices: &[crate::abi::Vertex],
        indices: &[u32],
        skin: &[SkinVertexRecord],
    ) -> Result<Mesh, GeometryError> {
        assert_eq!(
            vertices.len(),
            skin.len(),
            "a mesh of {} vertices holds {} skin weights",
            vertices.len(),
            skin.len(),
        );
        assert!(
            !skin.is_empty(),
            "a skinned mesh of no vertex names no geometry",
        );
        self.meshes.update(mesh, vertices, indices, Some(skin))
    }

    pub fn texture(
        &self,
        label: &str,
        width: u32,
        height: u32,
        mip_levels: u32,
        format: TextureFormat,
        usages: TextureUsages,
    ) -> Texture {
        Texture::new(
            &self.device,
            label,
            width,
            height,
            mip_levels,
            format,
            usages,
        )
    }

    pub fn max_texture_side(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d
    }

    pub fn write_texture(&self, texture: &Texture, levels: &[&[u8]]) {
        texture.write_levels(&self.queue, levels);
    }

    pub fn write_texture_rows(
        &self,
        texture: &Texture,
        level: u32,
        first_row: u32,
        rows: u32,
        pixels: &[u8],
    ) {
        texture.write_level_rows(&self.queue, level, first_row, rows, pixels);
    }

    pub fn generate_mips(&self, texture: &Texture) {
        self.mip.generate(&self.device, &self.queue, texture);
    }

    pub fn texture_compression(&self) -> dome_gpu::Compression {
        self.device.compression()
    }

    pub fn sampler(&self, desc: crate::SamplerDesc) -> Sampler {
        Sampler::new(&self.device, sampler_desc(desc))
    }

    pub fn set_shadow_grace_frames(&mut self, frames: u8) {
        self.vsm.set_grace(frames);
    }

    pub fn set_cascade_grace_frames(&mut self, frames: u8) {
        self.vsm.set_cascade_grace(frames);
    }

    pub fn set_point_grace_frames(&mut self, frames: u8) {
        self.vsm.set_point_grace(frames);
    }

    pub fn bake(&mut self, panorama: &Texture, sampler: &Sampler) -> BakeRequest {
        BakeRequest::new(self.baker.submit(panorama, sampler))
    }

    pub fn atmosphere(&mut self, atmosphere: &Atmosphere) -> AtmospherePanorama {
        self.atmospheres.bake(atmosphere)
    }

    pub fn take_baked(&mut self, request: &mut BakeRequest) -> Option<Baked> {
        let job = request.job()?;
        self.baker.advance(job);
        let baked = self.baker.take(job)?;
        request.claim();
        Some(baked)
    }

    pub fn wait_baked(&mut self, request: BakeRequest) -> Baked {
        let mut job = request
            .take()
            .expect("an environment bake waits for a request it holds");
        self.baker.wait(&mut job)
    }

    pub fn material(&mut self, desc: MaterialDesc) -> Material {
        self.pick_frame = None;
        self.materials.add(desc)
    }

    pub fn update_material(&mut self, material: Material, desc: MaterialDesc) -> Material {
        self.pick_frame = None;
        self.materials.set(material, desc)
    }

    pub fn rebind_material(&mut self, material: Material, desc: MaterialDesc) {
        self.pick_frame = None;
        self.materials.rebind(material, desc);
    }

    pub(crate) fn apply_override(
        &mut self,
        material: Material,
        value: Option<&dome_material::MaterialOverride>,
    ) {
        if self.materials.apply_override(material, value) {
            self.pick_frame = None;
        }
    }
    pub(super) fn scene_depth(&mut self, width: u32, height: u32) -> Texture {
        if let Some(held) = &self.scene_depth
            && held.width() == width
            && held.height() == height
        {
            return held.clone();
        }
        let depth = Texture::new(
            &self.device,
            "dome scene depth",
            width,
            height,
            1,
            TextureFormat::Depth32Float,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        );
        self.scene_depth = Some(depth.clone());
        depth
    }

    pub(super) fn flush_materials(&mut self) -> bool {
        let shadow_changed = self.materials.take_shadow_dirty(&mut self.material_shadow);
        self.material_shadow.sort_unstable();
        self.material_shadow.dedup();
        let mut dirty = std::mem::take(&mut self.material_dirty);
        self.materials.take_dirty(&mut dirty);
        if dirty.is_empty() {
            self.material_dirty = dirty;
            return shadow_changed;
        }
        dirty.sort_unstable();
        dirty.dedup();
        let mut runs = std::mem::take(&mut self.material_runs);
        runs.clear();
        crate::runs::of(&dirty, &mut runs);
        let records = self.materials.records();
        self.material_records.fit(
            &self.device,
            &self.queue,
            records.len() as u64 * MATERIAL_BYTES,
        );
        for run in runs.iter() {
            let end = (run.end as usize).min(records.len());
            if run.start as usize >= end {
                continue;
            }
            self.material_records.buffer().write_at(
                &self.queue,
                u64::from(run.start) * MATERIAL_BYTES,
                bytemuck::cast_slice(&records[run.start as usize..end]),
            );
        }
        self.material_runs = runs;
        self.material_dirty = dirty;
        true
    }

    pub(super) fn material_bytes(&self) -> u64 {
        self.materials.records().len().max(1) as u64 * MATERIAL_BYTES
    }
}
