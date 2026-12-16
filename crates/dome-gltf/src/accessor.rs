use crate::blobs::Blobs;
use crate::cancel::Cancel;
use crate::document::{Accessor as AccessorDef, BufferView, Document, Sparse as SparseDef};
use crate::uri;
use dome_math::{Mat4, Vec4};
use std::borrow::Cow;
use std::path::Path;

pub(crate) struct Store<'a> {
    buffers: Vec<Cow<'a, [u8]>>,
    decoded: Vec<Option<(usize, Vec<u8>)>>,
    views: &'a [BufferView],
    accessors: &'a [AccessorDef],
    what: &'a str,
    cancel: Cancel,
}

impl<'a> Store<'a> {
    pub(crate) fn new(
        document: &'a Document,
        base: &Path,
        binary: Option<&'a [u8]>,
        blobs: &'a impl Blobs,
        what: &'a str,
        budget: &mut u64,
        cancel: &Cancel,
    ) -> Result<Self, String> {
        cancel.check(what)?;
        let specs = document
            .buffer_views
            .iter()
            .enumerate()
            .map(|(index, view)| {
                view.extensions
                    .as_ref()
                    .map_or(Ok(None), crate::meshopt::view_spec)
                    .map_err(|error| format!("{what} holds the buffer view {index} {error}"))
            })
            .collect::<Result<Vec<Option<crate::meshopt::ViewSpec>>, String>>()?;
        let marked = document
            .buffers
            .iter()
            .enumerate()
            .map(|(index, buffer)| {
                buffer
                    .extensions
                    .as_ref()
                    .map_or(Ok(false), crate::meshopt::fallback)
                    .map_err(|error| format!("{what} holds the buffer {index} {error}"))
            })
            .collect::<Result<Vec<bool>, String>>()?;
        cancel.check(what)?;
        let fallback = fallback_buffers(document, &specs, &marked, what)?;
        let buffers = document
            .buffers
            .iter()
            .enumerate()
            .map(|(index, buffer)| {
                cancel.check(what)?;
                if fallback[index] {
                    return Ok(Cow::Owned(Vec::new()));
                }
                let bytes = match &buffer.uri {
                    Some(uri) => uri::read(uri, base, blobs, what)?,
                    None if index == 0 => {
                        Cow::Borrowed(binary.ok_or_else(|| {
                            format!("{what} holds no binary chunk for its buffer")
                        })?)
                    }
                    None => {
                        return Err(format!("{what} holds the buffer {index} without a source"));
                    }
                };
                if bytes.len() < buffer.byte_length {
                    return Err(format!(
                        "{what} holds {} bytes for a buffer of {}",
                        bytes.len(),
                        buffer.byte_length,
                    ));
                }
                Ok(match bytes {
                    Cow::Borrowed(held) => Cow::Borrowed(&held[..buffer.byte_length]),
                    Cow::Owned(mut held) => {
                        held.truncate(buffer.byte_length);
                        Cow::Owned(held)
                    }
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut decoded = Vec::with_capacity(document.buffer_views.len());
        for (index, view) in document.buffer_views.iter().enumerate() {
            cancel.check(what)?;
            match specs[index] {
                None => decoded.push(None),
                Some(spec) => {
                    let held = decode_view(&buffers, &fallback, view, &spec, index, what, budget)?;
                    decoded.push(Some((spec.byte_stride, held)));
                }
            }
        }
        cancel.check(what)?;
        Ok(Self {
            buffers,
            decoded,
            views: &document.buffer_views,
            accessors: &document.accessors,
            what,
            cancel: cancel.clone(),
        })
    }

    pub(crate) fn check(&self, what: &str) -> Result<(), String> {
        self.cancel.check(what)
    }

    pub(crate) fn held(&self, index: usize) -> Result<&[u8], String> {
        let view = self
            .views
            .get(index)
            .ok_or_else(|| format!("{} holds no buffer view {index}", self.what))?;
        if let Some(Some((_, decoded))) = self.decoded.get(index) {
            return Ok(decoded);
        }
        let buffer = self
            .buffers
            .get(view.buffer)
            .ok_or_else(|| format!("{} holds no buffer {}", self.what, view.buffer))?;
        let offset = view.byte_offset.unwrap_or(0);
        let end = offset.checked_add(view.byte_length).ok_or_else(|| {
            format!(
                "{} holds the buffer view {index} beyond its buffer",
                self.what
            )
        })?;
        if end > buffer.len() {
            return Err(format!(
                "{} holds the buffer view {index} beyond its buffer",
                self.what,
            ));
        }
        Ok(&buffer[offset..end])
    }

    pub(crate) fn accessor(&self, index: usize) -> Result<Accessor<'_>, String> {
        let held = self
            .accessors
            .get(index)
            .ok_or_else(|| format!("{} holds no accessor {index}", self.what))?;
        let component = Component::of(held.component_type, self.what)?;
        let components = match held.kind.as_str() {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            "MAT4" => 16,
            other => {
                return Err(format!(
                    "{} holds the accessor {index} of type {other}",
                    self.what
                ));
            }
        };
        let element = component.size() * components;
        let base = match held.buffer_view {
            Some(view_index) => {
                let view = self
                    .views
                    .get(view_index)
                    .ok_or_else(|| format!("{} holds no buffer view {view_index}", self.what))?;
                let stride = match self.decoded.get(view_index) {
                    Some(Some((held, _))) => *held,
                    _ => view.byte_stride.unwrap_or(element),
                };
                if stride < element {
                    return Err(format!(
                        "{} holds the buffer view {view_index} of stride {stride} below {element}",
                        self.what,
                    ));
                }
                let offset = held.byte_offset.unwrap_or(0);
                let length = if held.count == 0 {
                    0
                } else {
                    stride
                        .checked_mul(held.count - 1)
                        .and_then(|bytes| bytes.checked_add(element))
                        .ok_or_else(|| {
                            format!(
                                "{} holds the accessor {index} beyond its buffer view",
                                self.what
                            )
                        })?
                };
                let held = self.held(view_index)?;
                if offset
                    .checked_add(length)
                    .is_none_or(|end| end > held.len())
                {
                    return Err(format!(
                        "{} holds the accessor {index} beyond its buffer view",
                        self.what,
                    ));
                }
                Base::Bytes {
                    bytes: &held[offset..offset + length],
                    stride,
                }
            }
            None => {
                if held.byte_offset.is_some() {
                    return Err(format!(
                        "{} holds the accessor {index} of a byte offset without a buffer view",
                        self.what,
                    ));
                }
                Base::Zero
            }
        };
        let sparse = held
            .sparse
            .as_ref()
            .map(|sparse| self.sparse(sparse, index, held.count, element, component))
            .transpose()?;
        Ok(Accessor {
            base,
            sparse,
            count: held.count,
            component,
            normalized: held.normalized.unwrap_or(false),
            components,
            element,
            index,
            what: self.what,
        })
    }

    pub(crate) fn index_accessor(&self, index: usize) -> Result<Accessor<'_>, String> {
        let held = self
            .accessors
            .get(index)
            .ok_or_else(|| format!("{} holds no accessor {index}", self.what))?;
        if held.kind != "SCALAR" {
            return Err(format!(
                "{} holds the accessor {index} of type {} for indices",
                self.what, held.kind,
            ));
        }
        if held.count == 0 {
            return Err(format!(
                "{} holds the accessor {index} of no index",
                self.what
            ));
        }
        if !matches!(held.component_type, 5121 | 5123 | 5125) {
            return Err(format!(
                "{} holds the accessor {index} of indices in the component {}",
                self.what, held.component_type,
            ));
        }
        if let Some(view) = held.buffer_view
            && self
                .decoded
                .get(view)
                .is_none_or(|decoded| decoded.is_none())
            && self
                .views
                .get(view)
                .is_some_and(|view| view.byte_stride.is_some())
        {
            return Err(format!(
                "{} holds the accessor {index} of indices in the strided buffer view {view}",
                self.what,
            ));
        }
        if let Some(view) = held.buffer_view
            && let Some(Some((stride, _))) = self.decoded.get(view)
        {
            let size = Component::of(held.component_type, self.what)?.size();
            if *stride != size {
                return Err(format!(
                    "{} holds the accessor {index} of indices in a decoded stride of {stride}",
                    self.what,
                ));
            }
        }
        self.accessor(index)
    }

    fn sparse(
        &self,
        sparse: &SparseDef,
        index: usize,
        count: usize,
        element: usize,
        component: Component,
    ) -> Result<Sparse<'_>, String> {
        if sparse.count == 0 || sparse.count > count {
            return Err(format!(
                "{} holds the accessor {index} replacing {} of {count} elements",
                self.what, sparse.count,
            ));
        }
        let indices_component = Component::of(sparse.indices.component_type, self.what)?;
        let index_size = indices_component.unsigned_size().ok_or_else(|| {
            format!(
                "{} holds the accessor {index} of sparse indices in the component {}",
                self.what, sparse.indices.component_type,
            )
        })?;
        let indices_offset = sparse.indices.byte_offset.unwrap_or(0);
        let indices_length = sparse.count.checked_mul(index_size).ok_or_else(|| {
            format!(
                "{} holds the accessor {index} beyond its sparse indices",
                self.what
            )
        })?;
        let held = self.packed(
            sparse.indices.buffer_view,
            indices_offset,
            indices_length,
            index_size,
            index_size,
            &format!(
                "the sparse indices of the accessor {index} of {}",
                self.what
            ),
        )?;
        let mut indices = Vec::with_capacity(sparse.count);
        for at in 0..sparse.count {
            self.check(self.what)?;
            let value = indices_component
                .unsigned(&held[at * index_size..])
                .ok_or_else(|| {
                    format!(
                        "the sparse indices of the accessor {index} of {}",
                        self.what
                    )
                })?;
            if indices.last().is_some_and(|previous| value <= *previous) {
                return Err(format!(
                    "{} holds the accessor {index} of sparse indices out of order",
                    self.what,
                ));
            }
            if value as usize >= count {
                return Err(format!(
                    "{} holds the accessor {index} replacing the element {value} of {count}",
                    self.what,
                ));
            }
            indices.push(value);
        }
        let values_offset = sparse.values.byte_offset.unwrap_or(0);
        let values_length = sparse.count.checked_mul(element).ok_or_else(|| {
            format!(
                "{} holds the accessor {index} beyond its sparse values",
                self.what
            )
        })?;
        let values = self.packed(
            sparse.values.buffer_view,
            values_offset,
            values_length,
            component.size(),
            element,
            &format!("the sparse values of the accessor {index} of {}", self.what),
        )?;
        Ok(Sparse { indices, values })
    }

    fn packed(
        &self,
        view_index: usize,
        offset: usize,
        length: usize,
        alignment: usize,
        element: usize,
        what: &str,
    ) -> Result<&[u8], String> {
        let view = self
            .views
            .get(view_index)
            .ok_or_else(|| format!("{what} names no buffer view {view_index}"))?;
        match self.decoded.get(view_index) {
            Some(Some((stride, _))) => {
                if *stride != element {
                    return Err(format!("{what} strides the buffer view {view_index}"));
                }
            }
            _ => {
                if view.byte_stride.is_some() {
                    return Err(format!("{what} strides the buffer view {view_index}"));
                }
            }
        }
        if !offset.is_multiple_of(alignment)
            || !view.byte_offset.unwrap_or(0).is_multiple_of(alignment)
        {
            return Err(format!(
                "{what} reads the buffer view {view_index} off its {alignment} byte alignment",
            ));
        }
        let held = self.held(view_index)?;
        if offset
            .checked_add(length)
            .is_none_or(|end| end > held.len())
        {
            return Err(format!("{what} reads beyond the buffer view {view_index}"));
        }
        Ok(&held[offset..offset + length])
    }
}

fn fallback_buffers(
    document: &Document,
    specs: &[Option<crate::meshopt::ViewSpec>],
    marked: &[bool],
    what: &str,
) -> Result<Vec<bool>, String> {
    let mut held = marked.to_vec();
    for (index, buffer) in document.buffers.iter().enumerate() {
        let plain = document
            .buffer_views
            .iter()
            .enumerate()
            .find(|(view, held_view)| held_view.buffer == index && specs[*view].is_none());
        let compressed = document
            .buffer_views
            .iter()
            .enumerate()
            .find(|(view, held_view)| held_view.buffer == index && specs[*view].is_some());
        let source = specs
            .iter()
            .enumerate()
            .find(|(_, spec)| spec.is_some_and(|spec| spec.buffer == index));
        if held[index] {
            if let Some((view, _)) = plain {
                return Err(format!(
                    "{what} holds the fallback buffer {index} beneath the uncompressed buffer view {view}"
                ));
            }
            if let Some((view, _)) = source {
                return Err(format!(
                    "{what} holds the fallback buffer {index} as compressed data of the buffer view {view}"
                ));
            }
            continue;
        }
        if buffer.uri.is_none()
            && index != 0
            && plain.is_none()
            && compressed.is_some()
            && source.is_none()
        {
            held[index] = true;
        }
    }
    Ok(held)
}

fn decode_view(
    buffers: &[Cow<'_, [u8]>],
    fallback: &[bool],
    view: &BufferView,
    spec: &crate::meshopt::ViewSpec,
    index: usize,
    what: &str,
    budget: &mut u64,
) -> Result<Vec<u8>, String> {
    use crate::meshopt::{Filter, Mode};
    let length = spec.byte_stride.checked_mul(spec.count).ok_or_else(|| {
        format!("{what} holds the buffer view {index} spanning past the address space")
    })?;
    if length != view.byte_length {
        return Err(format!(
            "{what} holds the buffer view {index} of {} bytes for {} elements of {}",
            view.byte_length, spec.count, spec.byte_stride
        ));
    }
    if view
        .byte_stride
        .is_some_and(|stride| stride != spec.byte_stride)
    {
        return Err(format!(
            "{what} holds the buffer view {index} of a stride beneath a compression stride of {}",
            spec.byte_stride
        ));
    }
    let stride = spec.byte_stride;
    match spec.mode {
        Mode::Attributes => {
            if stride == 0 || stride > 256 || !stride.is_multiple_of(4) {
                return Err(format!(
                    "{what} holds the buffer view {index} of a compression stride of {stride}"
                ));
            }
        }
        Mode::Triangles => {
            if !spec.count.is_multiple_of(3) {
                return Err(format!(
                    "{what} holds the buffer view {index} of {} indices in a triangle compression",
                    spec.count
                ));
            }
            if stride != 2 && stride != 4 {
                return Err(format!(
                    "{what} holds the buffer view {index} of a compression stride of {stride}"
                ));
            }
            if spec.filter != Filter::None {
                return Err(format!(
                    "{what} holds the buffer view {index} with a filtered triangle compression"
                ));
            }
        }
        Mode::Indices => {
            if stride != 2 && stride != 4 {
                return Err(format!(
                    "{what} holds the buffer view {index} of a compression stride of {stride}"
                ));
            }
            if spec.filter != Filter::None {
                return Err(format!(
                    "{what} holds the buffer view {index} with a filtered index compression"
                ));
            }
        }
    }
    match spec.filter {
        Filter::None => {}
        Filter::Octahedral => {
            if spec.mode != Mode::Attributes || (stride != 4 && stride != 8) {
                return Err(format!(
                    "{what} holds the buffer view {index} of an octahedral filter over a stride of {stride}"
                ));
            }
        }
        Filter::Quaternion => {
            if spec.mode != Mode::Attributes || stride != 8 {
                return Err(format!(
                    "{what} holds the buffer view {index} of a quaternion filter over a stride of {stride}"
                ));
            }
        }
        Filter::Exponential => {
            if spec.mode != Mode::Attributes || !stride.is_multiple_of(4) {
                return Err(format!(
                    "{what} holds the buffer view {index} of an exponential filter over a stride of {stride}"
                ));
            }
        }
    }
    let charge = length as u64;
    if charge > *budget {
        return Err(format!(
            "{what} holds the buffer view {index} spanning {length} bytes where a decode holds at most {budget}"
        ));
    }
    *budget -= charge;
    let source = buffers.get(spec.buffer).ok_or_else(|| {
        format!(
            "{what} holds the buffer view {index} naming the buffer {}, which the model does not hold",
            spec.buffer
        )
    })?;
    if fallback[spec.buffer] {
        return Err(format!(
            "{what} holds the buffer view {index} compressing into the fallback buffer {}",
            spec.buffer
        ));
    }
    let end = spec
        .byte_offset
        .checked_add(spec.byte_length)
        .ok_or_else(|| {
            format!(
                "{what} holds the compressed data of the buffer view {index} beyond its buffer {}",
                spec.buffer
            )
        })?;
    if end > source.len() {
        return Err(format!(
            "{what} holds the compressed data of the buffer view {index} beyond its buffer {}",
            spec.buffer
        ));
    }
    crate::meshopt::decode(
        &source[spec.byte_offset..end],
        spec.count,
        stride,
        spec.mode,
        spec.filter,
    )
    .map_err(|error| format!("{what} holds the buffer view {index} {error}"))
}

enum Base<'a> {
    Bytes { bytes: &'a [u8], stride: usize },
    Zero,
}

struct Sparse<'a> {
    indices: Vec<u32>,
    values: &'a [u8],
}

pub(crate) struct Accessor<'a> {
    base: Base<'a>,
    sparse: Option<Sparse<'a>>,
    count: usize,
    component: Component,
    normalized: bool,
    components: usize,
    element: usize,
    index: usize,
    what: &'a str,
}

