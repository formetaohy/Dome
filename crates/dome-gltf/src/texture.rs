use crate::document::Document;
use dome_material::SamplerDesc;

pub struct Texture {
    image: Option<usize>,
    sampler: SamplerDesc,
}

impl Texture {
    pub(crate) fn new(image: Option<usize>, sampler: SamplerDesc) -> Self {
        Self { image, sampler }
    }

    pub fn image(&self) -> Option<usize> {
        self.image
    }

    pub fn sampler(&self) -> SamplerDesc {
        self.sampler
    }
}

pub(crate) fn build(document: &Document, what: &str) -> Result<Vec<Texture>, String> {
    document
        .textures
        .iter()
        .enumerate()
        .map(|(index, texture)| {
            let held = format!("texture {index} of {what}");
            if let Some(image) = texture.source
                && image >= document.images.len()
            {
                return Err(format!(
                    "{held} names the image {image}, which the model does not hold"
                ));
            }
            Ok(Texture::new(
                texture.source,
                crate::sampler::read(document, texture.sampler, &held)?,
            ))
        })
        .collect()
}
