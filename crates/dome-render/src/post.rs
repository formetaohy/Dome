use crate::abi::{BloomRecord, BloomUpRecord, TonemapRecord};
use crate::program;
use dome_gpu::{
    AddressMode, Binding, BufferUsages, ColorTarget, ComputePipeline, Device, Draw, FilterMode,
    GpuBuffer, GraphicsPipeline, MipFilter, Pass, PipelineState, Queue, Readback, Resident,
    Sampler, SamplerDesc, Scissor, Submission, Texture, TextureFormat, TextureRegion,
    TextureUsages, Timestamps, Timing, Viewport,
};
use std::mem::size_of;

const BLOOM_LEVELS: usize = 5;
const BLOOM_THRESHOLD: f32 = 1.0;
const BLOOM_KNEE: f32 = 0.5;
const BLOOM_INTENSITY: f32 = 0.08;
const FULLSCREEN_VERTICES: u32 = 3;
const HDR_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const BLOOM_BYTES: u64 = size_of::<BloomRecord>() as u64;
const BLOOM_UP_BYTES: u64 = size_of::<BloomUpRecord>() as u64;
const TONEMAP_BYTES: u64 = size_of::<TonemapRecord>() as u64;
const CLEAR: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

const _: () = assert!(
    BLOOM_LEVELS >= 2,
    "a bloom chain upsamples the levels it downsamples",
);

struct Settings {
    buffer: GpuBuffer,
    extract: u64,
    down: Vec<u64>,
    up: Vec<u64>,
    tonemap: u64,
    transmit: Vec<u64>,
}

struct Screen {
    hdr: Texture,
    lit: Texture,
    transmission: Texture,
    depth_copy: Texture,
    down: Vec<Texture>,
    up: Vec<Texture>,
    settings: Settings,
    gain_partials: GpuBuffer,
    gain_total: GpuBuffer,
    gain_tiles: u32,
}

struct Layout {
    bytes: Vec<u8>,
    alignment: u64,
}

impl Layout {
    fn push(&mut self, record: &[u8]) -> u64 {
        let offset = (self.bytes.len() as u64).next_multiple_of(self.alignment);
        self.bytes.resize(offset as usize, 0);
        self.bytes.extend_from_slice(record);
        offset
    }
}

pub(crate) struct Post {
    extract: GraphicsPipeline,
    down: GraphicsPipeline,
    up: GraphicsPipeline,
    tonemap: GraphicsPipeline,
    transmit: GraphicsPipeline,
    depth_copy: GraphicsPipeline,
    gain_tiles: ComputePipeline,
    gain_reduce: ComputePipeline,
    nearest: Sampler,
    filter: Sampler,
    scene_filter: Sampler,
    vertical: f32,
    screen: Option<Screen>,
    extract_settings: Resident,
    extract_source: Resident,
    down_settings: Vec<Resident>,
    down_sources: Vec<Resident>,
    up_settings: Vec<Resident>,
    up_sources: Vec<Resident>,
    tonemap_settings: Resident,
    tonemap_source: Resident,
}

pub(crate) struct TonemapTarget<'a> {
    pub(crate) texture: &'a Texture,
    pub(crate) clear: bool,
    pub(crate) viewport: Option<Viewport>,
    pub(crate) scissor: Option<Scissor>,
}

