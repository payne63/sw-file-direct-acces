#![forbid(unsafe_code)]

//! Fast, read-only extraction from modern SolidWorks `.SLDPRT` and `.SLDASM`
//! files.
//!
//! The hot paths intentionally do not build a block directory and do not
//! verify CRCs: they search for the encoded name of the requested block and
//! inflate only that block. Use the slice-based functions when speed matters;
//! the `*_from_path` functions are convenience wrappers around `fs::read`.
//!
//! [`assembly`] rebuilds the component tree of an assembly from its
//! `swXmlContents/COMPINSTANCETREE` block, nested subassemblies included.

mod assembly;
mod benchmark;
mod xml;

pub use assembly::{assembly, assembly_from_path, assembly_with_options, Assembly, AssemblyOptions, Component};
pub use benchmark::{benchmark_custom_properties, benchmark_png, BenchmarkResult};

use flate2::{Decompress, FlushDecompress};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

/// The same string map as `document.custom_properties` in `rapport.json`.
///
/// A missing XML value is represented by `None`; an explicitly empty value is
/// represented by `Some("")`.
pub type CustomProperties = BTreeMap<String, Option<String>>;

const SIGNATURE: &[u8; 6] = &[0x14, 0x00, 0x06, 0x00, 0x08, 0x00];
const HEADER_LEN: usize = 26;
const MAX_INFLATED_SIZE: usize = 256 * 1024 * 1024;
const CUSTOM_PROPERTIES_BLOCK: &str = "docProps/Config-0-Properties.xml";
const PREVIEW_PNG_BLOCK: &str = "PreviewPNG";
const PREVIEW_BLOCK: &str = "Preview";
pub(crate) const COMPONENT_INSTANCE_TREE_BLOCK: &str = "swXmlContents/COMPINSTANCETREE";
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

static CUSTOM_PROPERTIES_NAME: OnceLock<Vec<u8>> = OnceLock::new();
static PREVIEW_PNG_NAME: OnceLock<Vec<u8>> = OnceLock::new();
static PREVIEW_NAME: OnceLock<Vec<u8>> = OnceLock::new();
static COMPONENT_INSTANCE_TREE_NAME: OnceLock<Vec<u8>> = OnceLock::new();

/// Errors returned by the extraction functions.
#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    NotFound(&'static str),
    InvalidData(String),
    Decompression(String),
    Xml(String),
    InvalidIterations,
    /// An assembly could not be rebuilt from its instance tree.
    Assembly(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "I/O error: {error}"),
            Self::NotFound(what) => write!(f, "{what} block not found"),
            Self::InvalidData(message) => write!(f, "invalid SLDPRT data: {message}"),
            Self::Decompression(message) => write!(f, "DEFLATE error: {message}"),
            Self::Xml(message) => write!(f, "XML error: {message}"),
            Self::InvalidIterations => write!(f, "benchmark iterations must be greater than zero"),
            Self::Assembly(message) => write!(f, "assembly error: {message}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy)]
pub(crate) struct BlockRef<'a> {
    payload: &'a [u8],
    expanded: usize,
}

fn swapped(name: &str) -> Vec<u8> {
    name.bytes().map(|byte| byte.rotate_left(4)).collect()
}

fn custom_properties_name() -> &'static [u8] {
    CUSTOM_PROPERTIES_NAME
        .get_or_init(|| swapped(CUSTOM_PROPERTIES_BLOCK))
        .as_slice()
}

fn preview_png_name() -> &'static [u8] {
    PREVIEW_PNG_NAME
        .get_or_init(|| swapped(PREVIEW_PNG_BLOCK))
        .as_slice()
}

pub(crate) fn preview_name() -> &'static [u8] {
    PREVIEW_NAME
        .get_or_init(|| swapped(PREVIEW_BLOCK))
        .as_slice()
}

pub(crate) fn component_instance_tree_name() -> &'static [u8] {
    COMPONENT_INSTANCE_TREE_NAME
        .get_or_init(|| swapped(COMPONENT_INSTANCE_TREE_BLOCK))
        .as_slice()
}

fn read_usize(data: &[u8], offset: usize) -> Option<usize> {
    let bytes: [u8; 4] = data.get(offset..offset.checked_add(4)?)?.try_into().ok()?;
    usize::try_from(u32::from_le_bytes(bytes)).ok()
}

