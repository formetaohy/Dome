use crate::document::Extensions;
use serde::Deserialize;

const GROUP: usize = 16;
const BLOCK_BYTES: usize = 8192;
const BLOCK_MAX: usize = 256;
const DECODE_LIMIT: usize = 24;
const BITS_V0: [u32; 4] = [0, 2, 4, 8];
const BITS_V1: [[u32; 4]; 2] = [[0, 1, 2, 4], [1, 2, 4, 8]];

const NAME: &str = "EXT_meshopt_compression";

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    Attributes,
    Triangles,
    Indices,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Filter {
    None,
    Octahedral,
    Quaternion,
    Exponential,
}

#[derive(Clone, Copy)]
pub(crate) struct ViewSpec {
    pub(crate) buffer: usize,
    pub(crate) byte_offset: usize,
    pub(crate) byte_length: usize,
    pub(crate) byte_stride: usize,
    pub(crate) count: usize,
    pub(crate) mode: Mode,
    pub(crate) filter: Filter,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Compression {
    buffer: usize,
    byte_offset: Option<usize>,
    byte_length: usize,
    byte_stride: usize,
    count: usize,
    mode: String,
    filter: Option<String>,
}

#[derive(Deserialize)]
struct Fallback {
    fallback: Option<bool>,
}

pub(crate) fn compressed(extensions: &Extensions) -> bool {
    extensions.contains(NAME)
}

pub(crate) fn fallback(extensions: &Extensions) -> Result<bool, String> {
    let held: Option<Fallback> = extensions
        .parse(NAME)
        .map_err(|error| format!("with a broken compression fallback: {error}"))?;
    Ok(held.is_some_and(|held| held.fallback.unwrap_or(false)))
}

pub(crate) fn view_spec(extensions: &Extensions) -> Result<Option<ViewSpec>, String> {
    let held: Option<Compression> = extensions
        .parse(NAME)
        .map_err(|error| format!("with a broken compression extension: {error}"))?;
    let Some(held) = held else {
        return Ok(None);
    };
    let mode = match held.mode.as_str() {
        "ATTRIBUTES" => Mode::Attributes,
        "TRIANGLES" => Mode::Triangles,
        "INDICES" => Mode::Indices,
        other => return Err(format!("with the compression mode {other}")),
    };
    let filter = match held.filter.as_deref().unwrap_or("NONE") {
        "NONE" => Filter::None,
        "OCTAHEDRAL" => Filter::Octahedral,
        "QUATERNION" => Filter::Quaternion,
        "EXPONENTIAL" => Filter::Exponential,
        other => return Err(format!("with the compression filter {other}")),
    };
    Ok(Some(ViewSpec {
        buffer: held.buffer,
        byte_offset: held.byte_offset.unwrap_or(0),
        byte_length: held.byte_length,
        byte_stride: held.byte_stride,
        count: held.count,
        mode,
        filter,
    }))
}

pub(crate) fn decode(
    data: &[u8],
    count: usize,
    stride: usize,
    mode: Mode,
    filter: Filter,
) -> Result<Vec<u8>, String> {
    match mode {
        Mode::Attributes => {
            let mut held = decode_vertex(data, count, stride)?;
            match filter {
                Filter::None => {}
                Filter::Octahedral => filter_octahedral(&mut held, stride)?,
                Filter::Quaternion => filter_quaternion(&mut held)?,
                Filter::Exponential => filter_exponential(&mut held),
            }
            Ok(held)
        }
        Mode::Triangles => {
            if filter != Filter::None {
                return Err(String::from("with a filtered triangle stream"));
            }
            pack(&decode_triangles(data, count)?, stride)
        }
        Mode::Indices => {
            if filter != Filter::None {
                return Err(String::from("with a filtered index stream"));
            }
            pack(&decode_sequence(data, count)?, stride)
        }
    }
}

fn pack(values: &[u32], stride: usize) -> Result<Vec<u8>, String> {
    let mut held = Vec::with_capacity(values.len() * stride);
    for value in values {
        match stride {
            2 => {
                let held_value = u16::try_from(*value)
                    .map_err(|_| format!("with the index {value} in a two byte stream"))?;
                held.extend_from_slice(&held_value.to_le_bytes());
            }
            4 => held.extend_from_slice(&value.to_le_bytes()),
            other => return Err(format!("with an index stride of {other}")),
        }
    }
    Ok(held)
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    fn byte(&mut self) -> Result<u8, ()> {
        let value = *self.data.get(self.at).ok_or(())?;
        self.at += 1;
        Ok(value)
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], ()> {
        let end = self.at.checked_add(count).ok_or(())?;
        let held = self.data.get(self.at..end).ok_or(())?;
        self.at = end;
        Ok(held)
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.at
    }
}

fn unzigzag8(value: u8) -> u8 {
    (value >> 1) ^ 0u8.wrapping_sub(value & 1)
}

fn unzigzag16(value: u16) -> u16 {
    (value >> 1) ^ 0u16.wrapping_sub(value & 1)
}

fn decode_vertex(data: &[u8], count: usize, stride: usize) -> Result<Vec<u8>, String> {
    let broken = || String::from("with a broken vertex stream");
    if stride == 0 || stride > 256 || !stride.is_multiple_of(4) {
        return Err(format!("with a vertex stride of {stride}"));
    }
    let mut reader = Reader::new(data);
    let header = reader.byte().map_err(|_| broken())?;
    if header & 0xF0 != 0xA0 {
        return Err(format!("with a vertex stream of header {header}"));
    }
    let version = u32::from(header & 0x0F);
    if version > 1 {
        return Err(format!("with a vertex stream of version {version}"));
    }
    let tail_size = stride + if version == 0 { 0 } else { stride / 4 };
    let tail_pad = tail_size.max(if version == 0 { 32 } else { 24 });
    if data.len() < 1 + tail_pad {
        return Err(broken());
    }
    let tail_start = data.len() - tail_size;
    let mut last = [0u8; 256];
    last[..stride].copy_from_slice(&data[tail_start..tail_start + stride]);
    let channels = (version == 1).then_some(&data[tail_start + stride..tail_start + tail_size]);
    let block_max = ((BLOCK_BYTES / stride) & !(GROUP - 1)).min(BLOCK_MAX);
    let total = count
        .checked_mul(stride)
        .ok_or_else(|| String::from("with a vertex stream past the address space"))?;
    let mut out = vec![0u8; total];
    let mut offset = 0usize;
    while offset < count {
        let block = block_max.min(count - offset);
        decode_vertex_block(
            &mut reader,
            &mut out[offset * stride..(offset + block) * stride],
            block,
            stride,
            &mut last,
            channels,
            version,
        )
        .map_err(|_| broken())?;
        offset += block;
    }
    if reader.at != data.len() - tail_pad {
        return Err(broken());
    }
    Ok(out)
}

fn decode_vertex_block(
    reader: &mut Reader<'_>,
    out: &mut [u8],
    count: usize,
    stride: usize,
    last: &mut [u8; 256],
    channels: Option<&[u8]>,
    version: u32,
) -> Result<(), ()> {
    let aligned = (count + GROUP - 1) & !(GROUP - 1);
    let mut buffer = vec![0u8; aligned * 4];
    let control_size = if version == 0 { 0 } else { stride / 4 };
    let control = reader.take(control_size)?;
    for group_at in (0..stride).step_by(4) {
        let ctrl_byte = if version == 0 {
            0
        } else {
            control[group_at / 4]
        };
        for lane in 0..4 {
            let ctrl = (ctrl_byte >> (lane * 2)) & 3;
            let plane = &mut buffer[lane * aligned..(lane + 1) * aligned];
            if version == 1 && ctrl == 3 {
                let held = reader.take(count)?;
                plane[..count].copy_from_slice(held);
            } else if version == 1 && ctrl == 2 {
                plane.fill(0);
            } else {
                let table: &[u32; 4] = if version == 0 {
                    &BITS_V0
                } else {
                    &BITS_V1[ctrl as usize]
                };
                decode_bytes(reader, plane, table)?;
            }
        }
        let channel = if version == 0 {
            0
        } else {
            channels.ok_or(())?[group_at / 4]
        };
        match channel & 3 {
            0 => {
                for lane in 0..4 {
                    let plane = &buffer[lane * aligned..lane * aligned + count];
                    let mut previous = last[group_at + lane];
                    for (index, delta) in plane.iter().enumerate() {
                        previous = previous.wrapping_add(unzigzag8(*delta));
                        out[index * stride + group_at + lane] = previous;
                    }
                }
            }
            1 => {
                for lane in (0..4).step_by(2) {
                    let first = &buffer[lane * aligned..lane * aligned + count];
                    let second = &buffer[(lane + 1) * aligned..(lane + 1) * aligned + count];
                    let mut previous =
                        u16::from_le_bytes([last[group_at + lane], last[group_at + lane + 1]]);
                    for index in 0..count {
                        let packed = u16::from_le_bytes([first[index], second[index]]);
                        previous = previous.wrapping_add(unzigzag16(packed));
                        out[index * stride + group_at + lane..index * stride + group_at + lane + 2]
                            .copy_from_slice(&previous.to_le_bytes());
                    }
                }
            }
            2 => {
                let planes: Vec<&[u8]> = (0..4)
                    .map(|lane| &buffer[lane * aligned..lane * aligned + count])
                    .collect();
                let mut previous = u32::from_le_bytes([
                    last[group_at],
                    last[group_at + 1],
                    last[group_at + 2],
                    last[group_at + 3],
                ]);
                let rot = (32u32.wrapping_sub(u32::from(channel >> 4))) & 31;
                for index in 0..count {
                    let packed = u32::from_le_bytes([
                        planes[0][index],
                        planes[1][index],
                        planes[2][index],
                        planes[3][index],
                    ]);
                    previous ^= packed.rotate_left(rot);
                    out[index * stride + group_at..index * stride + group_at + 4]
                        .copy_from_slice(&previous.to_le_bytes());
                }
            }
            _ => return Err(()),
        }
    }
    last[..stride].copy_from_slice(&out[(count - 1) * stride..count * stride]);
    Ok(())
}

fn decode_bytes(reader: &mut Reader<'_>, buffer: &mut [u8], bits: &[u32; 4]) -> Result<(), ()> {
    let header_size = (buffer.len() / GROUP).div_ceil(4);
    let header = reader.take(header_size)?;
    for (group, chunk) in buffer.chunks_mut(GROUP).enumerate() {
        if reader.remaining() < DECODE_LIMIT {
            return Err(());
        }
        let mode = (header[group / 4] >> ((group % 4) * 2)) & 3;
        match bits[mode as usize] {
            0 => chunk.fill(0),
            1 => {
                let packed = reader.take(2)?;
                for slot in 0..GROUP {
                    let mut delta = (packed[slot / 8] >> (slot % 8)) & 1;
                    if delta == 1 {
                        delta = reader.byte()?;
                    }
                    chunk[slot] = delta;
                }
            }
            2 => {
                let packed = reader.take(4)?;
                for slot in 0..GROUP {
                    let mut delta = (packed[slot / 4] >> (6 - ((slot % 4) << 1))) & 3;
                    if delta == 3 {
                        delta = reader.byte()?;
                    }
                    chunk[slot] = delta;
                }
            }
            4 => {
                let packed = reader.take(8)?;
                for slot in 0..GROUP {
                    let mut delta = (packed[slot / 2] >> (4 - ((slot % 2) << 2))) & 0xF;
                    if delta == 0xF {
                        delta = reader.byte()?;
                    }
                    chunk[slot] = delta;
                }
            }
            8 => {
                let held = reader.take(GROUP)?;
                chunk.copy_from_slice(held);
            }
            _ => return Err(()),
        }
    }
    Ok(())
}

fn vbyte(data: &[u8], at: &mut usize) -> Result<u32, ()> {
    let lead = *data.get(*at).ok_or(())?;
    *at += 1;
    if lead < 128 {
        return Ok(u32::from(lead));
    }
    let mut result = u32::from(lead & 127);
    let mut shift = 7u32;
    for _ in 0..4 {
        let group = *data.get(*at).ok_or(())?;
        *at += 1;
        result |= u32::from(group & 127) << shift;
        shift += 7;
        if group < 128 {
            break;
        }
    }
    Ok(result)
}

fn decode_index(data: &[u8], at: &mut usize, last: &mut u32) -> Result<u32, ()> {
    let value = vbyte(data, at)?;
    let delta = (value >> 1) ^ 0u32.wrapping_sub(value & 1);
    *last = last.wrapping_add(delta);
    Ok(*last)
}

struct VertexFifo {
    entries: [u32; 16],
    offset: usize,
}

impl VertexFifo {
    fn new() -> Self {
        Self {
            entries: [u32::MAX; 16],
            offset: 0,
        }
    }

