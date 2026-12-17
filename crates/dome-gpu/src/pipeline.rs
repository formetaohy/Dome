use crate::binding::{BindGroup, BindGroupLayout, Binding, bind_group, pipeline_layout};
use crate::context::Device;
use crate::identity::ResourceId;
use crate::pipeline_cache::{KeyBuilder, PipelineStore};
use crate::shader::{BindingSpec, ComputeShader, GraphicsShader};
use crate::table::TableCapacity;
use crate::texture::TextureFormatExt;
use std::sync::Arc;
use wgpu::{ColorWrites, CompareFunction, TextureFormat};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepthState {
    TestWrite,
    TestCovered,
    Test,
    Always,
    Overwrite,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendState {
    Opaque,
    Premultiplied,
    Attenuated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorTarget {
    pub format: TextureFormat,
    pub writes: ColorWrites,
    pub blend: BlendState,
}

impl ColorTarget {
    pub const fn new(format: TextureFormat, writes: ColorWrites) -> Self {
        Self {
            format,
            writes,
            blend: BlendState::Opaque,
        }
    }

    pub const fn opaque(format: TextureFormat) -> Self {
        Self::new(format, ColorWrites::ALL)
    }

    pub const fn color(format: TextureFormat) -> Self {
        Self::new(format, ColorWrites::COLOR)
    }

    pub const fn silent(format: TextureFormat) -> Self {
        Self::new(format, ColorWrites::empty())
    }

    pub const fn premultiplied(self) -> Self {
        Self {
            blend: BlendState::Premultiplied,
            ..self
        }
    }

    pub const fn attenuated(self) -> Self {
        Self {
            blend: BlendState::Attenuated,
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Culling {
    None,
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PipelineState {
    pub depth: DepthState,
    pub cull: Culling,
}

impl PipelineState {
    pub const DEPTH_WRITE: Self = Self {
        depth: DepthState::TestWrite,
        cull: Culling::None,
    };

    pub const SCREEN: Self = Self {
        depth: DepthState::Off,
        cull: Culling::None,
    };

    pub const OVERLAY: Self = Self {
        depth: DepthState::Always,
        cull: Culling::None,
    };

    pub const COVERED: Self = Self {
        depth: DepthState::TestCovered,
        cull: Culling::None,
    };

    pub const TRANSPARENT: Self = Self {
        depth: DepthState::Test,
        cull: Culling::None,
    };

    pub const CLEAR: Self = Self {
        depth: DepthState::Overwrite,
        cull: Culling::None,
    };

    pub const fn culled(self, cull: Culling) -> Self {
        Self { cull, ..self }
    }
}

const PREMULTIPLIED: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

const ATTENUATED: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::SrcAlpha,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::SrcAlpha,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
};

pub(crate) struct PipelineLayout {
    pub(crate) native: wgpu::PipelineLayout,
    pub(crate) groups: Vec<Arc<BindGroupLayout>>,
}

fn binding_key(key: &mut KeyBuilder, bindings: &[BindingSpec], tables: Option<TableCapacity>) {
    key.number(bindings.len() as u64);
    for binding in bindings {
        key.number(u64::from(binding.group));
        key.number(u64::from(binding.binding));
        key.number(u64::from(binding.kind.code()));
    }
    match tables {
        Some(held) => {
            key.number(1);
            key.number(u64::from(held.textures));
            key.number(u64::from(held.samplers));
        }
        None => {
            key.number(0);
        }
    }
}

fn depth_code(depth: DepthState) -> u64 {
    match depth {
        DepthState::TestWrite => 0,
        DepthState::TestCovered => 1,
        DepthState::Test => 2,
        DepthState::Always => 3,
        DepthState::Overwrite => 4,
        DepthState::Off => 5,
    }
}

fn cull_code(cull: Culling) -> u64 {
    match cull {
        Culling::None => 0,
        Culling::Back => 1,
    }
}

fn blend_code(blend: BlendState) -> u64 {
    match blend {
        BlendState::Opaque => 0,
        BlendState::Premultiplied => 1,
        BlendState::Attenuated => 2,
    }
}

pub(crate) fn graphics_key(
    store: &PipelineStore,
    shader: &GraphicsShader,
    targets: &[ColorTarget],
    state: PipelineState,
) -> u128 {
    let mut key = store.key("graphics");
    key.text(shader.label)
        .text(shader.source)
        .text(shader.vertex)
        .text(shader.fragment)
        .number(shader.targets as u64);
    binding_key(&mut key, shader.bindings, shader.tables);
    key.number(depth_code(state.depth))
        .number(cull_code(state.cull))
        .number(targets.len() as u64);
    for target in targets {
        key.number(u64::from(target.format.stable_code()))
            .number(u64::from(target.writes.bits()))
            .number(blend_code(target.blend));
    }
    key.finish()
}

pub(crate) fn compute_key(store: &PipelineStore, shader: &ComputeShader) -> u128 {
    let mut key = store.key("compute");
    key.text(shader.label)
        .text(shader.source)
        .text(shader.entry)
        .number(u64::from(shader.workgroup));
    binding_key(&mut key, shader.bindings, None);
    key.finish()
}

fn open_pipeline_cache(
    device: &Device,
    label: &'static str,
    opened: &crate::pipeline_cache::CacheOpen,
) -> Option<wgpu::PipelineCache> {
    if !opened.enabled {
        return None;
    }
    Some(unsafe {
        device
            .native()
            .create_pipeline_cache(&wgpu::PipelineCacheDescriptor {
                label: Some(label),
                data: opened.data.as_deref(),
                fallback: true,
            })
    })
}

#[derive(Clone)]
pub struct GraphicsPipeline {
    device: Device,
    native: wgpu::RenderPipeline,
    layout: Arc<PipelineLayout>,
    shader: &'static GraphicsShader,
    formats: Vec<TextureFormat>,
    depth: bool,
}

#[derive(Clone)]
pub struct ComputePipeline {
    device: Device,
    native: wgpu::ComputePipeline,
    layout: Arc<PipelineLayout>,
    shader: &'static ComputeShader,
}

impl GraphicsPipeline {
    pub fn new(
        device: &Device,
        shader: &'static GraphicsShader,
        targets: &[ColorTarget],
        state: PipelineState,
    ) -> Self {
        assert!(
            shader.targets <= targets.len(),
            "the graphics program {} writes {} fragment targets where the pipeline declares {}",
            shader.label,
            shader.targets,
            targets.len(),
        );
        let depth = state.depth != DepthState::Off;
        assert!(
            depth || !targets.is_empty(),
            "the graphics program {} names neither a colour target nor a depth one",
            shader.label,
        );
        let layout = Arc::new(pipeline_layout(
            device,
            shader.tables,
            shader.bindings,
            shader.label,
            true,
        ));
        let module = device
            .cache()
            .shader(device.native(), shader.label, shader.source);
        let formats = targets
            .iter()
            .map(|target| target.format)
            .collect::<Vec<_>>();
        let store = device.pipelines();
        let key = graphics_key(store, shader, targets, state);
        let opened = store.open(key);
        let pipeline_cache = open_pipeline_cache(device, shader.label, &opened);
        let color_targets = targets
            .iter()
            .map(|target| {
                Some(wgpu::ColorTargetState {
                    format: target.format,
                    blend: match target.blend {
                        BlendState::Opaque => None,
                        BlendState::Premultiplied => Some(PREMULTIPLIED),
                        BlendState::Attenuated => Some(ATTENUATED),
                    },
                    write_mask: target.writes,
                })
            })
            .collect::<Vec<_>>();
        let depth_stencil = depth.then(|| wgpu::DepthStencilState {
            format: TextureFormat::Depth32Float,
            depth_write_enabled: Some(matches!(
                state.depth,
                DepthState::TestWrite | DepthState::TestCovered | DepthState::Overwrite
            )),
            depth_compare: Some(match state.depth {
                DepthState::Off | DepthState::Always | DepthState::Overwrite => {
                    CompareFunction::Always
                }
                DepthState::TestCovered => CompareFunction::LessEqual,
                _ => CompareFunction::Less,
            }),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        });
        let native = device
            .native()
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(shader.label),
                layout: Some(&layout.native),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(shader.vertex),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(shader.fragment),
                    targets: &color_targets,
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    strip_index_format: None,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: match state.cull {
                        Culling::None => None,
                        Culling::Back => Some(wgpu::Face::Back),
                    },
                    unclipped_depth: false,
                    polygon_mode: wgpu::PolygonMode::Fill,
                    conservative: false,
                },
                depth_stencil,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: pipeline_cache.as_ref(),
            });
        if let Some(held) = &pipeline_cache {
            store.finish(key, &opened, held.get_data());
        }
        Self {
            device: device.clone(),
            native,
            layout,
            shader,
            formats,
            depth,
        }
    }

    pub fn formats(&self) -> &[TextureFormat] {
        &self.formats
    }

    pub fn label(&self) -> &'static str {
        self.shader.label
    }

    pub fn bind_group(&self, group: u32, entries: &[Binding<'_>]) -> BindGroup {
        let layout = self.layout.groups.get(group as usize).unwrap_or_else(|| {
            panic!(
                "the graphics program {} declares {} bind groups where {group} is requested",
                self.shader.label,
                self.layout.groups.len(),
            )
        });
        bind_group(&self.device, layout, group, entries, self.shader.label)
    }

    pub(crate) fn native(&self) -> &wgpu::RenderPipeline {
        &self.native
    }

    pub(crate) fn device(&self) -> &Device {
        &self.device
    }

    pub(crate) fn depth(&self) -> bool {
        self.depth
    }

    pub fn group_layout(&self, group: u32) -> ResourceId {
        self.layout.groups[group as usize].id
    }

    pub fn group_count(&self) -> u32 {
        self.layout.groups.len() as u32
    }
}

impl ComputePipeline {
    pub fn new(device: &Device, shader: &'static ComputeShader) -> Self {
        crate::shader::group_count(shader.bindings, shader.label, true);
        assert!(
            shader.workgroup <= device.limits().max_compute_workgroup_size_x
                && shader.workgroup <= device.limits().max_compute_invocations_per_workgroup,
            "the kernel {} dispatches {} invocations the device cannot run",
            shader.label,
            shader.workgroup,
        );
        let layout = Arc::new(pipeline_layout(
            device,
            None,
            shader.bindings,
            shader.label,
            false,
        ));
        let module = device
            .cache()
            .shader(device.native(), shader.label, shader.source);
        let store = device.pipelines();
        let key = compute_key(store, shader);
        let opened = store.open(key);
        let pipeline_cache = open_pipeline_cache(device, shader.label, &opened);
        let native = device
            .native()
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(shader.label),
                layout: Some(&layout.native),
                module: &module,
                entry_point: Some(shader.entry),
                compilation_options: Default::default(),
                cache: pipeline_cache.as_ref(),
            });
        if let Some(held) = &pipeline_cache {
            store.finish(key, &opened, held.get_data());
        }
        Self {
            device: device.clone(),
            native,
            layout,
            shader,
        }
    }

    pub fn label(&self) -> &'static str {
        self.shader.label
    }

    pub fn bind_group(&self, group: u32, entries: &[Binding<'_>]) -> BindGroup {
        let layout = self.layout.groups.get(group as usize).unwrap_or_else(|| {
            panic!(
                "the kernel {} declares {} bind groups where {group} is requested",
                self.shader.label,
                self.layout.groups.len(),
            )
        });
        bind_group(&self.device, layout, group, entries, self.shader.label)
    }

    pub(crate) fn native(&self) -> &wgpu::ComputePipeline {
        &self.native
    }

    pub(crate) fn device(&self) -> &Device {
        &self.device
    }

    pub fn group_layout(&self, group: u32) -> ResourceId {
        self.layout.groups[group as usize].id
    }

    pub fn group_count(&self) -> u32 {
        self.layout.groups.len() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{Gpu, GpuRequest, GpuUnavailable};
    use crate::pipeline_cache::PipelineCacheStats;
    use std::path::PathBuf;

    const SOURCE: &str =
        "@vertex fn vertex(@builtin(vertex_index) held: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
}
@fragment fn fragment() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}";

    const COMPUTE: &str = "@compute @workgroup_size(1) fn main() {}";

    const GRAPHICS: GraphicsShader = GraphicsShader {
        label: "cache test graphics",
        source: SOURCE,
        vertex: "vertex",
        fragment: "fragment",
        bindings: &[],
        targets: 1,
        tables: None,
    };

    const KERNEL: ComputeShader = ComputeShader {
        label: "cache test compute",
        source: COMPUTE,
        entry: "main",
        bindings: &[],
        workgroup: 1,
    };

    fn temp(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("dome-pipeline-run-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn keys_cover_shader_sources_and_pipeline_descriptors() {
        let store = PipelineStore::new(None, String::from("adapter"), 1);
        let targets = [ColorTarget::opaque(TextureFormat::Rgba8Unorm)];
        let base = graphics_key(&store, &GRAPHICS, &targets, PipelineState::SCREEN);
        assert_eq!(
            base,
            graphics_key(&store, &GRAPHICS, &targets, PipelineState::SCREEN)
        );
        let other_source = GraphicsShader {
            source: "@vertex fn vertex(@builtin(vertex_index) held: u32) -> @builtin(position) vec4<f32> { return vec4<f32>(1.0, 0.0, 0.0, 1.0); }",
            ..GRAPHICS
        };
        assert_ne!(
            base,
            graphics_key(&store, &other_source, &targets, PipelineState::SCREEN)
        );
        let other_target = [ColorTarget::opaque(TextureFormat::Rgba8UnormSrgb)];
        assert_ne!(
            base,
            graphics_key(&store, &GRAPHICS, &other_target, PipelineState::SCREEN)
        );
        let blended = [ColorTarget::opaque(TextureFormat::Rgba8Unorm).premultiplied()];
        assert_ne!(
            base,
            graphics_key(&store, &GRAPHICS, &blended, PipelineState::SCREEN)
        );
        let silent = [ColorTarget::silent(TextureFormat::Rgba8Unorm)];
        assert_ne!(
            base,
            graphics_key(&store, &GRAPHICS, &silent, PipelineState::SCREEN)
        );
        assert_ne!(
            base,
            graphics_key(&store, &GRAPHICS, &targets, PipelineState::OVERLAY)
        );
        assert_ne!(
            base,
            graphics_key(
                &store,
                &GRAPHICS,
                &targets,
                PipelineState::SCREEN.culled(Culling::Back)
            )
        );
        let kernel = compute_key(&store, &KERNEL);
        assert_eq!(kernel, compute_key(&store, &KERNEL));
        let other_entry = ComputeShader {
            entry: "other",
            ..KERNEL
        };
        assert_ne!(kernel, compute_key(&store, &other_entry));
        let other_workgroup = ComputeShader {
            workgroup: 2,
            ..KERNEL
        };
        assert_ne!(kernel, compute_key(&store, &other_workgroup));
        let other_kernel_source = ComputeShader {
            source: "@compute @workgroup_size(1) fn main() { }",
            ..KERNEL
        };
        assert_ne!(kernel, compute_key(&store, &other_kernel_source));
    }

    #[test]
    fn disk_cache_hits_invalidates_and_recovers_pipelines() {
        let root = temp("cache");
        let request = GpuRequest {
            pipeline_cache: Some(root.clone()),
            ..Default::default()
        };
        let gpu = match Gpu::open(&request) {
            Ok(gpu) => gpu,
            Err(GpuUnavailable::NoAdapter(_) | GpuUnavailable::NoDevice(_)) => return,
            Err(error) => panic!("{error}"),
        };
        let device = gpu.device();
        if !device.pipeline_cache_enabled() {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let targets = [ColorTarget::opaque(TextureFormat::Rgba8Unorm)];
        let first = GraphicsPipeline::new(device, &GRAPHICS, &targets, PipelineState::SCREEN);
        let warmed = device.pipeline_cache_stats();
        drop(first);
        if warmed.writes == 0 {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let second = GraphicsPipeline::new(device, &GRAPHICS, &targets, PipelineState::SCREEN);
        let hit = device.pipeline_cache_stats();
        assert!(hit.hits > warmed.hits, "{hit:?}");
        assert_eq!(hit.writes, warmed.writes, "{hit:?}");
        drop(second);
        let mut files = std::fs::read_dir(&root)
            .expect("the pipeline cache directory opens")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|held| held == "pipeline"))
            .collect::<Vec<_>>();
        assert!(!files.is_empty());
        for path in files.drain(..) {
            let mut bytes = std::fs::read(&path).expect("the pipeline cache entry reads");
            let at = bytes.len() / 2;
            bytes[at] ^= 0xFF;
            std::fs::write(&path, bytes).expect("the pipeline cache entry corrupts");
        }
        let corrupted = GraphicsPipeline::new(device, &GRAPHICS, &targets, PipelineState::SCREEN);
        let invalidated = device.pipeline_cache_stats();
        assert!(invalidated.invalidated > hit.invalidated, "{invalidated:?}");
        assert!(invalidated.writes > hit.writes, "{invalidated:?}");
        drop(corrupted);
        let recovered = GraphicsPipeline::new(device, &GRAPHICS, &targets, PipelineState::SCREEN);
        let healed = device.pipeline_cache_stats();
        assert!(healed.hits > invalidated.hits, "{healed:?}");
        drop(recovered);
        drop(gpu);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn uncached_devices_report_empty_pipeline_stats() {
        let gpu = match Gpu::open(&GpuRequest {
            pipeline_cache: None,
            ..Default::default()
        }) {
            Ok(gpu) => gpu,
            Err(GpuUnavailable::NoAdapter(_) | GpuUnavailable::NoDevice(_)) => return,
            Err(error) => panic!("{error}"),
        };
        let device = gpu.device();
        if device.pipeline_cache_enabled() {
            return;
        }
        let _ = ComputePipeline::new(device, &KERNEL);
        let stats: PipelineCacheStats = device.pipeline_cache_stats();
        assert_eq!(stats, PipelineCacheStats::default());
    }
}