/// Find a block by its nibble-swapped name without decoding every block name.
/// A candidate is accepted only when its 26-byte header and sizes line up.
pub(crate) fn find_block<'a>(data: &'a [u8], encoded_name: &[u8]) -> Option<BlockRef<'a>> {
    if encoded_name.is_empty() {
        return None;
    }
    let mut search_from = 0usize;
    while search_from < data.len() {
        let relative = data
            .get(search_from..)
            .and_then(|remaining| memchr::memmem::find(remaining, encoded_name))?;
        let name_at = search_from + relative;
        search_from = name_at + 1;
        if name_at < HEADER_LEN {
            continue;
        }
        let header = name_at - HEADER_LEN;
        if data.get(header..header + SIGNATURE.len()) != Some(SIGNATURE.as_slice()) {
            continue;
        }
        let name_len = match read_usize(data, header + 22) {
            Some(value) => value,
            None => continue,
        };
        let compressed = match read_usize(data, header + 14) {
            Some(value) => value,
            None => continue,
        };
        let expanded = match read_usize(data, header + 18) {
            Some(value) => value,
            None => continue,
        };
        let checksum = match read_usize(data, header + 10) {
            Some(value) => value,
            None => continue,
        };
        // Cache-cell records reuse the signature and the short Preview names.
        // They are index entries, not data blocks (same rule as the Python reader).
        if checksum == expanded.saturating_mul(2) && compressed == expanded / 2 {
            continue;
        }
        if name_len != encoded_name.len() || compressed == 0 || expanded > MAX_INFLATED_SIZE {
            continue;
        }
        let payload_at = match name_at.checked_add(name_len) {
            Some(value) => value,
            None => continue,
        };
        let end = match payload_at.checked_add(compressed) {
            Some(value) => value,
            None => continue,
        };
        let Some(payload) = data.get(payload_at..end) else {
            continue;
        };
        return Some(BlockRef { payload, expanded });
    }
    None
}

/// Inflate one raw-DEFLATE block, with a zlib-wrapper fallback for robustness.
/// The output vector is allocated once at the size declared in the header.
pub(crate) fn inflate_block(block: BlockRef<'_>) -> Result<Vec<u8>> {
    let mut last_error = None;
    for zlib_wrapper in [false, true] {
        let mut decoder = Decompress::new(zlib_wrapper);
        let mut output = Vec::new();
        output.try_reserve_exact(block.expanded).map_err(|error| {
            Error::Decompression(format!(
                "unable to allocate {} bytes: {error}",
                block.expanded
            ))
        })?;
        match decoder.decompress_vec(block.payload, &mut output, FlushDecompress::Finish) {
            Ok(_) if output.len() == block.expanded => return Ok(output),
            Ok(_) => {
                last_error = Some(format!(
                    "expected {} bytes, got {}",
                    block.expanded,
                    output.len()
                ));
            }
            Err(error) => last_error = Some(error.to_string()),
        }
    }
    Err(Error::Decompression(
        last_error.unwrap_or_else(|| "unable to inflate block".to_string()),
    ))
}

/// Extract only `document.custom_properties` from a SolidWorks part.
///
/// This is the fastest entry point when the file is already in memory. It does
/// not parse geometry, feature trees, or any other XML block.
pub fn custom_properties(data: &[u8]) -> Result<CustomProperties> {
    let block = find_block(data, custom_properties_name())
        .ok_or(Error::NotFound(CUSTOM_PROPERTIES_BLOCK))?;
    let xml = inflate_block(block)?;
    xml::parse_custom_properties(&xml)
}

/// Read a file and extract only its custom properties.
pub fn custom_properties_from_path<P: AsRef<Path>>(path: P) -> Result<CustomProperties> {
    let data = fs::read(path)?;
    custom_properties(&data)
}

/// Extract the embedded PNG preview.
///
/// The returned `Cow` borrows the input when the PNG is stored uncompressed and
/// owns a vector only when DEFLATE decompression is necessary.
pub fn png(data: &[u8]) -> Result<Cow<'_, [u8]>> {
    for name in [preview_png_name(), preview_name()] {
        let Some(block) = find_block(data, name) else {
            continue;
        };
        if block.payload.starts_with(PNG_MAGIC) && block.payload.len() == block.expanded {
            return Ok(Cow::Borrowed(block.payload));
        }
        if let Ok(bytes) = inflate_block(block) {
            if bytes.starts_with(PNG_MAGIC) && bytes.len() == block.expanded {
                return Ok(Cow::Owned(bytes));
            }
        }
    }
    Err(Error::NotFound("PNG (PreviewPNG or Preview)"))
}

/// Read a file and return its embedded PNG as an owned vector.
pub fn png_from_path<P: AsRef<Path>>(path: P) -> Result<Vec<u8>> {
    let data = fs::read(path)?;
    Ok(png(&data)?.into_owned())
}

/// Alias for callers that prefer an explicit extraction name.
pub use custom_properties as extract_custom_properties;
/// Alias for callers that prefer an explicit extraction name.
pub use png as extract_png;

#[cfg(test)]
mod tests {
    use super::swapped;

    #[test]
    fn names_are_nibble_swapped() {
        assert_eq!(
            swapped("PreviewPNG"),
            b"\x05\x27\x56\x67\x96\x56\x77\x05\xe4\x74"
        );
        assert_eq!(swapped("A"), b"\x14");
    }
}
