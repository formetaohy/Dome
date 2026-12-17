use crate::failure::{RenderFailure, SubmitPoint, submission_failure};
use crate::program;
use dome_gpu::{
    AddressMode, Binding, ColorTarget, Device, Draw, FilterMode, GraphicsPipeline, MipFilter, Pass,
    PipelineState, Queue, Sampler, SamplerDesc, Submission, Texture, TextureFormat, TextureUsages,
};

pub(crate) struct MipGenerator {
    linear: GraphicsPipeline,
    srgb: GraphicsPipeline,
    sampler: Sampler,
}

impl MipGenerator {
    pub(crate) fn new(device: &Device) -> Self {
        let pipeline = |format| {
            GraphicsPipeline::new(
                device,
                program::mip(),
                &[ColorTarget::opaque(format)],
                PipelineState::SCREEN,
            )
        };
        let linear = pipeline(TextureFormat::Rgba8Unorm);
        let srgb = pipeline(TextureFormat::Rgba8UnormSrgb);
        let sampler = Sampler::new(
            device,
            SamplerDesc {
                min_filter: FilterMode::Linear,
                mag_filter: FilterMode::Linear,
                mip_filter: MipFilter::Nearest,
                address_mode_u: AddressMode::ClampToEdge,
                address_mode_v: AddressMode::ClampToEdge,
                compare: None,
            },
        );
        Self {
            linear,
            srgb,
            sampler,
        }
    }

    pub(crate) fn generate(
        &self,
        device: &Device,
        queue: &Queue,
        texture: &Texture,
    ) -> Result<(), RenderFailure> {
        assert!(
            texture.mip_count() > 1,
            "a mip generator fills the mip levels beneath a base level",
        );
        assert!(
            texture
                .usages()
                .contains(TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING),
            "a mipmapped texture renders into its levels and samples the level beneath",
        );
        let pipeline = match texture.format() {
            TextureFormat::Rgba8Unorm => &self.linear,
            TextureFormat::Rgba8UnormSrgb => &self.srgb,
            other => panic!("a {other:?} texture holds no filterable mip chain"),
        };
        for level in 1..texture.mip_count() {
            let source = texture.level(level - 1);
            let group = pipeline.bind_group(
                0,
                &[
                    Binding::texture(program::MIP_SOURCE, &source),
                    Binding::sampler(program::MIP_FILTER, &self.sampler),
                ],
            );
            let mut submission = Submission::new(device, "dome mip generation");
            let pass = Pass::new("dome mip generation", texture, [0.0; 4]).level(level);
            submission.render(pass, |render| {
                render.draw(Draw::new(pipeline, &[group], 3));
            });
            submission
                .submit(queue)
                .map_err(|failure| submission_failure(device, SubmitPoint::Mip, failure))?;
        }
        Ok(())
    }
}
