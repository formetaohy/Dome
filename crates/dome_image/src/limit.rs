#[derive(Clone, Copy)]
pub struct DecodeLimit {
    texels: usize,
    extent: u32,
}

impl DecodeLimit {
    pub const DEFAULT: Self = Self::of(16_777_216, 16_384);

    pub const fn of(texels: usize, extent: u32) -> Self {
        Self { texels, extent }
    }

    pub(crate) fn guard(self, width: u32, height: u32, what: &str) -> Result<usize, String> {
        if width == 0 || height == 0 {
            return Err(format!(
                "{what} spans no texel of its {width} by {height} picture",
            ));
        }
        if width > self.extent || height > self.extent {
            return Err(format!(
                "{what} spans a {width} by {height} picture where a texture holds {} texels a side",
                self.extent,
            ));
        }
        let texels = u64::from(width) * u64::from(height);
        if texels > self.texels as u64 {
            return Err(format!(
                "{what} spans {texels} texels where a decode holds at most {}",
                self.texels,
            ));
        }
        Ok(texels as usize)
    }
}

#[derive(Clone, Copy)]
pub struct DecodeBudget {
    texels: u64,
    bytes: u64,
    spent_texels: u64,
    spent_bytes: u64,
}

impl DecodeBudget {
    pub const DEFAULT: Self = Self::of(268_435_456, 1_073_741_824);

    pub const fn of(texels: u64, bytes: u64) -> Self {
        Self {
            texels,
            bytes,
            spent_texels: 0,
            spent_bytes: 0,
        }
    }

    pub fn charge(&mut self, width: u32, height: u32, what: &str) -> Result<(), String> {
        let texels = u64::from(width) * u64::from(height);
        let bytes = texels.saturating_mul(4);
        let spanned_texels = self.spent_texels.saturating_add(texels);
        let spanned_bytes = self.spent_bytes.saturating_add(bytes);
        if spanned_texels > self.texels || spanned_bytes > self.bytes {
            return Err(format!(
                "{what} decodes {spanned_texels} texels of {spanned_bytes} bytes where a scene holds at most {} texels of {} bytes",
                self.texels, self.bytes,
            ));
        }
        self.spent_texels = spanned_texels;
        self.spent_bytes = spanned_bytes;
        Ok(())
    }
}