    fn read(&self, back: usize) -> u32 {
        self.entries[(self.offset.wrapping_sub(1 + back)) & 15]
    }

    fn push(&mut self, value: u32) {
        self.entries[self.offset] = value;
        self.offset = (self.offset + 1) & 15;
    }
}

struct EdgeFifo {
    entries: [u32; 32],
    offset: usize,
}

impl EdgeFifo {
    fn new() -> Self {
        Self {
            entries: [u32::MAX; 32],
            offset: 0,
        }
    }

    fn read(&self, back: usize) -> u32 {
        self.entries[(self.offset.wrapping_sub(1 + back)) & 31]
    }

    fn push(&mut self, value: u32) {
        self.entries[self.offset] = value;
        self.offset = (self.offset + 1) & 31;
    }
}

fn decode_triangles(data: &[u8], count: usize) -> Result<Vec<u32>, String> {
    let broken = || String::from("with a broken triangle stream");
    if !count.is_multiple_of(3) {
        return Err(format!("with {count} indices in a triangle stream"));
    }
    if data.len() < 1 + count / 3 + 16 {
        return Err(broken());
    }
    if data[0] & 0xF0 != 0xE0 {
        return Err(format!("with a triangle stream of header {}", data[0]));
    }
    let version = u32::from(data[0] & 0x0F);
    if version > 1 {
        return Err(format!("with a triangle stream of version {version}"));
    }
    let fecmax = if version >= 1 { 13usize } else { 15usize };
    let code_end = 1 + count / 3;
    let data_safe_end = data.len() - 16;
    let codeaux_table = &data[data_safe_end..data_safe_end + 16];
    if codeaux_table[14] != 0 || codeaux_table[15] != 0 {
        return Err(broken());
    }
    let mut code_at = 1usize;
    let mut data_at = code_end;
    let mut edges = EdgeFifo::new();
    let mut vertices = VertexFifo::new();
    let mut next: u32 = 0;
    let mut last: u32 = 0;
    let mut out = Vec::with_capacity(count);
    while code_at < code_end {
        let codetri = data[code_at];
        code_at += 1;
        let high = (codetri >> 4) as usize;
        let low = codetri & 0x0F;
        if codetri < 0xF0 {
            let a = edges.read(high * 2);
            let b = edges.read(high * 2 + 1);
            let fec = low as usize;
            let c = if fec < fecmax {
                if fec == 0 {
                    let value = next;
                    next = next.wrapping_add(1);
                    vertices.push(value);
                    value
                } else {
                    vertices.read(fec)
                }
            } else if fec < 15 {
                last = last.wrapping_add(((fec as i32) * 2 - 27) as u32);
                vertices.push(last);
                last
            } else {
                if data_at > data_safe_end {
                    return Err(broken());
                }
                let value = decode_index(data, &mut data_at, &mut last).map_err(|_| broken())?;
                vertices.push(value);
                value
            };
            edges.push(b);
            edges.push(c);
            edges.push(c);
            edges.push(a);
            out.extend_from_slice(&[a, b, c]);
        } else if codetri < 0xFE {
            let codeaux = codeaux_table[low as usize];
            let feb = (codeaux >> 4) as usize;
            let fec = (codeaux & 0x0F) as usize;
            let a = next;
            next = next.wrapping_add(1);
            let b = if feb == 0 {
                let value = next;
                next = next.wrapping_add(1);
                value
            } else {
                vertices.read(feb - 1)
            };
            let c = if fec == 0 {
                let value = next;
                next = next.wrapping_add(1);
                value
            } else {
                vertices.read(fec - 1)
            };
            vertices.push(a);
            if feb == 0 {
                vertices.push(b);
            }
            if fec == 0 {
                vertices.push(c);
            }
            edges.push(a);
            edges.push(b);
            edges.push(b);
            edges.push(c);
            edges.push(c);
            edges.push(a);
            out.extend_from_slice(&[a, b, c]);
        } else {
            if data_at > data_safe_end {
                return Err(broken());
            }
            let codeaux = *data.get(data_at).ok_or_else(broken)?;
            data_at += 1;
            let feb = (codeaux >> 4) as usize;
            let fec = (codeaux & 0x0F) as usize;
            if codeaux == 0 {
                next = 0;
            }
            let mut a = if codetri == 0xFE {
                let value = next;
                next = next.wrapping_add(1);
                value
            } else {
                0
            };
            let mut b = if feb == 0 {
                let value = next;
                next = next.wrapping_add(1);
                value
            } else {
                vertices.read(feb - 1)
            };
            let mut c = if fec == 0 {
                let value = next;
                next = next.wrapping_add(1);
                value
            } else {
                vertices.read(fec - 1)
            };
            if codetri != 0xFE {
                a = decode_index(data, &mut data_at, &mut last).map_err(|_| broken())?;
            }
            if feb == 15 {
                b = decode_index(data, &mut data_at, &mut last).map_err(|_| broken())?;
            }
            if fec == 15 {
                c = decode_index(data, &mut data_at, &mut last).map_err(|_| broken())?;
            }
            vertices.push(a);
            if feb == 0 || feb == 15 {
                vertices.push(b);
            }
            if fec == 0 || fec == 15 {
                vertices.push(c);
            }
            edges.push(a);
            edges.push(b);
            edges.push(b);
            edges.push(c);
            edges.push(c);
            edges.push(a);
            out.extend_from_slice(&[a, b, c]);
        }
    }
    if data_at != data_safe_end {
        return Err(broken());
    }
    Ok(out)
}

fn decode_sequence(data: &[u8], count: usize) -> Result<Vec<u32>, String> {
    let broken = || String::from("with a broken index stream");
    if data.len() < 1 + count + 4 {
        return Err(broken());
    }
    if data[0] & 0xF0 != 0xD0 {
        return Err(format!("with an index stream of header {}", data[0]));
    }
    let version = u32::from(data[0] & 0x0F);
    if version > 1 {
        return Err(format!("with an index stream of version {version}"));
    }
    let safe_end = data.len() - 4;
    let mut at = 1usize;
    let mut last = [0u32; 2];
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if at >= safe_end {
            return Err(broken());
        }
        let value = vbyte(data, &mut at).map_err(|_| broken())?;
        let current = (value & 1) as usize;
        let shifted = value >> 1;
        let delta = (shifted >> 1) ^ 0u32.wrapping_sub(shifted & 1);
        last[current] = last[current].wrapping_add(delta);
        out.push(last[current]);
    }
    if at != safe_end {
        return Err(broken());
    }
    Ok(out)
}

