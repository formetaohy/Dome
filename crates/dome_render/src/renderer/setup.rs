use super::*;

impl Renderer {
    pub fn new(context: &Gpu, format: TextureFormat) -> Result<Self, GpuUnavailable> {
        if !matches!(
            format,
            TextureFormat::Rgba8Unorm | TextureFormat::Bgra8Unorm
        ) {
            return Err(GpuUnavailable::NoSurface(format!(
                "a renderer resolves tone mapped frames into an eight bit target, not {format:?}"
            )));
        }
        let device = context.device().clone();
        let tables = program::table_capacity(&device)?;
        if CLUSTER_ARENA_BYTES > device.limits().max_storage_buffer_binding_size {
            return Err(GpuUnavailable::NoAdapter(format!(
                "the {CLUSTER_ARENA_BYTES} byte cluster arena outruns the device storage binding"
            )));
        }
        let queue = Queue::of(&device);
        let storage = BufferUsages::STORAGE | BufferUsages::COPY_DST;
        let shadow_map = Texture::new(
            &device,
            "dome shadow map",
            1,
            1,
            1,
            TextureFormat::Depth32Float,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        );
        let shadow_sampler = Sampler::new(
            &device,
            SamplerDesc {
                min_filter: FilterMode::Nearest,
                mag_filter: FilterMode::Nearest,
                mip_filter: MipFilter::Nearest,
                address_mode_u: AddressMode::ClampToEdge,
                address_mode_v: AddressMode::ClampToEdge,
                compare: Some(CompareFunction::LessEqual),
            },
        );
        let draw = GraphicsPipeline::new(
            &device,
            program::instancing(tables),
            &[
                ColorTarget::opaque(TextureFormat::Rgba16Float),
                ColorTarget::opaque(TextureFormat::Rgba16Float),
            ],
            PipelineState::COVERED.culled(Culling::Back),
        );
        let draw_two_sided = GraphicsPipeline::new(
            &device,
            program::instancing(tables),
            &[
                ColorTarget::opaque(TextureFormat::Rgba16Float),
                ColorTarget::opaque(TextureFormat::Rgba16Float),
            ],
            PipelineState::COVERED,
        );
        let capture_draw = GraphicsPipeline::new(
            &device,
            program::capturing(tables),
            &[ColorTarget::opaque(TextureFormat::Rgba16Float)],
            PipelineState::DEPTH_WRITE.culled(Culling::Back),
        );
        let capture_draw_two_sided = GraphicsPipeline::new(
            &device,
            program::capturing(tables),
            &[ColorTarget::opaque(TextureFormat::Rgba16Float)],
            PipelineState::DEPTH_WRITE,
        );
        let capture_blended = GraphicsPipeline::new(
            &device,
            program::capturing(tables),
            &[ColorTarget::silent(TextureFormat::Rgba16Float)],
            PipelineState::TRANSPARENT.culled(Culling::Back),
        );
        let capture_blended_two_sided = GraphicsPipeline::new(
            &device,
            program::capturing(tables),
            &[ColorTarget::silent(TextureFormat::Rgba16Float)],
            PipelineState::TRANSPARENT,
        );
        let transparent_draw = GraphicsPipeline::new(
            &device,
            program::instancing(tables),
            &[
                ColorTarget::silent(TextureFormat::Rgba16Float),
                ColorTarget::silent(TextureFormat::Rgba16Float),
            ],
            PipelineState::TRANSPARENT.culled(Culling::Back),
        );
        let transparent_draw_two_sided = GraphicsPipeline::new(
            &device,
            program::instancing(tables),
            &[
                ColorTarget::silent(TextureFormat::Rgba16Float),
                ColorTarget::silent(TextureFormat::Rgba16Float),
            ],
            PipelineState::TRANSPARENT,
        );
        let line_pipeline = GraphicsPipeline::new(
            &device,
            program::debug_lines(),
            &[
                ColorTarget::color(TextureFormat::Rgba16Float).premultiplied(),
                ColorTarget::silent(TextureFormat::Rgba16Float),
            ],
            PipelineState::OVERLAY,
        );
        let sky = GraphicsPipeline::new(
            &device,
            program::sky_program(),
            &[
                ColorTarget::opaque(TextureFormat::Rgba16Float),
                ColorTarget::silent(TextureFormat::Rgba16Float),
            ],
            PipelineState::COVERED,
        );
        let capture_sky = GraphicsPipeline::new(
            &device,
            program::sky_program(),
            &[ColorTarget::opaque(TextureFormat::Rgba16Float)],
            PipelineState::COVERED,
        );
        let capture_clear = GraphicsPipeline::new(
            &device,
            program::shadow_clear(),
            &[ColorTarget::silent(TextureFormat::Rgba16Float)],
            PipelineState::CLEAR,
        );
        let shadow = GraphicsPipeline::new(
            &device,
            program::shadowing(tables),
            &[],
            PipelineState::DEPTH_WRITE.culled(Culling::Back),
        );
        let shadow_two_sided = GraphicsPipeline::new(
            &device,
            program::shadowing(tables),
            &[],
            PipelineState::DEPTH_WRITE,
        );
        let shadow_clear =
            GraphicsPipeline::new(&device, program::shadow_clear(), &[], PipelineState::CLEAR);
        let depth = GraphicsPipeline::new(
            &device,
            program::depth_prepass(tables),
            &[],
            PipelineState::DEPTH_WRITE.culled(Culling::Back),
        );
        let depth_two_sided = GraphicsPipeline::new(
            &device,
            program::depth_prepass(tables),
            &[],
            PipelineState::DEPTH_WRITE,
        );
        let hzb_base = GraphicsPipeline::new(
            &device,
            program::hzb_base(),
            &[ColorTarget::opaque(TextureFormat::R32Float)],
            PipelineState::SCREEN,
        );
        let hzb_reduce = GraphicsPipeline::new(
            &device,
            program::hzb_reduce(),
            &[ColorTarget::opaque(TextureFormat::R32Float)],
            PipelineState::SCREEN,
        );
        let hzb_sampler = Sampler::new(
            &device,
            SamplerDesc {
                min_filter: FilterMode::Nearest,
                mag_filter: FilterMode::Nearest,
                mip_filter: MipFilter::Nearest,
                address_mode_u: AddressMode::ClampToEdge,
                address_mode_v: AddressMode::ClampToEdge,
                compare: None,
            },
        );
        let shading = Shading::new(&device, &queue);
        let probes = Probes::new(&device, tables, shading.fallback(), shading.sampler());
        let baker = Baker::new(context);
        let captures = Captures::new(context);
        let point_shadows = PointShadows::new(&device);
        let point_rows = point_shadows.rows();
        let capture_statistics = STATISTICS_CELL + point_rows;
        let cluster_statistics = capture_statistics + crate::capture::view_count();
        let transparency_statistics = cluster_statistics + 1;
        let capture_cluster_statistics = transparency_statistics + 1;
        let capture_overflow_statistics = capture_cluster_statistics + 1;
        let statistics = Statistics::new(&device, capture_overflow_statistics + 1);
        let sky_record = GpuBuffer::new(
            &device,
            "dome sky",
            SKY_BYTES,
            BufferUsages::STORAGE | BufferUsages::COPY_DST,
        );
        let sky_shade = shading.sky(&sky);
        let cull = ComputePipeline::new(&device, program::culling());
        let depth_cull = ComputePipeline::new(&device, program::depth_culling());
        let shadow_occluder = ComputePipeline::new(&device, program::shadow_occluding());
        let shadow_remainder = ComputePipeline::new(&device, program::shadow_remaining());
        let cube_cull = ComputePipeline::new(&device, program::cube_culling());
        let cluster_append = ComputePipeline::new(&device, program::cluster_appending());
        let post = Post::new(&device, format);
        let meshes = MeshLibrary::new(&device);
        let materials = MaterialLibrary::new(&device, &queue, tables);
        let views = GpuBuffer::new(&device, "dome views", 3 * VIEW_BYTES, storage);
        let shadow_views = GpuBuffer::new(
            &device,
            "dome shadow views",
            u64::from(PHASES * CASCADE_COUNT) * VIEW_BYTES,
            storage,
        );
        let light = GpuBuffer::new(&device, "dome light", LIGHT_BYTES, storage);
        let cascades = GpuBuffer::new(
            &device,
            "dome cascades",
            u64::from(CASCADE_COUNT) * CASCADE_BYTES,
            storage,
        );
        let instance_buffer = Growing::new(&device, "dome instances", storage);
        let lod_state = Growing::new(&device, "dome lod state", storage);
        let depth_visible = Growing::new(&device, "dome depth visible", storage);
        let depth_arguments = Growing::new(
            &device,
            "dome depth arguments",
            storage | BufferUsages::INDIRECT,
        );
        let main_visible = Growing::new(&device, "dome visible", storage);
        let main_arguments = Growing::new(
            &device,
            "dome arguments",
            storage | BufferUsages::INDIRECT | BufferUsages::COPY_SRC,
        );
        let batch_bases = Growing::new(&device, "dome batch bases", storage);
        let shadow_visible = Growing::new(&device, "dome shadow visible", storage);
        let shadow_arguments = Growing::new(
            &device,
            "dome shadow arguments",
            storage | BufferUsages::INDIRECT,
        );
        let shadow_rest_visible = Growing::new(&device, "dome shadow rest visible", storage);
        let shadow_rest_arguments = Growing::new(
            &device,
            "dome shadow rest arguments",
            storage | BufferUsages::INDIRECT,
        );
        let point_light = Growing::new(&device, "dome point lights", storage);
        let cluster_ranges = Growing::new(&device, "dome cluster ranges", storage);
        let cluster_ids = GpuBuffer::new(
            &device,
            "dome cluster light ids",
            CLUSTER_ARENA_BYTES,
            storage,
        );
        let cluster_reserved =
            GpuBuffer::new(&device, "dome cluster reservation", RESERVED_BYTES, storage);
        let cluster_tally = GpuBuffer::new(
            &device,
            "dome cluster tally",
            crate::statistics::REGION_BYTES,
            storage | BufferUsages::COPY_SRC,
        );
        let picker = Picker::new(&device, tables);
        let timestamps = device.timestamps().then(|| Timestamps::new(&device));
        Ok(Self {
            cull,
            depth_cull,
            shadow_occluder,
            shadow_remainder,
            cube_cull,
            cluster_append,
            draw,
            draw_two_sided,
            capture_draw,
            capture_draw_two_sided,
            capture_blended,
            capture_blended_two_sided,
            transparent_draw,
            transparent_draw_two_sided,
            scene_depth: None,
            sky,
            capture_sky,
            capture_clear,
            sky_record,
            sky_shade,
            line_pipeline,
            post,
            shadow,
            shadow_two_sided,
            shadow_clear,
            cascade_shadows: ShadowViews::new(),
            cascade_hzb: None,
            shadow_plan: ShadowPlan::new(),
            shadow_stale: true,
            depth,
            depth_two_sided,
            hzb_base,
            hzb_reduce,
            hzb_sampler,
            hzb: None,
            history: None,
            meshes,
            materials,
            material_records: Growing::sized(
                &device,
                "dome material records",
                storage,
                MATERIAL_BYTES,
            ),
            shadow_map,
            shadow_atlas: ShadowAtlas::PLACEHOLDER,
            views,
            shadow_views,
            light,
            shadow_sampler,
            shading,
            baker,
            atmospheres: AtmosphereBaker::new(context),
            ambient: None,
            cascades,
            instance_buffer,
            lod_state,
            instances: Instances::new(),
            depth_visible,
            depth_arguments,
            main_visible,
            main_arguments,
            batch_bases,
            main_ids: Vec::new(),
            batches: crate::batches::Batches::new(),
            shadow_visible,
            shadow_arguments,
            shadow_rest_visible,
            shadow_rest_arguments,
            shadow_span: 0,
            point_light,
            cluster_ranges,
            cluster_ids,
            cluster_reserved,
            cluster_tally,
            cluster_range_capacity: 0,
            cluster_view: None,
            cluster_lights: Vec::new(),
            views_up: Upload::default(),
            shadow_views_up: Upload::default(),
            cascades_up: Upload::default(),
            light_up: Upload::default(),
            sky_up: Upload::default(),
            points_up: Upload::default(),
            page_tables: Vec::new(),
            cell_views: Vec::new(),
            opaque_runs: Vec::new(),
            all_runs: Vec::new(),
            palettes: Palettes::new(),
            line_records: Growing::new(&device, "dome debug lines", storage),
            line_staging: Vec::new(),
            line_group: None,
            line_vertices: 0,
            picker,
            pick_frame: None,
            pick_result: None,
            pick_queued: None,
            point_shadows,
            point_slot: PointSlot::new(point_rows),
            transparency: Transparency::new(&device),
            temporality: Temporality::new(&device),
            scratch: Scratch::default(),
            groups: Groups::new(),
            spheres: Vec::new(),
            damage: Damage::default(),
            material_shadow: Vec::new(),
            material_dirty: Vec::new(),
            material_runs: Vec::new(),
            probes,
            interpolation: 1.0,
            captures,
            queue,
            device,
            graph: Graph::default(),
            frames: VecDeque::new(),
            retired: Vec::new(),
            timestamps,
            profiling: false,
            queued: VecDeque::new(),
            statistics,
            cluster_statistics,
            capture_cluster_statistics,
            capture_statistics,
            transparency_statistics,
            capture_overflow_statistics,
            frame: 0,
            memory: Memory::default(),
            journal_reader: None,
            mesh_generation: 0,
            skin_generation: 0,
            skin_joints: std::collections::HashMap::new(),
        })
    }
}
