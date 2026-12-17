use crate::abi::TransparentSetupRecord;
use crate::pool::Pool;
use crate::program;
use dome_gpu::{
    AddressMode, Binding, BufferBinding, BufferUsages, ColorTarget, Device, Draw, FilterMode,
    GpuBuffer, GraphicsPipeline, MipFilter, Pass, PipelineState, Queue, Resident, Sampler,
    SamplerDesc, Submission, Texture, TextureFormat, Timestamps,
};
use std::mem::size_of;

const SETTINGS_BYTES: u64 = size_of::<TransparentSetupRecord>() as u64;
const WORD_BYTES: u64 = 4;
const RESOLVE_VERTICES: u32 = 3;
const LIT_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

struct Screen {
    heads: GpuBuffer,
    settings: GpuBuffer,
    width: u32,
    height: u32,
    ratio: f32,
    near: f32,
    fresh: bool,
}

pub(crate) struct Transparency {
    resolve: GraphicsPipeline,
    pool: Pool,
    nearest: Sampler,
    screen: Option<Screen>,
    data_group: Resident,
    image_group: Resident,
}

impl Transparency {
    pub(crate) fn new(device: &Device) -> Self {
        Self {
            resolve: GraphicsPipeline::new(
                device,
                program::transparency_resolve(),
                &[
                    ColorTarget::opaque(LIT_FORMAT),
                    ColorTarget::opaque(LIT_FORMAT).attenuated(),
                ],
                PipelineState::SCREEN,
            ),
            pool: Pool::new(device),
            nearest: Sampler::new(
                device,
                SamplerDesc {
                    min_filter: FilterMode::Nearest,
                    mag_filter: FilterMode::Nearest,
                    mip_filter: MipFilter::Nearest,
                    address_mode_u: AddressMode::ClampToEdge,
                    address_mode_v: AddressMode::ClampToEdge,
                    compare: None,
                },
            ),
            screen: None,
            data_group: Resident::default(),
            image_group: Resident::default(),
        }
    }

    pub(crate) fn ensure(
        &mut self,
        device: &Device,
        queue: &Queue,
        width: u32,
        height: u32,
        ratio: f32,
        near: f32,
    ) {
        let pixels = width * height;
        self.pool.ensure(device, queue, pixels);
        if let Some(screen) = self.screen.as_mut()
            && screen.width == width
            && screen.height == height
        {
            if screen.ratio != ratio || screen.near != near {
                screen.ratio = ratio;
                screen.near = near;
                write_settings(&screen.settings, queue, width, height, ratio, near);
            }
            return;
        }
        let storage = BufferUsages::STORAGE | BufferUsages::COPY_DST;
        let heads = GpuBuffer::new(
            device,
            "dome oit heads",
            u64::from(pixels) * WORD_BYTES,
            storage,
        );
        let settings = GpuBuffer::new(device, "dome transparent settings", SETTINGS_BYTES, storage);
        write_settings(&settings, queue, width, height, ratio, near);
        self.screen = Some(Screen {
            heads,
            settings,
            width,
            height,
            ratio,
            near,
            fresh: true,
        });
    }

    pub(crate) fn adapt(
        &mut self,
        device: &Device,
        queue: &Queue,
    ) -> Result<(), dome_gpu::GpuFailure> {
        if self.screen.is_none() {
            return Ok(());
        }
        self.pool.adapt(device, queue)
    }

    pub(crate) fn prepare(&mut self, submission: &mut Submission) {
        if let Some(screen) = self.screen.as_mut()
            && screen.fresh
        {
            screen.fresh = false;
            submission.clear(&screen.heads, 0, screen.heads.size());
        }
        self.pool.reset(submission);
    }

    pub(crate) fn reset(&mut self) {
        if let Some(screen) = &mut self.screen {
            screen.fresh = true;
        }
    }

    pub(crate) fn feedback(&mut self, submission: &mut Submission) {
        self.pool.feedback(submission);
    }

    pub(crate) fn overflow(&self) -> Option<(&dome_gpu::GpuBuffer, u64)> {
        self.screen.as_ref().map(|_| self.pool.overflow())
    }

    pub(crate) fn committed(&mut self, committed: &dome_gpu::Committed) {
        self.pool.committed(committed);
    }

    pub(crate) fn settings(&self) -> BufferBinding<'_> {
        self.screen().settings.binding(0, SETTINGS_BYTES)
    }

    pub(crate) fn heads(&self) -> BufferBinding<'_> {
        let heads = &self.screen().heads;
        heads.binding(0, heads.size())
    }

    pub(crate) fn nodes(&self) -> BufferBinding<'_> {
        self.pool.nodes()
    }

    pub(crate) fn control(&self) -> BufferBinding<'_> {
        self.pool.control()
    }

    pub(crate) fn resolve(
        &mut self,
        submission: &mut Submission,
        source: &Texture,
        lit: &Texture,
        motion: &Texture,
        depth: &Texture,
        timings: Option<&Timestamps>,
    ) {
        let screen = self
            .screen
            .as_ref()
            .expect("a transparent frame slots its screen buffers");
        let data_entries = [
            Binding::buffer(
                program::RESOLVE_SETTINGS,
                screen.settings.binding(0, SETTINGS_BYTES),
            ),
            Binding::buffer(
                program::RESOLVE_HEADS,
                screen.heads.binding(0, screen.heads.size()),
            ),
            Binding::buffer(program::RESOLVE_NODES, self.pool.nodes()),
            Binding::texture(program::RESOLVE_DEPTH, depth),
        ];
        let layout = self.resolve.group_layout(0);
        let resident = &mut self.data_group;
        let data = resident.resolve(layout, &data_entries, || {
            self.resolve.bind_group(0, &data_entries)
        });
        let image_entries = [
            Binding::texture(program::RESOLVE_SOURCE, source),
            Binding::sampler(program::RESOLVE_FILTER, &self.nearest),
        ];
        let layout = self.resolve.group_layout(1);
        let resident = &mut self.image_group;
        let image = resident.resolve(layout, &image_entries, || {
            self.resolve.bind_group(1, &image_entries)
        });
        submission.render(
            Pass::keep("transparency", lit)
                .kept(motion)
                .timed(timings.map(|held| held.pass("transparency"))),
            |render| {
                render.draw(Draw::new(&self.resolve, &[data, image], RESOLVE_VERTICES));
            },
        );
    }

    fn screen(&self) -> &Screen {
        self.screen
            .as_ref()
            .expect("a transparent frame slots its screen buffers")
    }
}

fn write_settings(
    settings: &GpuBuffer,
    queue: &Queue,
    width: u32,
    height: u32,
    ratio: f32,
    near: f32,
) {
    settings.write(
        queue,
        bytemuck::bytes_of(&TransparentSetupRecord {
            width,
            height,
            ratio,
            near,
        }),
    );
}
