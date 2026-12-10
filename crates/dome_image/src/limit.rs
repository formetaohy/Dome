const RESIDENT_TEXELS: usize = 16_777_216;
const DECODE_MULTIPLE: usize = 4;

#[derive(Clone, Copy)]
pub struct DecodeLimit {
    extent: u32,
}

impl DecodeLimit {
    pub const fn of(extent: u32) -> Self {
        Self { extent }
    }

    pub const fn resident_texels(self) -> usize {
        RESIDENT_TEXELS
    }

    pub fn resident(self, width: u32, height: u32) -> u32 {
        let mut level = 0;
        loop {
            let held_width = (width >> level).max(1);
            let held_height = (height >> level).max(1);
            let texels = u64::from(held_width) * u64::from(held_height);
            if held_width <= self.extent
                && held_height <= self.extent
                && texels <= RESIDENT_TEXELS as u64
            {
                return level;
            }
            assert!(
                level < u32::BITS - 1,
                "a {width} by {height} picture reduces to no resident level",
            );
            level += 1;
        }
    }

    pub(crate) fn decode(self, width: u32, height: u32, what: &str) -> Result<usize, String> {
        let texels = Self::count(width, height, what)?;
        if texels > RESIDENT_TEXELS * DECODE_MULTIPLE {
            return Err(format!(
                "{what} spans {texels} texels where a decode holds at most {}",
                RESIDENT_TEXELS * DECODE_MULTIPLE,
            ));
        }
        Ok(texels)
    }

    fn count(width: u32, height: u32, what: &str) -> Result<usize, String> {
        if width == 0 || height == 0 {
            return Err(format!(
                "{what} spans no texel of its {width} by {height} picture",
            ));
        }
        Ok((u64::from(width) * u64::from(height)) as usize)
    }
}
