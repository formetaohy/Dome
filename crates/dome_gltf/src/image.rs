use crate::container::Container;
use crate::uri;
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum BufferSource {
    Container,
    File(PathBuf),
    Data(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ImageSource {
    File(PathBuf),
    Data(String),
    Slice {
        buffer: BufferSource,
        first: usize,
        last: usize,
    },
}

impl ImageSource {
    pub fn file(&self) -> Option<&Path> {
        match self {
            Self::File(path) => Some(path),
            Self::Slice {
                buffer: BufferSource::File(path),
                ..
            } => Some(path),
            Self::Data(_) | Self::Slice { .. } => None,
        }
    }

    pub fn resolve(
        &self,
        container: &[u8],
        file: Arc<[u8]>,
        what: &str,
    ) -> Result<Arc<[u8]>, String> {
        Ok(match self {
            Self::File(_) => file,
            Self::Data(uri) => Arc::from(&uri::data(uri, what)?[..]),
            Self::Slice {
                buffer,
                first,
                last,
            } => {
                let bytes: Cow<'_, [u8]> = match buffer {
                    BufferSource::Container => Cow::Borrowed(container),
                    BufferSource::File(_) => Cow::Borrowed(&file),
                    BufferSource::Data(uri) => Cow::Owned(uri::data(uri, what)?),
                };
                let held = bytes.get(*first..*last).ok_or_else(|| {
                    format!(
                        "{what} reads the bytes {first}..{last} of {} held",
                        bytes.len(),
                    )
                })?;
                Arc::from(held)
            }
        })
    }
}

pub(crate) fn sources(
    container: &Container<'_>,
    bytes: &[u8],
    document: &crate::document::Document,
    base: &Path,
    what: &str,
) -> Result<Vec<ImageSource>, String> {
    let binary = container.binary.and_then(|held| binary_first(bytes, held));
    document
        .images
        .iter()
        .enumerate()
        .map(|(index, image)| {
            let held = format!("image {index} of {what}");
            match (&image.uri, image.buffer_view) {
                (Some(uri), None) => {
                    match uri::path(uri, base).map_err(|error| format!("{held} {error}"))? {
                        Some(path) => Ok(ImageSource::File(path)),
                        None => Ok(ImageSource::Data(uri.clone())),
                    }
                }
                (None, Some(view)) => {
                    let view_index = view;
                    let view = document.buffer_views.get(view).ok_or_else(|| {
                        format!(
                            "{held} names the buffer view {view}, which the model does not hold"
                        )
                    })?;
                    if view
                        .extensions
                        .as_ref()
                        .is_some_and(crate::meshopt::compressed)
                    {
                        return Err(format!(
                            "{held} reads the compressed buffer view {view_index}"
                        ));
                    }
                    let source = document.buffers.get(view.buffer).ok_or_else(|| {
                        format!(
                            "{held} names the buffer {} of its view, which the model does not hold",
                            view.buffer,
                        )
                    })?;
                    let (buffer, shift) = match &source.uri {
                        Some(uri) => {
                            match uri::path(uri, base).map_err(|error| format!("{held} {error}"))? {
                                Some(path) => (BufferSource::File(path), 0),
                                None => (BufferSource::Data(uri.clone()), 0),
                            }
                        }
                        None if view.buffer == 0 => (
                            BufferSource::Container,
                            binary.ok_or_else(|| {
                                format!("{held} reads a binary chunk the model holds none")
                            })?,
                        ),
                        None => {
                            return Err(format!(
                                "{held} reads the buffer {} without a source",
                                view.buffer,
                            ));
                        }
                    };
                    let offset = view.byte_offset.unwrap_or(0);
                    let end = offset
                        .checked_add(view.byte_length)
                        .ok_or_else(|| format!("{held} reads a picture past the address space"))?;
                    if end > source.byte_length {
                        return Err(format!(
                            "{held} reads the bytes {offset}..{end} of a buffer of {}",
                            source.byte_length,
                        ));
                    }
                    let first = offset.checked_add(shift).ok_or_else(|| {
                        format!("{held} offsets its picture past the address space")
                    })?;
                    let last = first
                        .checked_add(view.byte_length)
                        .ok_or_else(|| format!("{held} spans a picture past the address space"))?;
                    Ok(ImageSource::Slice {
                        buffer,
                        first,
                        last,
                    })
                }
                _ => Err(format!("{held} holds no single source")),
            }
        })
        .collect()
}

fn binary_first(bytes: &[u8], binary: &[u8]) -> Option<usize> {
    let first = (binary.as_ptr() as usize).checked_sub(bytes.as_ptr() as usize)?;
    (first + binary.len() <= bytes.len()).then_some(first)
}
