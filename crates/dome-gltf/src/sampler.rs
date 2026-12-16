use crate::document::Document;
use dome_material::{AddressMode, FilterMode, MipFilter, SamplerDesc};

pub(crate) fn read(
    document: &Document,
    index: Option<usize>,
    what: &str,
) -> Result<SamplerDesc, String> {
    let Some(index) = index else {
        return Ok(SamplerDesc::default());
    };
    let sampler = document.samplers.get(index).ok_or_else(|| {
        format!("{what} names the sampler {index}, which the model does not hold")
    })?;
    let mag_filter = sampler
        .mag_filter
        .map(|value| mag_filter(value, &format!("the mag filter of {what}")))
        .transpose()?
        .unwrap_or(FilterMode::Linear);
    let (min_filter, mip_filter) = sampler
        .min_filter
        .map(|value| min_filter(value, &format!("the min filter of {what}")))
        .transpose()?
        .unwrap_or((FilterMode::Linear, MipFilter::Linear));
    Ok(SamplerDesc {
        min_filter,
        mag_filter,
        mip_filter,
        address_mode_u: sampler
            .wrap_s
            .map(|value| wrap(value, &format!("the wrap s of {what}")))
            .transpose()?
            .unwrap_or(AddressMode::Repeat),
        address_mode_v: sampler
            .wrap_t
            .map(|value| wrap(value, &format!("the wrap t of {what}")))
            .transpose()?
            .unwrap_or(AddressMode::Repeat),
        compare: None,
    })
}

fn mag_filter(value: u32, what: &str) -> Result<FilterMode, String> {
    match value {
        9728 => Ok(FilterMode::Nearest),
        9729 => Ok(FilterMode::Linear),
        other => Err(format!("{what} holds the filter {other}")),
    }
}

fn min_filter(value: u32, what: &str) -> Result<(FilterMode, MipFilter), String> {
    match value {
        9728 => Ok((FilterMode::Nearest, MipFilter::None)),
        9729 => Ok((FilterMode::Linear, MipFilter::None)),
        9984 => Ok((FilterMode::Nearest, MipFilter::Nearest)),
        9985 => Ok((FilterMode::Linear, MipFilter::Nearest)),
        9986 => Ok((FilterMode::Nearest, MipFilter::Linear)),
        9987 => Ok((FilterMode::Linear, MipFilter::Linear)),
        other => Err(format!("{what} holds the filter {other}")),
    }
}

fn wrap(value: u32, what: &str) -> Result<AddressMode, String> {
    match value {
        33071 => Ok(AddressMode::ClampToEdge),
        33648 => Ok(AddressMode::MirrorRepeat),
        10497 => Ok(AddressMode::Repeat),
        other => Err(format!("{what} holds the wrap {other}")),
    }
}