fn rounded(value: f32) -> f32 {
    value.round()
}

fn filter_octahedral(data: &mut [u8], stride: usize) -> Result<(), String> {
    let max = match stride {
        4 => 127.0,
        8 => 32767.0,
        other => return Err(format!("with an octahedral filter of a stride of {other}")),
    };
    if !data.len().is_multiple_of(stride) {
        return Err(String::from(
            "with an octahedral filter of a partial element",
        ));
    }
    for chunk in data.chunks_exact_mut(stride) {
        let input: [f32; 4] = match stride {
            4 => std::array::from_fn(|index| f32::from(chunk[index] as i8)),
            _ => std::array::from_fn(|index| {
                f32::from(i16::from_le_bytes([chunk[index * 2], chunk[index * 2 + 1]]))
            }),
        };
        let mut x = input[0];
        let mut y = input[1];
        let z = input[2] - x.abs() - y.abs();
        let t = if z >= 0.0 { 0.0 } else { z };
        x += if x >= 0.0 { t } else { -t };
        y += if y >= 0.0 { t } else { -t };
        let length = (x * x + y * y + z * z).sqrt();
        if length == 0.0 || !length.is_finite() {
            return Err(String::from("with an octahedral filter of a zero length"));
        }
        let scale = max / length;
        let output = [
            rounded(x * scale).clamp(-max, max),
            rounded(y * scale).clamp(-max, max),
            rounded(z * scale).clamp(-max, max),
        ];
        match stride {
            4 => {
                for (index, value) in output.iter().enumerate() {
                    chunk[index] = *value as i8 as u8;
                }
            }
            _ => {
                for (index, value) in output.iter().enumerate() {
                    let held = *value as i16;
                    chunk[index * 2..index * 2 + 2].copy_from_slice(&held.to_le_bytes());
                }
            }
        }
    }
    Ok(())
}