impl Accessor<'_> {
    pub(crate) fn count(&self) -> usize {
        self.count
    }

    pub(crate) fn components(&self) -> usize {
        self.components
    }

    pub(crate) fn scalar_at(&self, at: usize) -> Result<f32, String> {
        self.assert_kind(at, 1)?;
        if self.normalized || !matches!(self.component, Component::F32) {
            return Err(format!(
                "{} holds the accessor {} of scalars in another component",
                self.what, self.index,
            ));
        }
        Ok(self.scalar(at, 0))
    }

    pub(crate) fn vector2(&self, at: usize) -> Result<[f32; 2], String> {
        self.assert_kind(at, 2)?;
        Ok([self.scalar(at, 0), self.scalar(at, 1)])
    }

    pub(crate) fn vector3(&self, at: usize) -> Result<[f32; 3], String> {
        self.assert_kind(at, 3)?;
        Ok([self.scalar(at, 0), self.scalar(at, 1), self.scalar(at, 2)])
    }

    pub(crate) fn vector4(&self, at: usize) -> Result<[f32; 4], String> {
        self.assert_kind(at, 4)?;
        Ok([
            self.scalar(at, 0),
            self.scalar(at, 1),
            self.scalar(at, 2),
            self.scalar(at, 3),
        ])
    }

    pub(crate) fn joints(&self, at: usize) -> Result<[u32; 4], String> {
        self.assert_kind(at, 4)?;
        if self.normalized {
            return Err(format!(
                "{} holds a normalized accessor {} of joints",
                self.what, self.index,
            ));
        }
        if !matches!(
            self.component,
            Component::U8 | Component::U16 | Component::U32
        ) {
            return Err(format!(
                "{} holds the accessor {} of joints in another component",
                self.what, self.index,
            ));
        }
        Ok([
            self.scalar(at, 0) as u32,
            self.scalar(at, 1) as u32,
            self.scalar(at, 2) as u32,
            self.scalar(at, 3) as u32,
        ])
    }

    pub(crate) fn matrix4(&self, at: usize) -> Result<Mat4, String> {
        self.assert_kind(at, 16)?;
        if self.normalized || !matches!(self.component, Component::F32) {
            return Err(format!(
                "{} holds the accessor {} of matrices in another component",
                self.what, self.index,
            ));
        }
        Ok(Mat4::from_cols(
            Vec4::new(
                self.scalar(at, 0),
                self.scalar(at, 1),
                self.scalar(at, 2),
                self.scalar(at, 3),
            ),
            Vec4::new(
                self.scalar(at, 4),
                self.scalar(at, 5),
                self.scalar(at, 6),
                self.scalar(at, 7),
            ),
            Vec4::new(
                self.scalar(at, 8),
                self.scalar(at, 9),
                self.scalar(at, 10),
                self.scalar(at, 11),
            ),
            Vec4::new(
                self.scalar(at, 12),
                self.scalar(at, 13),
                self.scalar(at, 14),
                self.scalar(at, 15),
            ),
        ))
    }

    pub(crate) fn index(&self, at: usize) -> Result<u32, String> {
        self.assert_kind(at, 1)?;
        if self.normalized {
            return Err(format!(
                "{} holds a normalized accessor {} of indices",
                self.what, self.index,
            ));
        }
        let held = match self.overlay(at) {
            Some(bytes) => self.component.unsigned(bytes),
            None => match &self.base {
                Base::Bytes { bytes, stride } => self.component.unsigned(&bytes[at * stride..]),
                Base::Zero => Some(0),
            },
        };
        let Some(held) = held else {
            return Err(format!(
                "{} holds the accessor {} of indices in another component",
                self.what, self.index,
            ));
        };
        Ok(held)
    }

    pub(crate) fn scalar(&self, at: usize, channel: usize) -> f32 {
        let offset = channel * self.component.size();
        match self.overlay(at) {
            Some(bytes) => self.component.value(bytes, offset, self.normalized),
            None => match &self.base {
                Base::Bytes { bytes, stride } => {
                    self.component
                        .value(bytes, at * stride + offset, self.normalized)
                }
                Base::Zero => 0.0,
            },
        }
    }

    fn overlay(&self, at: usize) -> Option<&[u8]> {
        let sparse = self.sparse.as_ref()?;
        let at = u32::try_from(at).ok()?;
        let position = sparse.indices.binary_search(&at).ok()?;
        Some(&sparse.values[position * self.element..])
    }

    fn assert_kind(&self, at: usize, components: usize) -> Result<(), String> {
        if self.components != components {
            return Err(format!(
                "{} reads {} components from the accessor {} of {}",
                self.what, components, self.index, self.components,
            ));
        }
        if at >= self.count {
            return Err(format!(
                "{} reads the accessor {} past its {} elements",
                self.what, self.index, self.count,
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Component {
    I8,
    U8,
    I16,
    U16,
    U32,
    F32,
}

impl Component {
    fn of(component_type: u32, what: &str) -> Result<Self, String> {
        match component_type {
            5120 => Ok(Self::I8),
            5121 => Ok(Self::U8),
            5122 => Ok(Self::I16),
            5123 => Ok(Self::U16),
            5125 => Ok(Self::U32),
            5126 => Ok(Self::F32),
            other => Err(format!("{what} holds the accessor component {other}")),
        }
    }

    fn size(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::U32 | Self::F32 => 4,
        }
    }

    fn unsigned_size(self) -> Option<usize> {
        match self {
            Self::U8 => Some(1),
            Self::U16 => Some(2),
            Self::U32 => Some(4),
            _ => None,
        }
    }

    fn unsigned(self, bytes: &[u8]) -> Option<u32> {
        match self {
            Self::U8 => Some(u32::from(bytes[0])),
            Self::U16 => Some(u32::from(u16::from_le_bytes([bytes[0], bytes[1]]))),
            Self::U32 => Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])),
            _ => None,
        }
    }

    fn value(self, bytes: &[u8], at: usize, normalized: bool) -> f32 {
        match self {
            Self::I8 => {
                let value = bytes[at] as i8;
                if normalized {
                    (value as f32 / 127.0).max(-1.0)
                } else {
                    f32::from(value)
                }
            }
            Self::U8 => {
                let value = bytes[at];
                if normalized {
                    f32::from(value) / 255.0
                } else {
                    f32::from(value)
                }
            }
            Self::I16 => {
                let value = i16::from_le_bytes([bytes[at], bytes[at + 1]]);
                if normalized {
                    (value as f32 / 32767.0).max(-1.0)
                } else {
                    f32::from(value)
                }
            }
            Self::U16 => {
                let value = u16::from_le_bytes([bytes[at], bytes[at + 1]]);
                if normalized {
                    f32::from(value) / 65535.0
                } else {
                    f32::from(value)
                }
            }
            Self::U32 => {
                let value =
                    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
                if normalized {
                    value as f32 / 4294967295.0
                } else {
                    value as f32
                }
            }
            Self::F32 => {
                f32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
            }
        }
    }
}