impl Post {
    pub(crate) fn new(device: &Device, format: TextureFormat) -> Self {
        Self {
            extract: GraphicsPipeline::new(
                device,
                program::bloom_extract(),
                &[ColorTarget::opaque(HDR_FORMAT)],
                PipelineState::SCREEN,
            ),
            down: GraphicsPipeline::new(
                device,
                program::bloom_down(),
                &[ColorTarget::opaque(HDR_FORMAT)],
                PipelineState::SCREEN,
            ),
            up: GraphicsPipeline::new(
                device,
                program::bloom_up(),
                &[ColorTarget::opaque(HDR_FORMAT)],
                PipelineState::SCREEN,
            ),
            tonemap: GraphicsPipeline::new(
                device,
                program::tonemap(),
                &[ColorTarget::opaque(format)],
                PipelineState::SCREEN,
            ),
            transmit: GraphicsPipeline::new(
                device,
                program::transmission_down(),
                &[ColorTarget::opaque(HDR_FORMAT)],
                PipelineState::SCREEN,
            ),
            depth_copy: GraphicsPipeline::new(
                device,
                program::depth_copy(),
                &[ColorTarget::opaque(TextureFormat::R32Float)],
                PipelineState::SCREEN,
            ),
            gain_tiles: ComputePipeline::new(device, program::reflection_gain_tiles()),
            gain_reduce: ComputePipeline::new(device, program::reflection_gain_reduce()),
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
            filter: Sampler::new(
                device,
                SamplerDesc {
                    min_filter: FilterMode::Linear,
                    mag_filter: FilterMode::Linear,
                    mip_filter: MipFilter::Nearest,
                    address_mode_u: AddressMode::ClampToEdge,
                    address_mode_v: AddressMode::ClampToEdge,
                    compare: None,
                },
            ),
            scene_filter: Sampler::new(
                device,
                SamplerDesc {
                    min_filter: FilterMode::Linear,
                    mag_filter: FilterMode::Linear,
                    mip_filter: MipFilter::Linear,
                    address_mode_u: AddressMode::ClampToEdge,
                    address_mode_v: AddressMode::ClampToEdge,
                    compare: None,
                },
            ),
            vertical: crate::frame::vertical(),
            screen: None,
            extract_settings: Resident::default(),
            extract_source: Resident::default(),
            down_settings: (0..BLOOM_LEVELS).map(|_| Resident::default()).collect(),
            down_sources: (0..BLOOM_LEVELS).map(|_| Resident::default()).collect(),
            up_settings: (0..BLOOM_LEVELS).map(|_| Resident::default()).collect(),
            up_sources: (0..BLOOM_LEVELS).map(|_| Resident::default()).collect(),
            tonemap_settings: Resident::default(),
            tonemap_source: Resident::default(),
        }
    }

    pub(crate) fn ensure(&mut self, device: &Device, queue: &Queue, width: u32, height: u32) {
        if self
            .screen
            .as_ref()
            .is_some_and(|screen| screen.hdr.width() == width && screen.hdr.height() == height)
        {
            return;
        }
        let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
        let copyable = usage | TextureUsages::COPY_SRC | TextureUsages::COPY_DST;
        let hdr = Texture::new(device, "dome hdr", width, height, 1, HDR_FORMAT, copyable);
        let lit = Texture::new(device, "dome lit", width, height, 1, HDR_FORMAT, copyable);
        let transmission = Texture::new(
            device,
            "dome transmission",
            width,
            height,
            Texture::full_mip_levels(width, height),
            HDR_FORMAT,
            usage,
        );
        let depth_copy = Texture::new(
            device,
            "dome depth copy",
            width,
            height,
            1,
            TextureFormat::R32Float,
            usage,
        );
        let dimensions = dimensions_of(width, height);
        let levels = dimensions
            .iter()
            .map(|(level_width, level_height)| {
                Texture::new(
                    device,
                    "dome bloom",
                    *level_width,
                    *level_height,
                    1,
                    HDR_FORMAT,
                    usage,
                )
            })
            .collect::<Vec<_>>();
        let ups = dimensions[..dimensions.len() - 1]
            .iter()
            .map(|(level_width, level_height)| {
                Texture::new(
                    device,
                    "dome bloom up",
                    *level_width,
                    *level_height,
                    1,
                    HDR_FORMAT,
                    usage,
                )
            })
            .collect::<Vec<_>>();
        let mut layout = Layout {
            bytes: Vec::new(),
            alignment: device.binding_alignment().max(4),
        };
        let extract = layout.push(bytemuck::bytes_of(&BloomRecord {
            source_width: width as f32,
            source_height: height as f32,
            vertical: self.vertical,
            threshold: BLOOM_THRESHOLD,
            knee: BLOOM_KNEE,
        }));
        let down = (1..levels.len())
            .map(|index| {
                let source = &levels[index - 1];
                layout.push(bytemuck::bytes_of(&BloomRecord {
                    source_width: source.width() as f32,
                    source_height: source.height() as f32,
                    vertical: self.vertical,
                    threshold: 0.0,
                    knee: 0.0,
                }))
            })
            .collect();
        let up = (0..levels.len() - 1)
            .map(|index| {
                let source = &levels[index + 1];
                layout.push(bytemuck::bytes_of(&BloomUpRecord {
                    source_width: source.width() as f32,
                    source_height: source.height() as f32,
                    vertical: self.vertical,
                }))
            })
            .collect();
        let tonemap = layout.push(bytemuck::bytes_of(&TonemapRecord {
            vertical: self.vertical,
            intensity: BLOOM_INTENSITY,
            source_width: width as f32,
            source_height: height as f32,
        }));
        let transmit = (0..transmission.mip_count())
            .map(|level| {
                let (source_width, source_height) = if level == 0 {
                    (width, height)
                } else {
                    transmission.level_extent(level - 1)
                };
                layout.push(bytemuck::bytes_of(&BloomRecord {
                    source_width: source_width as f32,
                    source_height: source_height as f32,
                    vertical: self.vertical,
                    threshold: 0.0,
                    knee: 0.0,
                }))
            })
            .collect();
        let buffer = GpuBuffer::new(
            device,
            "dome post settings",
            layout.bytes.len() as u64,
            BufferUsages::STORAGE | BufferUsages::COPY_DST,
        );
        buffer.write(queue, &layout.bytes);
        let gain_tiles = width.div_ceil(8) * height.div_ceil(8);
        let gain_partials = GpuBuffer::new(
            device,
            "dome reflection gain partials",
            u64::from(gain_tiles.max(1)) * 4,
            BufferUsages::STORAGE,
        );
        let gain_total = GpuBuffer::new(
            device,
            "dome reflection gain",
            4,
            BufferUsages::STORAGE | BufferUsages::COPY_SRC,
        );
        self.screen = Some(Screen {
            hdr,
            lit,
            transmission,
            depth_copy,
            down: levels,
            up: ups,
            gain_partials,
            gain_total,
            gain_tiles,
            settings: Settings {
                buffer,
                extract,
                down,
                up,
                tonemap,
                transmit,
            },
        });
    }

