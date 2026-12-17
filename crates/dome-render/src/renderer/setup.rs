use super::*;
use dome_gpu::Binding;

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
        let reflection_device = device.clone();
        let tables = program::table_capacity(&device)?;
        if CLUSTER_ARENA_BYTES > device.limits().max_storage_buffer_binding_size {
            return Err(GpuUnavailable::NoAdapter(format!(
                "the {CLUSTER_ARENA_BYTES} byte cluster arena outruns the device storage binding"
            )));
        }
        if device.limits().max_texture_dimension_2d < crate::abi::POOL_SIZE {
            return Err(GpuUnavailable::NoAdapter(format!(
                "a shadow pool of {} texels outruns the device texture dimension {}",
                crate::abi::POOL_SIZE,
                device.limits().max_texture_dimension_2d
            )));
        }
        let queue = Queue::of(&device);
        let storage = BufferUsages::STORAGE | BufferUsages::COPY_DST;
        let vsm = VirtualShadows::new(&device);
        let blur_horizontal = ComputePipeline::new(&device, program::vsm_blur_horizontal());
        let blur_vertical = ComputePipeline::new(&device, program::vsm_blur_vertical());
        let blur_bounds = GpuBuffer::new(
            &device,
            "dome shadow blur bounds",
            BLUR_BOUND_STRIDE * u64::from(crate::renderer::vsm::POOL_PAGES),
            BufferUsages::STORAGE | BufferUsages::COPY_DST,
        );
        let ssao = ComputePipeline::new(&device, program::ssao());
        let ssao_blur = GraphicsPipeline::new(
            &device,
            program::ssao_blur(),
            &[ColorTarget::opaque(TextureFormat::R16Float)],
            PipelineState::SCREEN,
        );
        let ssao_record = GpuBuffer::new(
            &device,
            "dome ambient occlusion record",
            crate::temporality::SSAO_BYTES,
            BufferUsages::STORAGE | BufferUsages::COPY_DST,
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
        let sky_behind = GraphicsPipeline::new(
            &device,
            program::sky_program(),
            &[
                ColorTarget::opaque(TextureFormat::Rgba16Float),
                ColorTarget::silent(TextureFormat::Rgba16Float),
            ],
            PipelineState::OVERLAY,
        );
        let sky_live = GraphicsPipeline::new(
            &device,
            program::atmosphere_live_program(),
            &[
                ColorTarget::opaque(TextureFormat::Rgba16Float),
                ColorTarget::silent(TextureFormat::Rgba16Float),
            ],
            PipelineState::OVERLAY,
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
        let probes = Probes::new(&device);
        let baker = Baker::new(context);
        let captures = Captures::new(context);
        let point_rows = crate::abi::POINT_SHADOW_CASTERS;
        let capture_statistics = STATISTICS_CELL + point_rows;
        let cluster_statistics = capture_statistics + crate::capture::view_count();
        let transparency_statistics = cluster_statistics + 1;
        let capture_cluster_statistics = transparency_statistics + 1;
        let capture_overflow_statistics = capture_cluster_statistics + 1;
        let lod_statistics = capture_overflow_statistics + 1;
        let statistics = Statistics::new(&device, lod_statistics + 1);
        let sky_record = GpuBuffer::new(
            &device,
            "dome sky",
            SKY_BYTES,
            BufferUsages::STORAGE | BufferUsages::COPY_DST,
        );
        let sky_shade = shading.sky(&sky);
        let cull = ComputePipeline::new(&device, program::culling());
        let depth_cull = ComputePipeline::new(&device, program::depth_culling());
        let capture_cull = ComputePipeline::new(&device, program::capture_culling());
        let shadow_occluder = ComputePipeline::new(&device, program::shadow_occluding());
        let cluster_append = ComputePipeline::new(&device, program::cluster_appending());
        let post = Post::new(&device, format);
        let meshes = MeshLibrary::new(&device);
        let materials = MaterialLibrary::new(&device, &queue, tables);
        let views = GpuBuffer::new(&device, "dome views", 3 * VIEW_BYTES, storage);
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
        let atmospheres = AtmosphereBaker::new(&device);
        let live_bindings_group = sky_live.bind_group(
            1,
            &[
                Binding::buffer(program::LIVE_SETUP, shading.live_setup_binding()),
                Binding::texture(
                    program::ATMOSPHERE_TRANSMITTANCE,
                    atmospheres.transmittance(),
                ),
                Binding::texture(program::ATMOSPHERE_SCATTERING, atmospheres.scattering()),
                Binding::sampler(program::ATMOSPHERE_SKY_SAMPLER, atmospheres.sampler()),
            ],
        );
        let timestamps = device.timestamps().then(|| Timestamps::new(&device));
        let mut palettes = Palettes::new();
        palettes.prepare(&device);
        let mip = MipGenerator::new(&device);
        let renderer = Self {
            cull,
            depth_cull,
            capture_cull,
            format,
            shadow_occluder,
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
            sky_behind,
            sky_live,
            live_bindings_group,
            capture_sky,
            capture_clear,
            sky_record,
            sky_shade,
            line_pipeline,
            post,
            shadow,
            shadow_two_sided,
            shadow_clear,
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
            vsm,
            blur_horizontal,
            blur_vertical,
            blur_bounds,
            ssao,
            ssao_blur,
            ssao_record,
            views,
            light,
            shadow_sampler,
            shading,
            baker,
            atmospheres,
            ambient: None,
            demand: crate::demand::MaterialDemand::default(),
            view_poses: Vec::new(),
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
            shadow_span: 0,
            shadow_visible_span: 0,
            point_light,
            cluster_ranges,
            cluster_ids,
            cluster_reserved,
            cluster_tally,
            cluster_range_capacity: 0,
            cluster_view: None,
            cluster_lights: Vec::new(),
            views_up: Upload::default(),
            cascades_up: Upload::default(),
            light_up: Upload::default(),
            sky_up: Upload::default(),
            points_up: Upload::default(),
            page_tables: Vec::new(),
            opaque_runs: Vec::new(),
            all_runs: Vec::new(),
            palettes,
            mip,
            line_records: Growing::new(&device, "dome debug lines", storage),
            line_staging: Vec::new(),
            line_group: None,
            line_vertices: 0,
            picker,
            pick_frames: Vec::new(),
            pick_result: None,
            pick_queued: None,
            point_slot: PointSlot::new(point_rows),
            light_cache: scene::LightCache::default(),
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
            frames: InFlight::new(MAX_IN_FLIGHT_FRAMES),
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
            lod_statistics,
            frame: 0,
            reflection_generations: 2,
            reflection_relax_streak: 0,
            reflection_gain_display: None,
            cascade_grace_display: None,
            point_grace_display: None,
            reflection_gain: Readback::new(&reflection_device, "dome reflection gain readback", 4),
            reflection_pixels: 0,
            memory: Memory::default(),
            journal_reader: None,
            mesh_generation: 0,
            skin_generation: 0,
            skin_joints: std::collections::HashMap::new(),
            view_states: Vec::new(),
            view_pool: HashMap::new(),
            post_pool: HashMap::new(),
            failure_stats: FailureStats::default(),
            failure_state: RenderState::Healthy,
        };
        renderer.device.prewarm_pipelines();
        Ok(renderer)
    }
}
