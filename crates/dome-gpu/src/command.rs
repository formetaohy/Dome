use crate::binding::BindGroup;
use crate::buffer::{BufferBinding, BufferUsages, GpuBuffer};
use crate::commit::{Committed, SubmissionId, Ticket};
use crate::context::{Device, Queue};
use crate::failure::SubmissionFailure;
use crate::pipeline::{ComputePipeline, GraphicsPipeline};
use crate::query::PassTimestamps;
use crate::surface::SurfaceFrame;
use crate::texture::{Texture, TextureFormatExt, TextureRegion, TextureUsages};
use arrayvec::ArrayVec;
use std::ops::Range;

const ATTACHMENTS: usize = 4;
const GROUPS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DepthLoad {
    Clear,
    Keep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DepthOps {
    pub load: DepthLoad,
    pub store: bool,
}

impl DepthOps {
    pub const CLEAR: Self = Self {
        load: DepthLoad::Clear,
        store: false,
    };

    pub const CLEAR_STORED: Self = Self {
        load: DepthLoad::Clear,
        store: true,
    };

    pub const KEEP: Self = Self {
        load: DepthLoad::Keep,
        store: true,
    };
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Viewport {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        assert!(
            x >= 0.0 && y >= 0.0 && width > 0.0 && height > 0.0,
            "a viewport at ({x}, {y}) spans {width} by {height}"
        );
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub(crate) fn full(width: u32, height: u32) -> Self {
        Self::new(0.0, 0.0, width as f32, height as f32)
    }

    fn assert_within(self, width: u32, height: u32) {
        assert!(
            self.x + self.width <= width as f32 && self.y + self.height <= height as f32,
            "a viewport of {} by {} at ({}, {}) outruns a {width} by {height} target",
            self.width,
            self.height,
            self.x,
            self.y,
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scissor {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Scissor {
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        assert!(
            width > 0 && height > 0,
            "a scissor at ({x}, {y}) spans {width} by {height}"
        );
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub(crate) fn full(width: u32, height: u32) -> Self {
        Self::new(0, 0, width, height)
    }

    fn assert_within(self, width: u32, height: u32) {
        assert!(
            self.x
                .checked_add(self.width)
                .is_some_and(|right| right <= width)
                && self
                    .y
                    .checked_add(self.height)
                    .is_some_and(|bottom| bottom <= height),
            "a scissor of {} by {} at ({}, {}) outruns a {width} by {height} target",
            self.width,
            self.height,
            self.x,
            self.y,
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColorLoad {
    Clear([f32; 4]),
    Keep,
}

#[derive(Clone, Copy)]
pub struct ColorAttachment<'a> {
    pub texture: &'a Texture,
    pub load: ColorLoad,
}

fn held(texture: &Texture, load: ColorLoad) -> ColorAttachment<'_> {
    assert!(
        !texture.format().is_depth(),
        "a render pass paints into a colour attachment, not a depth one",
    );
    ColorAttachment { texture, load }
}

pub struct Pass<'a> {
    label: &'a str,
    color: ArrayVec<ColorAttachment<'a>, ATTACHMENTS>,
    level: u32,
    depth: Option<(&'a Texture, DepthOps)>,
    timestamps: Option<PassTimestamps<'a>>,
}

impl<'a> Pass<'a> {
    pub fn new(label: &'a str, color: &'a Texture, clear: [f32; 4]) -> Self {
        Self::single(label, color, ColorLoad::Clear(clear))
    }

    pub fn keep(label: &'a str, color: &'a Texture) -> Self {
        Self::single(label, color, ColorLoad::Keep)
    }

    fn single(label: &'a str, color: &'a Texture, load: ColorLoad) -> Self {
        let mut color_attachments = ArrayVec::new();
        color_attachments.push(held(color, load));
        Self {
            label,
            color: color_attachments,
            level: 0,
            depth: None,
            timestamps: None,
        }
    }

    pub fn cleared(self, color: &'a Texture, clear: [f32; 4]) -> Self {
        self.color(color, ColorLoad::Clear(clear))
    }

    pub fn kept(self, color: &'a Texture) -> Self {
        self.color(color, ColorLoad::Keep)
    }

    fn color(mut self, texture: &'a Texture, load: ColorLoad) -> Self {
        assert!(
            self.color.len() < ATTACHMENTS,
            "a render pass paints no more than {ATTACHMENTS} colour attachments",
        );
        self.color.push(held(texture, load));
        self
    }

    pub fn depth_only(label: &'a str, depth: &'a Texture) -> Self {
        assert!(
            depth.format().is_depth(),
            "a depth only pass writes into a depth attachment",
        );
        Self {
            label,
            color: ArrayVec::new(),
            level: 0,
            depth: Some((depth, DepthOps::CLEAR_STORED)),
            timestamps: None,
        }
    }

    pub fn depth_keep(label: &'a str, depth: &'a Texture) -> Self {
        assert!(
            depth.format().is_depth(),
            "a depth only pass writes into a depth attachment",
        );
        Self {
            label,
            color: ArrayVec::new(),
            level: 0,
            depth: Some((depth, DepthOps::KEEP)),
            timestamps: None,
        }
    }

    pub fn timed(self, timestamps: Option<PassTimestamps<'a>>) -> Self {
        Self { timestamps, ..self }
    }

    pub fn level(self, level: u32) -> Self {
        Self { level, ..self }
    }

    pub fn depth(self, texture: &'a Texture, ops: DepthOps) -> Self {
        assert!(
            texture.format().is_depth(),
            "a render pass tests against a depth attachment",
        );
        Self {
            depth: Some((texture, ops)),
            ..self
        }
    }
}

#[derive(Clone, Copy)]
pub enum Count<'a> {
    Direct {
        vertices: u32,
        instances: u32,
    },
    Indexed {
        indices: BufferBinding<'a>,
        arguments: BufferBinding<'a>,
        draws: u32,
    },
}

#[derive(Clone, Copy)]
pub struct Draw<'a> {
    pub pipeline: &'a GraphicsPipeline,
    pub groups: &'a [BindGroup],
    pub count: Count<'a>,
    pub viewport: Option<Viewport>,
    pub scissor: Option<Scissor>,
}

impl<'a> Draw<'a> {
    pub fn new(pipeline: &'a GraphicsPipeline, groups: &'a [BindGroup], vertices: u32) -> Self {
        Self {
            pipeline,
            groups,
            count: Count::Direct {
                vertices,
                instances: 1,
            },
            viewport: None,
            scissor: None,
        }
    }

    pub fn viewport(self, viewport: Viewport) -> Self {
        Self {
            viewport: Some(viewport),
            ..self
        }
    }

    pub fn scissor(self, scissor: Scissor) -> Self {
        Self {
            scissor: Some(scissor),
            ..self
        }
    }

    pub fn instances(self, instances: u32) -> Self {
        match self.count {
            Count::Direct { vertices, .. } => Self {
                count: Count::Direct {
                    vertices,
                    instances,
                },
                ..self
            },
            Count::Indexed { .. } => panic!("an indirect draw counts its instances on the device"),
        }
    }

    pub fn indirect(
        pipeline: &'a GraphicsPipeline,
        groups: &'a [BindGroup],
        indices: BufferBinding<'a>,
        arguments: BufferBinding<'a>,
        draws: u32,
    ) -> Self {
        Self {
            pipeline,
            groups,
            count: Count::Indexed {
                indices,
                arguments,
                draws,
            },
            viewport: None,
            scissor: None,
        }
    }
}

pub struct Render<'a> {
    native: wgpu::RenderPass<'a>,
    device: Device,
    width: u32,
    height: u32,
    formats: &'a [wgpu::TextureFormat],
    depth: bool,
    draws: u32,
    pipeline: Option<wgpu::RenderPipeline>,
    groups: [Option<wgpu::BindGroup>; GROUPS],
    viewport: Viewport,
    scissor: Scissor,
}

impl Render<'_> {
    fn bind(
        &mut self,
        pipeline: &wgpu::RenderPipeline,
        groups: [Option<&wgpu::BindGroup>; GROUPS],
    ) {
        if self.pipeline.as_ref() != Some(pipeline) {
            self.native.set_pipeline(pipeline);
            self.pipeline = Some(pipeline.clone());
        }
        for (index, group) in groups.into_iter().enumerate() {
            let Some(group) = group else {
                continue;
            };
            if self.groups[index].as_ref() == Some(group) {
                continue;
            }
            self.native.set_bind_group(index as u32, group, &[]);
            self.groups[index] = Some(group.clone());
        }
    }

    pub fn draw(&mut self, draw: Draw<'_>) {
        let Draw {
            pipeline,
            groups,
            count,
            viewport,
            scissor,
        } = draw;
        assert!(
            pipeline.device().same(&self.device),
            "a graphics pipeline crosses devices"
        );
        assert_eq!(
            pipeline.formats(),
            self.formats,
            "a draw writes the {:?} formats of its pipeline into a {:?} pass",
            pipeline.formats(),
            self.formats,
        );
        assert_eq!(
            pipeline.depth(),
            self.depth,
            "a draw of {} declares {} depth attachment where the pass holds {}",
            pipeline.label(),
            if pipeline.depth() { "a" } else { "no" },
            if self.depth { "one" } else { "none" },
        );
        assert_eq!(
            groups.len() as u32,
            pipeline.group_count(),
            "a draw binds every group of its pipeline"
        );
        assert!(
            groups.len() <= GROUPS,
            "a draw binds {} groups where a pass records {GROUPS}",
            groups.len(),
        );
        for (index, group) in groups.iter().enumerate() {
            let index = index as u32;
            assert_eq!(group.group(), index, "a draw binds its groups in order");
            assert_eq!(
                group.layout(),
                pipeline.group_layout(index),
                "a bind group belongs to another pipeline"
            );
        }
        match count {
            Count::Direct {
                vertices,
                instances,
            } => assert!(
                vertices > 0 && instances > 0,
                "a draw of no vertex or instance renders nothing"
            ),
            Count::Indexed {
                indices,
                arguments,
                draws,
            } => {
                assert!(draws > 0, "an indirect draw of no draw renders nothing");
                assert!(
                    arguments.size >= u64::from(draws) * 20,
                    "an indexed indirect draw of {draws} draws reads {} bytes at least where its arguments span {}",
                    arguments.size,
                    u64::from(draws) * 20,
                );
                assert!(
                    indices.buffer.device().same(&self.device)
                        && arguments.buffer.device().same(&self.device),
                    "an indirect draw crosses devices"
                );
                assert!(
                    indices.buffer.usage().contains(BufferUsages::INDEX),
                    "an indexed draw resolves its vertices through an index buffer"
                );
                assert!(
                    indices.offset.is_multiple_of(4) && indices.size.is_multiple_of(4),
                    "an indexed draw reads whole words of its index buffer"
                );
                assert!(
                    arguments.buffer.usage().contains(BufferUsages::INDIRECT),
                    "an indirect draw reads a buffer declared for indirect arguments"
                );
                assert!(
                    arguments.offset.is_multiple_of(4),
                    "an indirect draw reads its arguments on a word boundary"
                );
                assert!(
                    arguments.size >= 20,
                    "an indexed indirect draw reads {} bytes where its arguments span 20",
                    arguments.size
                );
            }
        }
        let viewport = viewport.unwrap_or_else(|| Viewport::full(self.width, self.height));
        viewport.assert_within(self.width, self.height);
        let scissor = scissor.unwrap_or_else(|| Scissor::full(self.width, self.height));
        scissor.assert_within(self.width, self.height);
        let mut held: [Option<&wgpu::BindGroup>; GROUPS] = std::array::from_fn(|_| None);
        for (index, group) in groups.iter().enumerate() {
            held[index] = Some(&group.native);
        }
        self.bind(pipeline.native(), held);
        if viewport != self.viewport {
            self.native.set_viewport(
                viewport.x,
                viewport.y,
                viewport.width,
                viewport.height,
                0.0,
                1.0,
            );
            self.viewport = viewport;
        }
        if scissor != self.scissor {
            self.native
                .set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
            self.scissor = scissor;
        }
        let issued = match count {
            Count::Direct { .. } => 1,
            Count::Indexed { draws, .. } => draws,
        };
        match count {
            Count::Direct {
                vertices,
                instances,
            } => self.native.draw(0..vertices, 0..instances),
            Count::Indexed {
                indices,
                arguments,
                draws,
            } => {
                self.native.set_index_buffer(
                    indices
                        .buffer
                        .native()
                        .slice(indices.offset..indices.offset + indices.size),
                    wgpu::IndexFormat::Uint32,
                );
                self.native.multi_draw_indexed_indirect(
                    arguments.buffer.native(),
                    arguments.offset,
                    draws,
                );
            }
        }
        self.draws += issued;
    }
}

pub struct Submission {
    device: Device,
    label: String,
    encoder: wgpu::CommandEncoder,
    surface: Option<wgpu::SurfaceTexture>,
    scope: Option<wgpu::ErrorScopeGuard>,
    fault: Option<SubmissionFailure>,
    draws: u32,
    ticket: Ticket,
}

impl Submission {
    pub fn new(device: &Device, label: &str) -> Self {
        let scope = device
            .native()
            .push_error_scope(wgpu::ErrorFilter::Validation);
        Self {
            device: device.clone(),
            label: String::from(label),
            encoder: device
                .native()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) }),
            surface: None,
            scope: Some(scope),
            fault: None,
            draws: 0,
            ticket: Ticket::open(device),
        }
    }

    pub fn id(&self) -> SubmissionId {
        self.ticket.id()
    }

    pub fn draws(&self) -> u32 {
        self.draws
    }

    fn close(label: &str, fault: &mut Option<SubmissionFailure>, scope: wgpu::ErrorScopeGuard) {
        let Some(error) = pollster::block_on(scope.pop()) else {
            return;
        };
        if fault.is_none() {
            *fault = Some(SubmissionFailure::of(label, None, error.to_string()));
        }
    }

    pub(crate) fn resolve(&mut self, set: &wgpu::QuerySet, range: Range<u32>, target: &GpuBuffer) {
        assert!(
            target.device().same(&self.device),
            "a query resolve crosses devices"
        );
        assert!(
            target.usage().contains(BufferUsages::QUERY_RESOLVE),
            "a query resolve writes a buffer declared for query resolves"
        );
        assert!(
            range.start < range.end && range.end.saturating_sub(range.start).is_multiple_of(2),
            "a query resolve covers the {range:?} passes it writes two ticks per",
        );
        assert!(
            u64::from(range.end) * 8 <= target.size(),
            "a query resolve outruns the {} byte buffer it writes",
            target.size(),
        );
        self.encoder
            .resolve_query_set(set, range, target.native(), 0);
    }

    pub fn copy(
        &mut self,
        source: &GpuBuffer,
        source_offset: u64,
        target: &GpuBuffer,
        target_offset: u64,
        bytes: u64,
    ) {
        assert!(
            source.device().same(&self.device) && target.device().same(&self.device),
            "a transfer crosses compute devices"
        );
        assert!(
            source.usage().contains(BufferUsages::COPY_SRC)
                && target.usage().contains(BufferUsages::COPY_DST),
            "a transfer requires a copy source and destination"
        );
        assert!(
            bytes > 0
                && bytes.is_multiple_of(4)
                && source_offset.is_multiple_of(4)
                && target_offset.is_multiple_of(4)
        );
        assert!(
            source_offset
                .checked_add(bytes)
                .is_some_and(|end| end <= source.size())
        );
        assert!(
            target_offset
                .checked_add(bytes)
                .is_some_and(|end| end <= target.size())
        );
        assert!(
            source.identity() != target.identity()
                || source_offset + bytes <= target_offset
                || target_offset + bytes <= source_offset,
            "a copy cannot overlap itself"
        );
        self.encoder.copy_buffer_to_buffer(
            source.native(),
            source_offset,
            target.native(),
            target_offset,
            bytes,
        );
    }

    pub fn clear(&mut self, buffer: &GpuBuffer, offset: u64, bytes: u64) {
        assert!(
            buffer.device().same(&self.device),
            "a clear crosses compute devices"
        );
        assert!(
            buffer.usage().contains(BufferUsages::COPY_DST),
            "a clear requires a copy destination"
        );
        assert!(offset.is_multiple_of(4) && bytes > 0 && bytes.is_multiple_of(4));
        assert!(
            offset
                .checked_add(bytes)
                .is_some_and(|end| end <= buffer.size())
        );
        self.encoder
            .clear_buffer(buffer.native(), offset, Some(bytes));
    }

    pub fn dispatch(&mut self, pipeline: &ComputePipeline, group: &BindGroup, groups: [u32; 3]) {
        self.compute(pipeline.label())
            .dispatch(pipeline, group, groups);
    }

    pub fn compute<'a>(&'a mut self, label: &'a str) -> Compute<'a> {
        self.timed_compute(label, None)
    }

    pub fn timed_compute<'a>(
        &'a mut self,
        label: &'a str,
        timestamps: Option<PassTimestamps<'a>>,
    ) -> Compute<'a> {
        Compute {
            pass: self
                .encoder
                .begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some(label),
                    timestamp_writes: timestamps.as_ref().map(|held| held.compute_writes()),
                }),
            device: self.device.clone(),
        }
    }

    pub fn render(&mut self, pass: Pass<'_>, record: impl FnOnce(&mut Render<'_>)) -> u32 {
        let Pass {
            label,
            color,
            level,
            depth,
            timestamps,
        } = pass;
        assert!(
            !color.is_empty() || depth.is_some(),
            "a render pass paints a colour or a depth attachment"
        );
        let mut extent = None;
        for attachment in &color {
            let held = attachment.texture;
            assert!(
                held.device().same(&self.device),
                "a render pass crosses devices"
            );
            assert!(
                held.usages().contains(TextureUsages::RENDER_ATTACHMENT),
                "a render pass draws into a render attachment"
            );
            assert!(
                level < held.mip_count(),
                "a render pass draws into the level {level} of a {} level texture",
                held.mip_count(),
            );
            let held = held.level_extent(level);
            assert!(
                extent.is_none_or(|held_extent| held_extent == held),
                "a {held:?} pass mixes colour attachments of another extent",
            );
            extent = Some(held);
        }
        if let Some((held, _)) = &depth {
            assert!(
                held.device().same(&self.device),
                "a render pass crosses devices"
            );
            assert!(
                held.usages().contains(TextureUsages::RENDER_ATTACHMENT),
                "a render pass tests against a render attachment"
            );
            assert!(
                held.format() == wgpu::TextureFormat::Depth32Float,
                "a render pass tests against a {:?} depth attachment",
                held.format(),
            );
            let held_extent = (held.width(), held.height());
            assert!(
                extent.is_none_or(|extent| extent == held_extent),
                "a {held_extent:?} pass loads a depth texture of another extent",
            );
            extent = Some(held_extent);
        }
        let (width, height) = extent.expect("a render pass names an attachment");
        let mut formats = ArrayVec::<wgpu::TextureFormat, ATTACHMENTS>::new();
        let mut color_views = ArrayVec::<wgpu::TextureView, ATTACHMENTS>::new();
        for attachment in &color {
            formats.push(attachment.texture.format());
            color_views.push(attachment.texture.level_view(level));
        }
        let depth_view = depth.map(|(held, _)| held.level_view(0));
        let mut color_attachments = ArrayVec::<_, ATTACHMENTS>::new();
        for (view, attachment) in color_views.iter().zip(&color) {
            color_attachments.push(Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: match attachment.load {
                        ColorLoad::Clear(clear) => wgpu::LoadOp::Clear(wgpu::Color {
                            r: f64::from(clear[0]),
                            g: f64::from(clear[1]),
                            b: f64::from(clear[2]),
                            a: f64::from(clear[3]),
                        }),
                        ColorLoad::Keep => wgpu::LoadOp::Load,
                    },
                    store: wgpu::StoreOp::Store,
                },
            }));
        }
        let depth_attachment = depth_view.as_ref().zip(depth).map(|(view, (_, ops))| {
            wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: Some(wgpu::Operations {
                    load: match ops.load {
                        DepthLoad::Clear => wgpu::LoadOp::Clear(1.0),
                        DepthLoad::Keep => wgpu::LoadOp::Load,
                    },
                    store: if ops.store {
                        wgpu::StoreOp::Store
                    } else {
                        wgpu::StoreOp::Discard
                    },
                }),
                stencil_ops: None,
            }
        });
        let mut render = Render {
            native: self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &color_attachments,
                depth_stencil_attachment: depth_attachment,
                timestamp_writes: timestamps.as_ref().map(|held| held.render_writes()),
                occlusion_query_set: None,
                multiview_mask: None,
            }),
            device: self.device.clone(),
            width,
            height,
            formats: &formats,
            depth: depth.is_some(),
            draws: 0,
            pipeline: None,
            groups: std::array::from_fn(|_| None),
            viewport: Viewport::full(width, height),
            scissor: Scissor::full(width, height),
        };
        record(&mut render);
        let draws = render.draws;
        drop(render);
        self.draws += draws;
        draws
    }

    pub fn write_texture(&mut self, texture: &Texture, level: u32, pixels: &[u8]) {
        let (width, height) = texture.level_extent(level);
        let region = TextureRegion::new(0, 0, width, height);
        let row = texture.level_row_bytes(level);
        self.write_texture_region(texture, level, region, row, pixels);
    }

    pub fn write_texture_region(
        &mut self,
        texture: &Texture,
        level: u32,
        region: TextureRegion,
        row_pitch: u64,
        pixels: &[u8],
    ) {
        assert!(
            texture.device().same(&self.device),
            "a texture upload crosses devices"
        );
        assert!(
            texture.usages().contains(TextureUsages::COPY_DST),
            "a texture upload requires a copy destination"
        );
        let (width, height) = texture.level_extent(level);
        region.assert_within(width, height);
        let texel = u64::from(texture.format().bytes_per_texel());
        let row = u64::from(region.width) * texel;
        assert!(
            row_pitch >= row && row_pitch.is_multiple_of(texel),
            "a region of {row} byte rows reads them {row_pitch} apart",
        );
        assert!(
            pixels.len() as u64 >= row_pitch * u64::from(region.height - 1) + row,
            "a region {region:?} upload writes {} bytes where {} come in at a {row_pitch} byte pitch",
            row_pitch * u64::from(region.height - 1) + row,
            pixels.len(),
        );
        texture.touch();
        self.device.native_queue().write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: texture.native(),
                mip_level: texture.native_level(level),
                origin: wgpu::Origin3d {
                    x: region.x,
                    y: region.y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row_pitch as u32),
                rows_per_image: Some(region.height),
            },
            wgpu::Extent3d {
                width: region.width,
                height: region.height,
                depth_or_array_layers: 1,
            },
        );
    }

    pub fn copy_texture(&mut self, texture: &Texture, target: &GpuBuffer, target_offset: u64) {
        assert!(
            texture.device().same(&self.device) && target.device().same(&self.device),
            "a texture readback crosses devices"
        );
        assert!(
            target.usage().contains(BufferUsages::COPY_DST),
            "a texture readback requires a copy destination"
        );
        assert!(
            texture.usages().contains(TextureUsages::COPY_SRC),
            "a texture readback requires a copy source"
        );
        assert!(
            target_offset.is_multiple_of(Texture::READBACK_ALIGNMENT),
            "a texture readback starts on a 256 byte boundary"
        );
        assert!(
            target_offset
                .checked_add(texture.readback_bytes())
                .is_some_and(|end| end <= target.size()),
            "a texture of {} bytes outruns its readback buffer",
            texture.readback_bytes()
        );
        let (width, height) = texture.level_extent(0);
        self.encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: texture.native(),
                mip_level: texture.native_level(0),
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: target.native(),
                layout: wgpu::TexelCopyBufferLayout {
                    offset: target_offset,
                    bytes_per_row: Some(texture.level_row_stride(0) as u32),
                    rows_per_image: Some(texture.level_row_count(0)),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }

    pub fn copy_texture_region(
        &mut self,
        source: &Texture,
        region: TextureRegion,
        target: &Texture,
        origin_x: u32,
        origin_y: u32,
    ) {
        assert!(
            source.device().same(&self.device) && target.device().same(&self.device),
            "a texture copy crosses devices"
        );
        assert!(
            source.usages().contains(TextureUsages::COPY_SRC),
            "a texture copy requires a copy source texture"
        );
        assert!(
            target.usages().contains(TextureUsages::COPY_DST),
            "a texture copy requires a copy destination texture"
        );
        let (source_width, source_height) = source.level_extent(0);
        region.assert_within(source_width, source_height);
        let (target_width, target_height) = target.level_extent(0);
        assert!(
            origin_x
                .checked_add(region.width)
                .is_some_and(|end| end <= target_width)
                && origin_y
                    .checked_add(region.height)
                    .is_some_and(|end| end <= target_height),
            "a texture copy of {} by {} at ({origin_x}, {origin_y}) outruns its {} by {} destination",
            region.width,
            region.height,
            target_width,
            target_height,
        );
        self.encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: source.native(),
                mip_level: source.native_level(0),
                origin: wgpu::Origin3d {
                    x: region.x,
                    y: region.y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: target.native(),
                mip_level: target.native_level(0),
                origin: wgpu::Origin3d {
                    x: origin_x,
                    y: origin_y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: region.width,
                height: region.height,
                depth_or_array_layers: 1,
            },
        );
    }

    pub fn present(&mut self, mut frame: SurfaceFrame) {
        assert!(
            self.surface.is_none(),
            "a submission presents one surface frame"
        );
        assert!(
            frame.device().same(&self.device),
            "a submission presents another device's surface frame"
        );
        assert!(
            frame.token.valid(),
            "a surface frame outlived the swapchain it was acquired from",
        );
        self.surface = frame.surface.take();
    }

    pub fn submit(mut self, queue: &Queue) -> Result<Committed, SubmissionFailure> {
        assert!(
            self.device.same(queue.device()),
            "a submission crosses compute devices"
        );
        if self.fault.is_none() {
            let message = if queue.device().lost() {
                Some(String::from("the graphics device is lost"))
            } else {
                #[cfg(feature = "testing")]
                {
                    queue.device().take_injected_failure()
                }
                #[cfg(not(feature = "testing"))]
                {
                    None
                }
            };
            if let Some(message) = message {
                self.fault = Some(SubmissionFailure::of(&self.label, None, message));
            }
        }
        if self.fault.is_some() {
            if let Some(scope) = self.scope.take() {
                Self::close(&self.label, &mut self.fault, scope);
            }
            let fault = self
                .fault
                .take()
                .expect("a submission reports the fault its commands raised");
            return Err(fault);
        }
        let Self {
            device: _,
            label,
            encoder,
            surface,
            scope,
            fault: _,
            draws: _,
            mut ticket,
        } = self;
        let scope = scope.expect("a submission holds the error scope it opened");
        let index = queue.native().submit([encoder.finish()]);
        let mut fault = None;
        Self::close(&label, &mut fault, scope);
        if let Some(surface) = surface
            && fault.is_none()
        {
            queue.native().present(surface);
        }
        let id = ticket.id();
        ticket.disarm();
        match fault {
            Some(fault) => Err(fault),
            None => Ok(Committed::new(id, index)),
        }
    }
}

pub struct Compute<'a> {
    pass: wgpu::ComputePass<'a>,
    device: Device,
}

impl Compute<'_> {
    pub fn dispatch(&mut self, pipeline: &ComputePipeline, group: &BindGroup, groups: [u32; 3]) {
        assert!(
            pipeline.device().same(&self.device),
            "a pipeline crosses compute devices"
        );
        assert_eq!(
            pipeline.group_count(),
            1,
            "a compute dispatch binds one group"
        );
        assert!(group.group() == 0, "a compute dispatch binds group zero");
        assert_eq!(
            group.layout(),
            pipeline.group_layout(0),
            "a group belongs to another pipeline"
        );
        let limits = self.device.limits();
        assert!(
            groups
                .iter()
                .all(|count| *count > 0 && *count <= limits.max_compute_workgroups_per_dimension),
            "a dispatch exceeds the workgroup grid"
        );
        self.pass.set_pipeline(pipeline.native());
        self.pass.set_bind_group(0, &group.native, &[]);
        self.pass
            .dispatch_workgroups(groups[0], groups[1], groups[2]);
    }
}
