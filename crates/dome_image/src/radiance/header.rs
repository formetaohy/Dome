pub(crate) struct Layout {
    pub(crate) width: u32,
    pub(crate) height: u32,
    major: Axis,
    minor: Axis,
}

#[derive(Clone, Copy)]
struct Axis {
    x: bool,
    negative: bool,
    len: u32,
}

impl Layout {
    pub(crate) fn scanlines(&self) -> u32 {
        self.major.len
    }

    pub(crate) fn span(&self) -> u32 {
        self.minor.len
    }

    pub(crate) fn column_major(&self) -> bool {
        self.major.x
    }

    pub(crate) fn row(&self, scanline: u32) -> u32 {
        if self.major.negative {
            scanline
        } else {
            self.height - 1 - scanline
        }
    }

    pub(crate) fn offset(&self, scanline: u32, texel: u32) -> usize {
        let major = if self.major.negative {
            scanline
        } else {
            self.major.len - 1 - scanline
        };
        let minor = if self.minor.negative {
            self.minor.len - 1 - texel
        } else {
            texel
        };
        let (x, y) = if self.major.x {
            (major, minor)
        } else {
            (minor, major)
        };
        ((y * self.width + x) * 3) as usize
    }
}

pub(crate) fn header<'a>(bytes: &'a [u8], what: &str) -> Result<(f64, Layout, &'a [u8]), String> {
    let mut offset = 0;
    let signature = line(bytes, &mut offset, what)?;
    if signature != "#?RADIANCE" && signature != "#?RGBE" {
        return Err(format!(
            "{what} holds the signature {signature}, not a radiance picture",
        ));
    }
    let mut exposure = 1.0;
    let mut format = false;
    loop {
        let held = line(bytes, &mut offset, what)?;
        if held.is_empty() {
            break;
        }
        if let Some(value) = held.strip_prefix("FORMAT=") {
            format = value == "32-bit_rle_rgbe";
        }
        if let Some(value) = held.strip_prefix("EXPOSURE=") {
            let held: f64 = value
                .parse()
                .map_err(|error| format!("{what} holds the exposure {value}: {error}"))?;
            if !held.is_finite() || held <= 0.0 {
                return Err(format!("{what} holds the exposure {value}"));
            }
            let scaled = exposure * held;
            if !scaled.is_finite() {
                return Err(format!(
                    "{what} scales an exposure of {exposure} by {held}, outrunning every finite one"
                ));
            }
            exposure = scaled;
        }
    }
    if !format {
        return Err(format!("{what} holds no thirty two bit rgbe format line"));
    }
    let held = line(bytes, &mut offset, what)?;
    let layout = resolution(held, what)?;
    Ok((exposure, layout, &bytes[offset..]))
}

fn resolution(text: &str, what: &str) -> Result<Layout, String> {
    let parts = text.split_whitespace().collect::<Vec<_>>();
    if parts.len() != 4 {
        return Err(format!("{what} holds the resolution {text}"));
    }
    let major = axis(parts[0], parts[1], what)?;
    let minor = axis(parts[2], parts[3], what)?;
    if major.x == minor.x {
        return Err(format!("{what} holds the resolution {text} of one axis"));
    }
    Ok(Layout {
        width: if major.x { major.len } else { minor.len },
        height: if major.x { minor.len } else { major.len },
        major,
        minor,
    })
}

fn axis(name: &str, length: &str, what: &str) -> Result<Axis, String> {
    let bytes = name.as_bytes();
    let held =
        bytes.len() == 2 && matches!(bytes[0], b'+' | b'-') && matches!(bytes[1], b'X' | b'Y');
    if !held {
        return Err(format!("{what} holds the axis {name}"));
    }
    let len = dimension(length, what)?;
    if len == 0 {
        return Err(format!("{what} holds the axis {name} of no texel"));
    }
    Ok(Axis {
        x: bytes[1] == b'X',
        negative: bytes[0] == b'-',
        len,
    })
}

fn dimension(text: &str, what: &str) -> Result<u32, String> {
    text.parse()
        .map_err(|error| format!("{what} holds the dimension {text}: {error}"))
}

fn line<'a>(bytes: &'a [u8], offset: &mut usize, what: &str) -> Result<&'a str, String> {
    if *offset >= bytes.len() {
        return Err(format!("{what} ends before its header does"));
    }
    let rest = &bytes[*offset..];
    let end = rest
        .iter()
        .position(|held| *held == b'\n')
        .ok_or_else(|| format!("{what} holds a header line without an end"))?;
    *offset += end + 1;
    let text = &rest[..end];
    let text = text.strip_suffix(b"\r").unwrap_or(text);
    std::str::from_utf8(text)
        .map_err(|error| format!("{what} holds a header line without text: {error}"))
}