    pub(crate) fn hdr(&self) -> &Texture {
        &self
            .screen
            .as_ref()
            .expect("a post pipeline holds the frame it renders")
            .hdr
    }

    pub(crate) fn lit(&self) -> &Texture {
        &self
            .screen
            .as_ref()
            .expect("a post pipeline holds the frame it renders")
            .lit
    }

    pub(crate) fn transmission(&self) -> &Texture {
        &self
            .screen
            .as_ref()
            .expect("a post pipeline holds the frame it renders")
            .transmission
    }

    pub(crate) fn transmission_sampler(&self) -> &Sampler {
        &self.scene_filter
    }

    pub(crate) fn depth_copy(&self) -> &Texture {
        &self
            .screen
            .as_ref()
            .expect("a post pipeline holds the frame it renders")
            .depth_copy
    }

    pub(crate) fn transmit(&mut self, submission: &mut Submission, depth: &Texture) {
        let screen = self
            .screen
            .as_ref()
            .expect("a post pipeline holds the frame it renders");
        let frame_entries = [Binding::buffer(
            program::BLOOM_SETTINGS,
            screen
                .settings
                .buffer
                .binding(screen.settings.transmit[0], BLOOM_BYTES),
        )];
        let frame = self.depth_copy.bind_group(0, &frame_entries);
        let source_entries = [
            Binding::texture(program::DEPTH_SOURCE, depth),
            Binding::sampler(program::DEPTH_FILTER, &self.nearest),
        ];
        let source_group = self.depth_copy.bind_group(1, &source_entries);
        submission.render(
            Pass::new("depth copy", &screen.depth_copy, CLEAR),
            |render| {
                render.draw(Draw::new(
                    &self.depth_copy,
                    &[frame, source_group],
                    FULLSCREEN_VERTICES,
                ));
            },
        );
        for level in 0..screen.transmission.mip_count() {
            let source = if level == 0 {
                screen.hdr.clone()
            } else {
                screen.transmission.level(level - 1)
            };
            let frame_entries = [Binding::buffer(
                program::BLOOM_SETTINGS,
                screen
                    .settings
                    .buffer
                    .binding(screen.settings.transmit[level as usize], BLOOM_BYTES),
            )];
            let frame = self.transmit.bind_group(0, &frame_entries);
            let source_entries = [
                Binding::texture(program::TRANSMIT_SOURCE, &source),
                Binding::sampler(program::TRANSMIT_FILTER, &self.filter),
            ];
            let source_group = self.transmit.bind_group(1, &source_entries);
            submission.render(
                Pass::new("transmission", &screen.transmission, CLEAR).level(level),
                |render| {
                    render.draw(Draw::new(
                        &self.transmit,
                        &[frame, source_group],
                        FULLSCREEN_VERTICES,
                    ));
                },
            );
        }
    }

