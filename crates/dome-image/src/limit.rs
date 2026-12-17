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

    pub const fn resident_bytes(self) -> u64 {
        (RESIDENT_TEXELS * DECODE_MULTIPLE) as u64
    }

    pub const fn extent(self) -> u32 {
        self.extent
    }

    pub fn resident(self, width: u32, height: u32, spaces: usize, texel_bytes: u64) -> (u32, u32) {
        let mut level = 0;
        loop {
            let held_width = (width >> level).max(1);
            let held_height = (height >> level).max(1);
            let texels = u64::from(held_width) * u64::from(held_height);
            let bytes = texels
                .saturating_mul(texel_bytes)
                .saturating_mul(spaces as u64);
            if held_width <= self.extent && held_height <= self.extent && bytes <= budget() {
                return (held_width, held_height);
            }
            assert!(
                level < u32::BITS - 1,
                "a {width} by {height} picture reduces to no resident level",
            );
            level += 1;
        }
    }

    pub(crate) fn bytes(self) -> u64 {
        budget()
    }

    pub(crate) fn span(self, width: u32, height: u32, what: &str) -> Result<(), String> {
        let texels = Self::count(width, height, what)?;
        let budget = budget_texels();
        if texels > budget {
            return Err(format!(
                "{what} spans {texels} texels where a decode holds at most {budget}",
            ));
        }
        Ok(())
    }

    pub(crate) fn plane(
        self,
        width: u32,
        height: u32,
        bytes: u64,
        what: &str,
    ) -> Result<(), String> {
        let texels = Self::count(width, height, what)?;
        let held = texels.saturating_mul(bytes);
        let budget = budget();
        if held > budget {
            return Err(format!(
                "{what} spans {held} bytes where a decode holds at most {budget}",
            ));
        }
        Ok(())
    }

    pub(crate) fn line(self, texels: u32, bytes: u64, what: &str) -> Result<(), String> {
        let held = u64::from(texels).saturating_mul(bytes);
        let budget = budget();
        if held > budget {
            return Err(format!(
                "{what} holds {held} scanline bytes of {texels} texels where a decode holds at most {budget}",
            ));
        }
        Ok(())
    }

    fn count(width: u32, height: u32, what: &str) -> Result<u64, String> {
        if width == 0 || height == 0 {
            return Err(format!(
                "{what} spans no texel of its {width} by {height} picture",
            ));
        }
        Ok(u64::from(width) * u64::from(height))
    }
}

fn budget() -> u64 {
    budget_texels()
}

fn budget_texels() -> u64 {
    (RESIDENT_TEXELS * DECODE_MULTIPLE) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn span_boundary() {
        let limit = DecodeLimit::of(4096);
        assert!(limit.span(8192, 8192, "the picture").is_ok());
        let error = limit.span(8192, 8193, "the picture").err().unwrap();
        assert!(error.contains("10") || error.contains("texels"), "{error}");
        assert!(limit.span(0, 4, "the picture").is_err());
        assert!(limit.span(4, 0, "the picture").is_err());
    }

    #[test]
    fn plane_boundary() {
        let limit = DecodeLimit::of(4096);
        assert!(limit.plane(4096, 4096, 4, "the picture").is_ok());
        assert!(limit.plane(4096, 4096, 5, "the picture").is_err());
    }

    #[test]
    fn line_boundary() {
        let limit = DecodeLimit::of(4096);
        assert!(limit.line(16_777_216, 4, "the picture").is_ok());
        assert!(limit.line(16_777_217, 4, "the picture").is_err());
    }

    #[test]
    fn resident_reduces_until_it_fits() {
        assert_eq!(DecodeLimit::of(64).resident(1024, 1024, 1, 4), (64, 64));
        assert_eq!(DecodeLimit::of(4096).resident(32, 16, 1, 4), (32, 16));
        assert_eq!(DecodeLimit::of(4096).resident(1, 1, 1, 4), (1, 1));
    }
}