fn filter_quaternion(data: &mut [u8]) -> Result<(), String> {
    if !data.len().is_multiple_of(8) {
        return Err(String::from(
            "with a quaternion filter of a partial element",
        ));
    }
    let scale = 32767.0f32 / std::f32::consts::SQRT_2;
    for chunk in data.as_chunks_mut::<8>().0 {
        let input: [i16; 4] = std::array::from_fn(|index| {
            i16::from_le_bytes([chunk[index * 2], chunk[index * 2 + 1]])
        });
        let sf = f32::from(input[3] | 3);
        let x = f32::from(input[0]);
        let y = f32::from(input[1]);
        let z = f32::from(input[2]);
        let ww = sf * sf * 2.0 - x * x - y * y - z * z;
        let w = ww.max(0.0).sqrt();
        let ss = scale / sf;
        let values = [
            rounded(x * ss).clamp(-32767.0, 32767.0) as i16,
            rounded(y * ss).clamp(-32767.0, 32767.0) as i16,
            rounded(z * ss).clamp(-32767.0, 32767.0) as i16,
            rounded(w * ss).clamp(-32767.0, 32767.0) as i16,
        ];
        let max_component = (input[3] & 3) as usize;
        let mut output = [0i16; 4];
        output[(max_component + 1) & 3] = values[0];
        output[(max_component + 2) & 3] = values[1];
        output[(max_component + 3) & 3] = values[2];
        output[max_component & 3] = values[3];
        for (index, value) in output.iter().enumerate() {
            chunk[index * 2..index * 2 + 2].copy_from_slice(&value.to_le_bytes());
        }
    }
    Ok(())
}