    pub(crate) fn snapshot(&self, submission: &mut Submission) {
        let screen = self
            .screen
            .as_ref()
            .expect("a post pipeline holds the frame it renders");
        submission.copy_texture_region(
            &screen.hdr,
            TextureRegion::new(0, 0, screen.hdr.width(), screen.hdr.height()),
            &screen.lit,
            0,
            0,
        );
    }

    pub(crate) fn measure(&self, submission: &mut Submission, readback: &mut Readback) {
        let screen = self
            .screen
            .as_ref()
            .expect("a post pipeline holds the frame it renders");
        let tiles = self.gain_tiles.bind_group(
            0,
            &[
                Binding::texture(program::GAIN_CURRENT, &screen.hdr),
                Binding::texture(program::GAIN_PREVIOUS, &screen.lit),
                Binding::buffer(
                    program::GAIN_PARTIALS,
                    screen
                        .gain_partials
                        .binding(0, u64::from(screen.gain_tiles.max(1)) * 4),
                ),
            ],
        );
        submission.dispatch(
            &self.gain_tiles,
            &tiles,
            [screen.gain_tiles.div_ceil(64).max(1), 1, 1],
        );
        let reduce = self.gain_reduce.bind_group(
            0,
            &[
                Binding::buffer(
                    program::GAIN_REDUCE_PARTIALS,
                    screen
                        .gain_partials
                        .binding(0, u64::from(screen.gain_tiles.max(1)) * 4),
                ),
                Binding::buffer(program::GAIN_TOTAL, screen.gain_total.binding(0, 4)),
            ],
        );
        submission.dispatch(&self.gain_reduce, &reduce, [1, 1, 1]);
        readback.copy(submission, &screen.gain_total, 4);
    }

    pub(crate) fn resolve(
        &mut self,
        submission: &mut Submission,
        source: &Texture,
        timings: Option<&Timestamps>,
    ) {
        let screen = self
            .screen
            .as_ref()
            .expect("a post pipeline holds the frame it renders");
        let settings = &screen.settings;
        let used = |offset: u64, bytes: u64| settings.buffer.binding(offset, bytes);
        let extract_entries = [Binding::buffer(
            program::BLOOM_SETTINGS,
            used(settings.extract, BLOOM_BYTES),
        )];
        let layout = self.extract.group_layout(0);
        let resident = &mut self.extract_settings;
        let extract = resident.resolve(layout, &extract_entries, || {
            self.extract.bind_group(0, &extract_entries)
        });
        let source_entries = [
            Binding::texture(program::EXTRACT_SOURCE, source),
            Binding::sampler(program::EXTRACT_FILTER, &self.filter),
        ];
        let layout = self.extract.group_layout(1);
        let resident = &mut self.extract_source;
        let source = resident.resolve(layout, &source_entries, || {
            self.extract.bind_group(1, &source_entries)
        });
        let span = timings.map(|held| held.open("bloom"));
        let begin = span.as_ref().map(Timing::begin);
        submission.render(
            Pass::new("bloom extract", &screen.down[0], CLEAR).timed(begin),
            |render| {
                render.draw(Draw::new(
                    &self.extract,
                    &[extract, source],
                    FULLSCREEN_VERTICES,
                ));
            },
        );
        for index in 1..screen.down.len() {
            let frame_entries = [Binding::buffer(
                program::BLOOM_SETTINGS,
                used(settings.down[index - 1], BLOOM_BYTES),
            )];
            let layout = self.down.group_layout(0);
            let resident = &mut self.down_settings[index - 1];
            let frame = resident.resolve(layout, &frame_entries, || {
                self.down.bind_group(0, &frame_entries)
            });
            let source_entries = [
                Binding::texture(program::DOWN_SOURCE, &screen.down[index - 1]),
                Binding::sampler(program::DOWN_FILTER, &self.filter),
            ];
            let layout = self.down.group_layout(1);
            let resident = &mut self.down_sources[index - 1];
            let source = resident.resolve(layout, &source_entries, || {
                self.down.bind_group(1, &source_entries)
            });
            submission.render(
                Pass::new("bloom down", &screen.down[index], CLEAR),
                |render| {
                    render.draw(Draw::new(&self.down, &[frame, source], FULLSCREEN_VERTICES));
                },
            );
        }
        for index in (0..screen.up.len()).rev() {
            let low = screen
                .up
                .get(index + 1)
                .unwrap_or(&screen.down[screen.down.len() - 1]);
            let frame_entries = [Binding::buffer(
                program::BLOOM_SETTINGS,
                used(settings.up[index], BLOOM_UP_BYTES),
            )];
            let layout = self.up.group_layout(0);
            let resident = &mut self.up_settings[index];
            let frame = resident.resolve(layout, &frame_entries, || {
                self.up.bind_group(0, &frame_entries)
            });
            let source_entries = [
                Binding::texture(program::UP_LOW, low),
                Binding::texture(program::UP_HIGH, &screen.down[index]),
                Binding::sampler(program::UP_FILTER, &self.filter),
            ];
            let layout = self.up.group_layout(1);
            let resident = &mut self.up_sources[index];
            let source = resident.resolve(layout, &source_entries, || {
                self.up.bind_group(1, &source_entries)
            });
            let end = match (&span, index == 0) {
                (Some(held), true) => Some(held.end()),
                _ => None,
            };
            submission.render(
                Pass::new("bloom up", &screen.up[index], CLEAR).timed(end),
                |render| {
                    render.draw(Draw::new(&self.up, &[frame, source], FULLSCREEN_VERTICES));
                },
            );
        }
    }

