mod header;
mod scanline;

use crate::limit::DecodeLimit;
use crate::reduce::{Rgb, Rows};

const FLOAT_BYTES: u64 = 12;

pub struct Radiance {
    width: u32,
    height: u32,
    rgb: Vec<f32>,
}

impl Radiance {
    pub fn decode(bytes: &[u8], what: &str, limit: DecodeLimit) -> Result<Self, String> {
        let (exposure, layout, body) = header::header(bytes, what)?;
        limit.span(layout.width, layout.height, what)?;
        let scale = 1.0 / exposure as f32;
        let (resident_width, resident_height) =
            limit.resident(layout.width, layout.height, 1, FLOAT_BYTES);
        let mut reduce = Rgb::new(
            Rows::of(layout.width, layout.height, resident_width, resident_height),
            what,
        );
        if layout.column_major() {
            limit.plane(layout.width, layout.height, FLOAT_BYTES, what)?;
            let texels = (u64::from(layout.width) * u64::from(layout.height)) as usize;
            let mut raster = vec![0.0f32; texels * 3];
            scanline::walk(body, &layout, scale, limit, what, &mut |scanline, row| {
                for (texel, held) in row.iter().enumerate() {
                    let at = layout.offset(scanline, texel as u32);
                    raster[at..at + 3].copy_from_slice(held);
                }
                Ok(())
            })?;
            let width = layout.width as usize;
            for row in 0..layout.height {
                let at = row as usize * width * 3;
                reduce.push(row, raster[at..at + width * 3].as_chunks::<3>().0);
            }
        } else {
            scanline::walk(body, &layout, scale, limit, what, &mut |scanline, row| {
                reduce.push(layout.row(scanline), row);
                Ok(())
            })?;
        }
        let (width, height, rgb) = reduce.finish();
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

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_hdr() -> Vec<u8> {
        let mut held = Vec::new();
        held.extend_from_slice(b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 2\n");
        held.extend_from_slice(&[255, 0, 0, 136, 0, 255, 0, 136]);
        held
    }

    #[test]
    fn tiny_picture_decodes() {
        let decoded = Radiance::decode(&tiny_hdr(), "the picture", DecodeLimit::of(4096)).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (2, 1));
        assert_eq!(decoded.rgb(), [255.0, 0.0, 0.0, 0.0, 255.0, 0.0]);
    }

    #[test]
    fn truncated_body_fails() {
        let mut held = tiny_hdr();
        held.truncate(held.len() - 4);
        assert!(Radiance::decode(&held, "the picture", DecodeLimit::of(4096)).is_err());
    }

    #[test]
    fn wrong_format_fails() {
        let mut held = tiny_hdr();
        held.splice(11..34, b"FORMAT=16-bit_rle_rgbe\n".iter().copied());
        let error = Radiance::decode(&held, "the picture", DecodeLimit::of(4096))
            .err()
            .unwrap();
        assert!(error.contains("rgbe"), "{error}");
    }

    #[test]
    fn bad_signature_fails() {
        let mut held = tiny_hdr();
        held[2] = b'X';
        assert!(Radiance::decode(&held, "the picture", DecodeLimit::of(4096)).is_err());
    }

    #[test]
    fn oversized_header_fails_before_the_body() {
        let held = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 100000 +X 100000\n";
        let error = Radiance::decode(held, "the picture", DecodeLimit::of(4096))
            .err()
            .unwrap();
        assert!(error.contains("texels"), "{error}");
    }
}
