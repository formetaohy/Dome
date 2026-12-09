use crate::binding::{BindGroup, BindGroupLayout, Binding, bind_group, pipeline_layout};
use crate::context::Device;
use crate::identity::ResourceId;
use crate::shader::{ComputeShader, GraphicsShader};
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
                cache: None,
            });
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
        bind_group(
            &self.device,
            self.device.cache(),
            layout,
            group,
            entries,
            self.shader.label,
        )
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

    pub(crate) fn group_layout(&self, group: u32) -> ResourceId {
        self.layout.groups[group as usize].id
    }

    pub(crate) fn group_count(&self) -> u32 {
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
        let native = device
            .native()
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(shader.label),
                layout: Some(&layout.native),
                module: &module,
                entry_point: Some(shader.entry),
                compilation_options: Default::default(),
                cache: None,
            });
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
        bind_group(
            &self.device,
            self.device.cache(),
            layout,
            group,
            entries,
            self.shader.label,
        )
    }

    pub(crate) fn native(&self) -> &wgpu::ComputePipeline {
        &self.native
    }

    pub(crate) fn device(&self) -> &Device {
        &self.device
    }

    pub(crate) fn group_layout(&self, group: u32) -> ResourceId {
        self.layout.groups[group as usize].id
    }

    pub(crate) fn group_count(&self) -> u32 {
        self.layout.groups.len() as u32
    }
}