    pub(crate) fn tonemap(
        &mut self,
        submission: &mut Submission,
        output: TonemapTarget<'_>,
        source: &Texture,
        cover: &Texture,
        timings: Option<&Timestamps>,
    ) {
        let screen = self
            .screen
            .as_ref()
            .expect("a post pipeline holds the frame it renders");
        let target = output.texture;
        let settings = &screen.settings;
        let frame_entries = [Binding::buffer(
            program::TONEMAP_SETTINGS,
            settings.buffer.binding(settings.tonemap, TONEMAP_BYTES),
        )];
        let layout = self.tonemap.group_layout(0);
        let resident = &mut self.tonemap_settings;
        let frame = resident.resolve(layout, &frame_entries, || {
            self.tonemap.bind_group(0, &frame_entries)
        });
        let source_entries = [
            Binding::texture(program::TONEMAP_LIT, source),
            Binding::texture(program::TONEMAP_BLOOM, &screen.up[0]),
            Binding::sampler(program::TONEMAP_FILTER, &self.filter),
            Binding::texture(program::TONEMAP_COVER, cover),
        ];
        let layout = self.tonemap.group_layout(1);
        let resident = &mut self.tonemap_source;
        let source = resident.resolve(layout, &source_entries, || {
            self.tonemap.bind_group(1, &source_entries)
        });
        let pass = if output.clear {
            Pass::new("tonemap", target, CLEAR)
        } else {
            Pass::keep("tonemap", target)
        };
        submission.render(
            pass.timed(timings.map(|held| held.pass("tonemap"))),
            |render| {
                let groups = [frame, source];
                let mut draw = Draw::new(&self.tonemap, &groups, FULLSCREEN_VERTICES);
                if let Some(viewport) = output.viewport {
                    draw = draw.viewport(viewport);
                }
                if let Some(scissor) = output.scissor {
                    draw = draw.scissor(scissor);
                }
                render.draw(draw);
            },
        );
    }
}

fn dimensions_of(width: u32, height: u32) -> Vec<(u32, u32)> {
    let mut dimensions = Vec::with_capacity(BLOOM_LEVELS);
    let mut current = (width, height);
    for _ in 0..BLOOM_LEVELS {
        current = ((current.0 / 2).max(1), (current.1 / 2).max(1));
        dimensions.push(current);
    }
    dimensions
}

const _: () = assert!(
    BLOOM_BYTES == size_of::<BloomRecord>() as u64,
    "the bloom record keeps the layout its shader reads",
);
const _: () = assert!(
    BLOOM_UP_BYTES == size_of::<BloomUpRecord>() as u64,
    "the bloom up record keeps the layout its shader reads",
);
const _: () = assert!(
    TONEMAP_BYTES == size_of::<TonemapRecord>() as u64,
    "the tonemap record keeps the layout its shader reads",
);
