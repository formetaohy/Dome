mod header;
mod scanline;

use crate::limit::DecodeLimit;

pub struct Radiance {
    width: u32,
    height: u32,
    rgb: Vec<f32>,
}

impl Radiance {
    pub fn decode(bytes: &[u8], what: &str, limit: DecodeLimit) -> Result<Self, String> {
        let (exposure, layout, body) = header::header(bytes, what)?;
        let texels = limit.decode(layout.width, layout.height, what)?;
        let rgb = scanline::decode(body, &layout, 1.0 / exposure as f32, texels, what)?;
        let resident = limit.resident(layout.width, layout.height);
        let (width, height, rgb) = reduce(layout.width, layout.height, rgb, resident);
        Ok(Self { width, height, rgb })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn rgb(&self) -> &[f32] {
        &self.rgb
    }
}

fn reduce(width: u32, height: u32, rgb: Vec<f32>, level: u32) -> (u32, u32, Vec<f32>) {
    let mut held_width = width;
    let mut held_height = height;
    let mut held = rgb;
    for _ in 0..level {
        let next_width = (held_width / 2).max(1);
        let next_height = (held_height / 2).max(1);
        let mut next = vec![0.0f32; next_width as usize * next_height as usize * 3];
        for y in 0..next_height as usize {
            let first_y = crate::resample::first(y, held_height, next_height);
            let last_y = crate::resample::first(y + 1, held_height, next_height).max(first_y + 1);
            for x in 0..next_width as usize {
                let first_x = crate::resample::first(x, held_width, next_width);
                let last_x = crate::resample::first(x + 1, held_width, next_width).max(first_x + 1);
                let mut total = [0.0f32; 3];
                for row in first_y..last_y.min(held_height as usize) {
                    for column in first_x..last_x.min(held_width as usize) {
                        let at = (row * held_width as usize + column) * 3;
                        total[0] += held[at];
                        total[1] += held[at + 1];
                        total[2] += held[at + 2];
                    }
                }
                let count = ((last_x.min(held_width as usize) - first_x)
                    * (last_y.min(held_height as usize) - first_y))
                    as f32;
                let at = (y * next_width as usize + x) * 3;
                next[at] = total[0] / count;
                next[at + 1] = total[1] / count;
                next[at + 2] = total[2] / count;
            }
        }
        held_width = next_width;
        held_height = next_height;
        held = next;
    }
    (held_width, held_height, held)
}

pub(crate) fn value(texel: [u8; 4]) -> [f32; 3] {
    if texel[3] == 0 {
        return [0.0, 0.0, 0.0];
    }
    let scale = (texel[3] as f32 - 136.0).exp2();
    [
        texel[0] as f32 * scale,
        texel[1] as f32 * scale,
        texel[2] as f32 * scale,
    ]
}
