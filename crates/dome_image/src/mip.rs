use crate::resample;
use crate::srgb;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ColorSpace {
    Srgb,
    Linear,
}

pub fn mip_chain(width: u32, height: u32, color: ColorSpace, pixels: &[u8]) -> Vec<Vec<u8>> {
    assert!(
        width > 0 && height > 0,
        "a {width} by {height} image spans no texel",
    );
    assert_eq!(
        pixels.len() as u64,
        u64::from(width) * u64::from(height) * 4,
        "an image of {width} by {height} texels spans {} bytes",
        u64::from(width) * u64::from(height) * 4,
    );
    let mut levels = vec![pixels.to_vec()];
    let mut held_width = width;
    let mut held_height = height;
    while held_width > 1 || held_height > 1 {
        let next_width = (held_width / 2).max(1);
        let next_height = (held_height / 2).max(1);
        let previous = levels
            .last()
            .expect("a mip chain holds the level it downsamples");
        levels.push(downsample(
            color,
            held_width,
            held_height,
            previous,
            next_width,
            next_height,
        ));
        held_width = next_width;
        held_height = next_height;
    }
    levels
}

fn downsample(
    color: ColorSpace,
    width: u32,
    height: u32,
    pixels: &[u8],
    next_width: u32,
    next_height: u32,
) -> Vec<u8> {
    let mut next = vec![0u8; next_width as usize * next_height as usize * 4];
    let mut taps = [[0u8; 4]; 9];
    for y in 0..next_height as usize {
        let first_y = resample::first(y, height, next_height);
        let last_y = resample::first(y + 1, height, next_height);
        for x in 0..next_width as usize {
            let first_x = resample::first(x, width, next_width);
            let last_x = resample::first(x + 1, width, next_width);
            let mut count = 0;
            for held_y in first_y..last_y.max(first_y + 1) {
                for held_x in first_x..last_x.max(first_x + 1) {
                    taps[count] = tap(pixels, width, held_x, held_y);
                    count += 1;
                }
            }
            let at = (y * next_width as usize + x) * 4;
            let texel = match color {
                ColorSpace::Linear => linear_texel(&taps[..count]),
                ColorSpace::Srgb => srgb_texel(&taps[..count]),
            };
            next[at..at + 4].copy_from_slice(&texel);
        }
    }
    next
}

fn tap(pixels: &[u8], width: u32, x: usize, y: usize) -> [u8; 4] {
    let at = (y * width as usize + x) * 4;
    [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
}

fn linear_texel(taps: &[[u8; 4]]) -> [u8; 4] {
    let count = taps.len() as u32;
    let mut texel = [0u8; 4];
    for channel in 0..4 {
        let sum = taps.iter().map(|tap| u32::from(tap[channel])).sum::<u32>();
        texel[channel] = ((sum + count / 2) / count) as u8;
    }
    texel
}

fn srgb_texel(taps: &[[u8; 4]]) -> [u8; 4] {
    let count = taps.len() as f32;
    let coverage = taps
        .iter()
        .map(|tap| f32::from(tap[3]) / 255.0)
        .sum::<f32>();
    if coverage == 0.0 {
        let mut texel = [0u8; 4];
        for channel in 0..3 {
            let sum = taps
                .iter()
                .map(|tap| srgb::decode(tap[channel]))
                .sum::<f32>();
            texel[channel] = srgb::encode(sum / count);
        }
        return texel;
    }
    let alpha = taps[0][3];
    if taps.iter().all(|tap| tap[3] == alpha) {
        let mut texel = [0u8, 0u8, 0u8, alpha];
        for channel in 0..3 {
            let sum = taps
                .iter()
                .map(|tap| srgb::decode(tap[channel]))
                .sum::<f32>();
            texel[channel] = srgb::encode(sum / count);
        }
        return texel;
    }
    let mut texel = [0u8, 0u8, 0u8, (coverage / count * 255.0).round() as u8];
    for channel in 0..3 {
        let weighted = taps
            .iter()
            .map(|tap| srgb::decode(tap[channel]) * f32::from(tap[3]) / 255.0)
            .sum::<f32>();
        texel[channel] = srgb::encode(weighted / coverage);
    }
    texel
}