fn filter_exponential(data: &mut [u8]) {
    for chunk in data.as_chunks_mut::<4>().0 {
        let value = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        let mantissa = ((value << 8) as i32) >> 8;
        let exponent = (value as i32) >> 24;
        let bits = ((exponent + 127) as u32) << 23;
        let decoded = f32::from_bits(bits) * mantissa as f32;
        chunk.copy_from_slice(&decoded.to_bits().to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(
        encoded: &[u8],
        count: usize,
        stride: usize,
        mode: Mode,
        filter: Filter,
        expected: &[u8],
    ) {
        assert_eq!(
            decode(encoded, count, stride, mode, filter).unwrap(),
            expected
        );
    }

    #[test]
    fn vertex_v0() {
        check(
            &[
                160, 1, 63, 0, 0, 0, 88, 87, 88, 1, 38, 0, 0, 0, 1, 12, 0, 0, 0, 88, 1, 8, 0, 0, 0,
                0, 0, 0, 0, 1, 63, 0, 0, 0, 23, 24, 23, 1, 38, 0, 0, 0, 1, 12, 0, 0, 0, 23, 1, 8,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0,
            ],
            4,
            12,
            Mode::Attributes,
            Filter::None,
            &[
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 44, 1, 0, 0, 0, 0, 0, 0, 244, 1, 0, 0, 0, 0,
                44, 1, 0, 0, 0, 0, 0, 0, 244, 1, 44, 1, 44, 1, 0, 0, 0, 0, 244, 1, 244, 1,
            ],
        );
    }

    #[test]
    fn vertex_v0_more() {
        check(
            &[
                160, 0, 1, 42, 170, 170, 170, 2, 4, 68, 68, 68, 68, 68, 68, 68, 3, 0, 16, 16, 16,
                16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ],
            16,
            4,
            Mode::Attributes,
            Filter::None,
            &[
                0, 0, 0, 0, 0, 1, 2, 8, 0, 2, 4, 16, 0, 3, 6, 24, 0, 4, 8, 32, 0, 5, 10, 40, 0, 6,
                12, 48, 0, 7, 14, 56, 0, 8, 16, 64, 0, 9, 18, 72, 0, 10, 20, 80, 0, 11, 22, 88, 0,
                12, 24, 96, 0, 13, 26, 104, 0, 14, 28, 112, 0, 15, 30, 120,
            ],
        );
    }

    #[test]
    fn vertex_v0_slope() {
        check(
            &[
                160, 2, 8, 136, 136, 136, 136, 136, 136, 136, 2, 10, 170, 170, 170, 170, 170, 170,
                170, 2, 12, 204, 204, 204, 204, 204, 204, 204, 2, 14, 238, 238, 238, 238, 238, 238,
                238, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0,
            ],
            16,
            4,
            Mode::Attributes,
            Filter::None,
            &[
                0, 0, 0, 0, 4, 5, 6, 7, 8, 10, 12, 14, 12, 15, 18, 21, 16, 20, 24, 28, 20, 25, 30,
                35, 24, 30, 36, 42, 28, 35, 42, 49, 32, 40, 48, 56, 36, 45, 54, 63, 40, 50, 60, 70,
                44, 55, 66, 77, 48, 60, 72, 84, 52, 65, 78, 91, 56, 70, 84, 98, 60, 75, 90, 105,
            ],
        );
    }

    #[test]
    fn vertex_v1() {
        check(
            &[
                161, 238, 170, 238, 0, 75, 75, 75, 0, 0, 75, 0, 0, 125, 125, 125, 0, 0, 125, 0, 0,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 98, 0, 98,
            ],
            4,
            12,
            Mode::Attributes,
            Filter::None,
            &[
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 44, 1, 0, 0, 0, 0, 0, 0, 244, 1, 0, 0, 0, 0,
                44, 1, 0, 0, 0, 0, 0, 0, 244, 1, 44, 1, 44, 1, 0, 0, 0, 0, 244, 1, 244, 1,
            ],
        );
    }

    #[test]
    fn vertex_v1_custom() {
        check(
            &[
                161, 212, 148, 212, 1, 14, 0, 88, 87, 88, 2, 2, 18, 0, 0, 0, 0, 0, 0, 3, 0, 0, 88,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 1, 0, 0, 0, 0, 2, 0, 0, 0, 0,
                0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 14, 0, 125, 125, 125, 1, 0, 0, 0, 0, 0,
                0, 125, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 98,
            ],
            4,
            12,
            Mode::Attributes,
            Filter::None,
            &[
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 44, 1, 0, 0, 0, 0, 0, 0, 244, 1, 0, 0, 0, 0,
                44, 1, 0, 0, 0, 0, 0, 0, 244, 1, 44, 1, 44, 1, 0, 0, 0, 0, 244, 1, 244, 1,
            ],
        );
    }

    #[test]
    fn vertex_v1_deltas() {
        check(
            &[
                161, 153, 153, 1, 42, 170, 170, 170, 2, 4, 68, 68, 68, 67, 51, 51, 51, 2, 6, 102,
                102, 102, 102, 102, 102, 102, 2, 8, 136, 136, 136, 135, 119, 119, 119, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 248, 0, 248, 0, 240, 0, 240, 0, 1, 1,
            ],
            16,
            8,
            Mode::Attributes,
            Filter::None,
            &[
                248, 0, 248, 0, 240, 0, 240, 0, 249, 0, 250, 0, 243, 0, 244, 0, 250, 0, 252, 0,
                246, 0, 248, 0, 251, 0, 254, 0, 249, 0, 252, 0, 252, 0, 0, 1, 252, 0, 0, 1, 253, 0,
                2, 1, 255, 0, 4, 1, 254, 0, 4, 1, 2, 1, 8, 1, 255, 0, 6, 1, 5, 1, 12, 1, 0, 1, 8,
                1, 8, 1, 16, 1, 1, 1, 6, 1, 11, 1, 12, 1, 2, 1, 4, 1, 14, 1, 8, 1, 3, 1, 2, 1, 17,
                1, 4, 1, 4, 1, 0, 1, 20, 1, 0, 1, 5, 1, 254, 0, 23, 1, 252, 0, 6, 1, 252, 0, 26, 1,
                248, 0, 7, 1, 250, 0, 29, 1, 244, 0,
            ],
        );
    }

    #[test]
    fn vertex_v1_xor_rotate() {
        check(
            &[
                161, 171, 171, 250, 255, 0, 2, 2, 2, 0, 165, 194, 58, 0, 171, 249, 87, 0, 149, 66,
                133, 0, 221, 202, 109, 0, 172, 26, 80, 0, 92, 153, 254, 0, 77, 12, 57, 0, 0, 0, 0,
                0, 0, 0, 0, 112, 0, 0, 0, 0, 128, 7, 12, 34, 38, 59, 134, 0, 0, 18, 0,
            ],
            4,
            16,
            Mode::Attributes,
            Filter::None,
            &[
                0, 0, 0, 0, 112, 0, 0, 0, 0, 128, 7, 12, 34, 38, 59, 134, 1, 0, 0, 0, 29, 0, 0, 0,
                0, 0, 210, 70, 179, 124, 105, 95, 2, 0, 0, 0, 126, 0, 0, 0, 0, 128, 174, 103, 24,
                137, 28, 101, 3, 0, 0, 0, 155, 0, 0, 0, 0, 0, 5, 37, 225, 177, 155, 72,
            ],
        );
    }

    #[test]
    fn triangles_v0() {
        check(
            &[
                224, 240, 16, 254, 255, 240, 12, 255, 2, 2, 2, 0, 118, 135, 86, 103, 120, 169, 134,
                101, 137, 104, 152, 1, 105, 0, 0,
            ],
            12,
            2,
            Mode::Triangles,
            Filter::None,
            &[
                0, 0, 1, 0, 2, 0, 2, 0, 1, 0, 3, 0, 4, 0, 6, 0, 5, 0, 7, 0, 8, 0, 9, 0,
            ],
        );
    }

    #[test]
    fn triangles_v0_wide() {
        check(
            &[
                224, 240, 16, 254, 255, 240, 12, 255, 2, 2, 2, 0, 118, 135, 86, 103, 120, 169, 134,
                101, 137, 104, 152, 1, 105, 0, 0,
            ],
            12,
            4,
            Mode::Triangles,
            Filter::None,
            &[
                0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, 4, 0, 0, 0,
                6, 0, 0, 0, 5, 0, 0, 0, 7, 0, 0, 0, 8, 0, 0, 0, 9, 0, 0, 0,
            ],
        );
    }

    #[test]
    fn triangles_v1() {
        check(
            &[
                225, 240, 16, 254, 31, 61, 0, 10, 0, 118, 135, 86, 103, 120, 169, 134, 101, 137,
                104, 152, 1, 105, 0, 0,
            ],
            15,
            4,
            Mode::Triangles,
            Filter::None,
            &[
                0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0,
                1, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 5, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0,
                4, 0, 0, 0,
            ],
        );
    }

    #[test]
    fn triangles_v1_more() {
        check(
            &[
                225, 240, 16, 254, 255, 240, 12, 255, 2, 2, 2, 0, 118, 135, 86, 103, 120, 169, 134,
                101, 137, 104, 152, 1, 105, 0, 0,
            ],
            12,
            4,
            Mode::Triangles,
            Filter::None,
            &[
                0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, 4, 0, 0, 0,
                6, 0, 0, 0, 5, 0, 0, 0, 7, 0, 0, 0, 8, 0, 0, 0, 9, 0, 0, 0,
            ],
        );
    }

    #[test]
    fn triangles_v1_edges() {
        check(
            &[
                225, 240, 32, 48, 64, 0, 118, 135, 86, 103, 120, 169, 134, 101, 137, 104, 152, 1,
                105, 0, 0,
            ],
            12,
            4,
            Mode::Triangles,
            Filter::None,
            &[
                0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 2, 0, 0, 0,
                1, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 5, 0, 0, 0,
            ],
        );
    }

    #[test]
    fn sequence() {
        check(
            &[209, 0, 4, 205, 1, 4, 7, 152, 31, 0, 0, 0, 0],
            6,
            4,
            Mode::Indices,
            Filter::None,
            &[
                0, 0, 0, 0, 1, 0, 0, 0, 51, 0, 0, 0, 2, 0, 0, 0, 49, 0, 0, 0, 232, 3, 0, 0,
            ],
        );
    }

    #[test]
    fn filter_octahedral8() {
        check(
            &[
                160, 1, 7, 0, 0, 0, 30, 1, 63, 0, 0, 0, 139, 140, 253, 0, 1, 38, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1,
                127, 0,
            ],
            4,
            4,
            Mode::Attributes,
            Filter::Octahedral,
            &[0, 1, 127, 0, 0, 159, 82, 1, 255, 1, 127, 0, 1, 130, 241, 1],
        );
    }

    #[test]
    fn filter_octahedral16() {
        check(
            &[
                160, 1, 15, 0, 0, 0, 61, 90, 1, 15, 0, 0, 0, 14, 13, 1, 63, 0, 0, 0, 154, 153, 38,
                1, 63, 0, 0, 0, 14, 13, 10, 0, 0, 1, 38, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 255, 7, 0, 0,
            ],
            4,
            8,
            Mode::Attributes,
            Filter::Octahedral,
            &[
                0, 0, 16, 0, 255, 127, 0, 0, 0, 0, 109, 127, 16, 12, 1, 0, 252, 127, 16, 0, 215, 1,
                0, 0, 51, 1, 125, 111, 221, 62, 1, 0,
            ],
        );
    }

    #[test]
    fn filter_quaternion16() {
        check(
            &[
                160, 1, 15, 0, 0, 0, 61, 90, 1, 15, 0, 0, 0, 14, 13, 1, 63, 0, 0, 0, 154, 153, 38,
                1, 63, 0, 0, 0, 14, 13, 10, 0, 0, 1, 42, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 252, 7,
            ],
            4,
            8,
            Mode::Attributes,
            Filter::Quaternion,
            &[
                255, 127, 0, 0, 11, 0, 0, 0, 0, 0, 181, 97, 0, 0, 174, 82, 11, 0, 0, 0, 208, 91,
                46, 89, 158, 0, 123, 57, 0, 0, 93, 114,
            ],
        );
    }

    #[test]
    fn filter_exponential32() {
        check(
            &[
                160, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 255, 247, 255, 255, 2, 255, 255, 127, 254,
            ],
            1,
            16,
            Mode::Attributes,
            Filter::Exponential,
            &[0, 0, 0, 0, 0, 0, 192, 63, 0, 0, 16, 194, 254, 255, 255, 73],
        );
    }

    #[test]
    fn broken_streams_fail() {
        let vertex = [0xa0, 0x01, 0x3f];
        assert!(decode(&vertex, 4, 12, Mode::Attributes, Filter::None).is_err());
        let mut header = vec![0xb0];
        header.extend_from_slice(&[0u8; 32]);
        assert!(decode(&header, 4, 12, Mode::Attributes, Filter::None).is_err());
        let mut version = vec![0xa2];
        version.extend_from_slice(&[0u8; 32]);
        assert!(decode(&version, 4, 12, Mode::Attributes, Filter::None).is_err());
        let triangles = [0xe1, 0xf0, 0x00];
        assert!(decode(&triangles, 4, 4, Mode::Triangles, Filter::None).is_err());
        assert!(decode(&triangles, 3, 4, Mode::Triangles, Filter::None).is_err());
        let sequence = [0xd1, 0x00];
        assert!(decode(&sequence, 6, 4, Mode::Indices, Filter::None).is_err());
    }
}
