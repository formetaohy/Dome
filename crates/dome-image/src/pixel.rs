use crate::space::ColorSpace;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AstcBlock {
    B4x4,
    B5x4,
    B5x5,
    B6x5,
    B6x6,
    B8x5,
    B8x6,
    B8x8,
    B10x5,
    B10x6,
    B10x8,
    B10x10,
    B12x10,
    B12x12,
}

impl AstcBlock {
    pub const ALL: [Self; 14] = [
        Self::B4x4,
        Self::B5x4,
        Self::B5x5,
        Self::B6x5,
        Self::B6x6,
        Self::B8x5,
        Self::B8x6,
        Self::B8x8,
        Self::B10x5,
        Self::B10x6,
        Self::B10x8,
        Self::B10x10,
        Self::B12x10,
        Self::B12x12,
    ];

    pub const fn dimensions(self) -> (u32, u32) {
        match self {
            Self::B4x4 => (4, 4),
            Self::B5x4 => (5, 4),
            Self::B5x5 => (5, 5),
            Self::B6x5 => (6, 5),
            Self::B6x6 => (6, 6),
            Self::B8x5 => (8, 5),
            Self::B8x6 => (8, 6),
            Self::B8x8 => (8, 8),
            Self::B10x5 => (10, 5),
            Self::B10x6 => (10, 6),
            Self::B10x8 => (10, 8),
            Self::B10x10 => (10, 10),
            Self::B12x10 => (12, 10),
            Self::B12x12 => (12, 12),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Compression {
    Bc,
    Astc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PixelFormat {
    Rgba8 { srgb: bool },
    Bc1 { srgb: bool },
    Bc2 { srgb: bool },
    Bc3 { srgb: bool },
    Bc4 { signed: bool },
    Bc5 { signed: bool },
    Bc6h { signed: bool },
    Bc7 { srgb: bool },
    Astc { block: AstcBlock, srgb: bool },
}

impl PixelFormat {
    pub const fn color_space(self) -> ColorSpace {
        let srgb = match self {
            Self::Rgba8 { srgb }
            | Self::Bc1 { srgb }
            | Self::Bc2 { srgb }
            | Self::Bc3 { srgb }
            | Self::Bc7 { srgb }
            | Self::Astc { srgb, .. } => srgb,
            Self::Bc4 { .. } | Self::Bc5 { .. } | Self::Bc6h { .. } => false,
        };
        if srgb {
            ColorSpace::Srgb
        } else {
            ColorSpace::Linear
        }
    }

    pub const fn is_compressed(self) -> bool {
        !matches!(self, Self::Rgba8 { .. })
    }

    pub const fn compression(self) -> Option<Compression> {
        match self {
            Self::Rgba8 { .. } => None,
            Self::Bc1 { .. }
            | Self::Bc2 { .. }
            | Self::Bc3 { .. }
            | Self::Bc4 { .. }
            | Self::Bc5 { .. }
            | Self::Bc6h { .. }
            | Self::Bc7 { .. } => Some(Compression::Bc),
            Self::Astc { .. } => Some(Compression::Astc),
        }
    }

    pub const fn block_dimensions(self) -> (u32, u32) {
        match self {
            Self::Rgba8 { .. } => (1, 1),
            Self::Bc1 { .. }
            | Self::Bc2 { .. }
            | Self::Bc3 { .. }
            | Self::Bc4 { .. }
            | Self::Bc5 { .. }
            | Self::Bc6h { .. }
            | Self::Bc7 { .. } => (4, 4),
            Self::Astc { block, .. } => block.dimensions(),
        }
    }

    pub const fn block_bytes(self) -> u32 {
        match self {
            Self::Rgba8 { .. } => 4,
            Self::Bc1 { .. } | Self::Bc4 { .. } => 8,
            Self::Bc2 { .. }
            | Self::Bc3 { .. }
            | Self::Bc5 { .. }
            | Self::Bc6h { .. }
            | Self::Bc7 { .. }
            | Self::Astc { .. } => 16,
        }
    }

    pub fn row_bytes(self, width: u32) -> u64 {
        let (block_width, _) = self.block_dimensions();
        u64::from(width.div_ceil(block_width)) * u64::from(self.block_bytes())
    }

    pub fn level_bytes(self, width: u32, height: u32) -> u64 {
        let (_, block_height) = self.block_dimensions();
        self.row_bytes(width) * u64::from(height.div_ceil(block_height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_formats_count_their_blocks() {
        assert_eq!(
            PixelFormat::Rgba8 { srgb: true }.level_bytes(7, 5),
            7 * 5 * 4
        );
        let bc1 = PixelFormat::Bc1 { srgb: false };
        assert_eq!(bc1.level_bytes(8, 8), 2 * 2 * 8);
        assert_eq!(bc1.row_bytes(5), 2 * 8);
        let astc = PixelFormat::Astc {
            block: AstcBlock::B8x6,
            srgb: true,
        };
        assert_eq!(astc.level_bytes(16, 12), 2 * 2 * 16);
        assert_eq!(astc.block_dimensions(), (8, 6));
        assert_eq!(astc.color_space(), ColorSpace::Srgb);
        assert_eq!(bc1.color_space(), ColorSpace::Linear);
    }

    #[test]
    fn every_astc_block_holds_its_dimensions() {
        for block in AstcBlock::ALL {
            let (width, height) = block.dimensions();
            assert!(width >= 4 && height >= 4 && width <= 12 && height <= 12);
        }
    }
}
