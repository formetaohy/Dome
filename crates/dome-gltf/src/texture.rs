use crate::cancel::Cancel;
use crate::document::Document;
use dome_material::SamplerDesc;

const BASISU: &str = "KHR_texture_basisu";

#[derive(serde::Deserialize)]
struct Basisu {
    source: usize,
}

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

pub(crate) fn build(
    document: &Document,
    what: &str,
    cancel: &Cancel,
) -> Result<Vec<Texture>, String> {
    document
        .textures
        .iter()
        .enumerate()
        .map(|(index, texture)| {
            cancel.check(what)?;
            let held = format!("texture {index} of {what}");
            let basisu = texture
                .extensions
                .as_ref()
                .map(|extensions| extensions.parse::<Basisu>(BASISU))
                .transpose()
                .map_err(|error| format!("{held} holds its Basis Universal source {error}"))?
                .flatten();
            let source = basisu.map(|held| held.source).or(texture.source);
            if let Some(image) = source
                && image >= document.images.len()
            {
                return Err(format!(
                    "{held} names the image {image}, which the model does not hold"
                ));
            }
            Ok(Texture::new(
                source,
                crate::sampler::read(document, texture.sampler, &held)?,
            ))
        })
        .collect()
}
