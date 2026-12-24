//! Read small ranges from an inert PE file. No Windows image/resource loader.

use super::runtime_hints::RuntimeImports;
use super::ApplicationIcon;

use std::io::{Read, Seek, SeekFrom};

const MAX_READ: usize = 96 * 1024;
const MAX_VERSION: usize = 64 * 1024;
const MAX_RESOURCE_ENTRIES: usize = 128;
const MAX_SECTIONS: usize = 96;
const MAX_HEADER_OFFSET: u32 = 1024 * 1024;
const MAX_RESOURCE_SPAN: u32 = 64 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Fields {
    pub name: Option<String>,
    pub version: Option<String>,
    pub publisher: Option<String>,
    pub description: Option<String>,
    pub application_icon: Option<ApplicationIcon>,
    pub runtime_imports: RuntimeImports,
}

struct Bounded<R> {
    reader: R,
    len: u64,
    remaining: usize,
}

impl<R: Read + Seek> Bounded<R> {
    fn read(&mut self, offset: u64, count: usize) -> Option<Vec<u8>> {
        if offset.checked_add(count as u64)? > self.len || count > self.remaining {
            return None;
        }
        self.remaining -= count;
        let mut data = vec![0; count];
        self.reader.seek(SeekFrom::Start(offset)).ok()?;
        self.reader.read_exact(&mut data).ok()?;
        Some(data)
    }
}

fn le16(b: &[u8], n: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        b.get(n..n.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn le32(b: &[u8], n: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(n..n.checked_add(4)?)?.try_into().ok()?,
    ))
}

struct PeHeader {
    architecture: &'static str,
    optional: Vec<u8>,
    number_of_dirs: usize,
    sections: Vec<u8>,
}

fn begin<R: Read + Seek>(mut reader: R, remaining: usize) -> Option<(Bounded<R>, PeHeader)> {
    let len = reader.seek(SeekFrom::End(0)).ok()?;
    let mut read = Bounded {
        reader,
        len,
        remaining,
    };
    let dos = read.read(0, 64)?;
    if &dos[..2] != b"MZ" {
        return None;
    }
    let offset = le32(&dos, 60)?;
    if !(64..=MAX_HEADER_OFFSET).contains(&offset) {
        return None;
    }
    let pe = read.read(u64::from(offset), 24)?;
    if &pe[..4] != b"PE\0\0" {
        return None;
    }
    let characteristics = le16(&pe, 22)?;
    // An executable image, not a DLL. An .exe suffix alone is not evidence.
    if characteristics & 0x0002 == 0 || characteristics & 0x2000 != 0 {
        return None;
    }
    let architecture = match le16(&pe, 4)? {
        0x014c => "x86",
        0x8664 => "x64",
        0xaa64 => "arm64",
        _ => "unknown",
    };
    let optional_size = usize::from(le16(&pe, 20)?);
    let section_count = usize::from(le16(&pe, 6)?);
    if !(1..=MAX_SECTIONS).contains(&section_count) || !(2..=512).contains(&optional_size) {
        return None;
    }
    let optional_offset = u64::from(offset) + 24;
    let optional = read.read(optional_offset, optional_size)?;
    let number_of_dirs = match le16(&optional, 0)? {
        0x10b if optional_size >= 96 => 92,   // PE32
        0x20b if optional_size >= 112 => 108, // PE32+
        _ => return None,
    };
    let sections = read.read(optional_offset + optional_size as u64, section_count * 40)?;
    Some((
        read,
        PeHeader {
            architecture,
            optional,
            number_of_dirs,
            sections,
        },
    ))
}

pub(super) fn inspect<R: Read + Seek>(reader: R) -> Option<(&'static str, Fields)> {
    let (mut read, pe) = begin(reader, MAX_READ)?;
    let mut fields =
        read_version(&mut read, &pe.optional, pe.number_of_dirs, &pe.sections).unwrap_or_default();
    fields.application_icon = read_icon(&mut read, &pe, false).map(|(description, _)| description);
    // Imports have a separate bounded budget so large version resources do not
    // determine which import hints are available (or vice versa).
    read.remaining = 24 * 1024;
    fields.runtime_imports = RuntimeImports {
        load_time: runtime_import_table(&mut read, &pe, false).unwrap_or_default(),
        delay_load: runtime_import_table(&mut read, &pe, true).unwrap_or_default(),
    };
    Some((pe.architecture, fields))
}

/// Limited positive evidence, not a full loader simulation. Reject incomplete,
/// ambiguous or malformed tables; do not publish a partial list from a table.
fn runtime_import_table<R: Read + Seek>(
    read: &mut Bounded<R>,
    pe: &PeHeader,
    delayed: bool,
) -> Option<super::runtime_hints::ImportHints> {
    const MAX_DESCRIPTORS: usize = 128;
    const MAX_NAME_BYTES: u32 = 64;
    let (index, stride, name_at) = if delayed { (13, 32, 4) } else { (1, 20, 12) };
    if (le32(&pe.optional, pe.number_of_dirs)? as usize) <= index {
        return None;
    }
    let slot = pe.number_of_dirs + 4 + index * 8;
    let rva = le32(&pe.optional, slot)?;
    let size = le32(&pe.optional, slot + 4)?;
    if rva == 0
        || size < (stride * 2) as u32
        || size as usize > stride * MAX_DESCRIPTORS
        || !(size as usize).is_multiple_of(stride)
    {
        return None;
    }
    let offset = map_rva(&pe.sections, rva, size)?;
    let descriptors = read.read(offset, size as usize)?;
    let mut hints = super::runtime_hints::ImportHints::default();
    for row in descriptors.chunks_exact(stride) {
        if row.iter().all(|byte| *byte == 0) {
            return Some(hints);
        }
        // Only RVA-based delay descriptors are supported; do not interpret
        // legacy virtual-address descriptors as file ranges.
        if delayed && le32(row, 0)? != 1 {
            return None;
        }
        let name = le32(row, name_at)?;
        if name == 0 {
            return None;
        }
        // Conservative: require the fixed scan window to be mapped. Names too
        // close to an unmapped section boundary are left unclassified.
        let name_offset = map_rva(&pe.sections, name, MAX_NAME_BYTES)?;
        let bytes = read.read(name_offset, MAX_NAME_BYTES as usize)?;
        let end = bytes.iter().position(|byte| *byte == 0)?;
        let dll = &bytes[..end];
        if dll.is_empty()
            || !dll
                .iter()
                .all(|byte| byte.is_ascii_graphic() && !br"\/:".contains(byte))
        {
            return None;
        }
        hints.webview2 |= dll.eq_ignore_ascii_case(b"WebView2Loader.dll");
        hints.visual_cpp |= [
            b"vcruntime140.dll".as_slice(),
            b"vcruntime140_1.dll",
            b"msvcp140.dll",
            b"msvcp140_1.dll",
            b"msvcp140_2.dll",
            b"concrt140.dll",
        ]
        .iter()
        .any(|known| dll.eq_ignore_ascii_case(known));
    }
    None
}

// 256x256 BGRA plus a 1-bit, four-byte-aligned AND mask and the header.
// Other image formats are not extracted by this narrow service.
const MAX_DIB_BYTES: u32 = 40 + 256 * 256 * 4 + 256 * 32;

pub(super) fn extract_icon<R: Read + Seek>(reader: R) -> Option<(ApplicationIcon, Vec<u8>)> {
    let (mut read, pe) = begin(reader, MAX_READ + MAX_DIB_BYTES as usize)?;
    if pe.architecture == "unknown" {
        return None;
    }
    let (icon, image) = read_icon(&mut read, &pe, true)?;
    let image = image?;
    let mut ico = Vec::with_capacity(22 + image.len());
    ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    ico.extend([icon.width as u8, icon.height as u8, 0, 0]);
    ico.extend(1u16.to_le_bytes());
    ico.extend(icon.bit_depth.to_le_bytes());
    ico.extend((image.len() as u32).to_le_bytes());
    ico.extend(22u32.to_le_bytes());
    ico.extend(image);
    Some((icon, ico))
}

fn resource_table(
    optional: &[u8],
    number_of_dirs: usize,
    sections: &[u8],
) -> Option<(u32, u32, u64)> {
    if le32(optional, number_of_dirs)? <= 2 {
        return None;
    }
    let directory = number_of_dirs + 4 + 2 * 8;
    let resource_rva = le32(optional, directory)?;
    let extent = le32(optional, directory + 4)?;
    if resource_rva == 0 || !(16..=MAX_RESOURCE_SPAN).contains(&extent) {
        return None;
    }
    let root = map_rva(sections, resource_rva, extent)?;
    Some((resource_rva, extent, root))
}

fn read_version<R: Read + Seek>(
    read: &mut Bounded<R>,
    optional: &[u8],
    number_of_dirs: usize,
    sections: &[u8],
) -> Option<Fields> {
    let (resource_rva, extent, root) = resource_table(optional, number_of_dirs, sections)?;
    let mut bytes_at = |at: u32, len: usize| -> Option<Vec<u8>> {
        if u64::from(at).checked_add(len as u64)? > u64::from(extent) {
            return None;
        }
        read.read(root.checked_add(u64::from(at))?, len)
    };
    // PE resource levels: type, name, language, followed by one data entry.
    // Fixed traversal depth bounds cycles; selecting a single language gives a
    // predictable small upper read bound even for multilingual applications.
    let types = resource_entries(&mut bytes_at, 0)?;
    let (_, names_dir) = types
        .into_iter()
        .find(|(key, value)| *key == 16 && directory_bit(*value))?;
    let names = resource_entries(&mut bytes_at, names_dir & 0x7fff_ffff)?;
    let (_, lang_dir) = names.into_iter().find(|(_, value)| directory_bit(*value))?;
    let langs = resource_entries(&mut bytes_at, lang_dir & 0x7fff_ffff)?;
    let (_, data_entry) = langs
        .into_iter()
        .filter(|(_, value)| !directory_bit(*value))
        .min_by_key(|(id, _)| (if *id == 0x0409 { 0 } else { 1 }, *id))?;
    let data = bytes_at(data_entry, 16)?;
    let rva = le32(&data, 0)?;
    let size = le32(&data, 4)?;
    if size == 0
        || size as usize > MAX_VERSION
        || rva.checked_sub(resource_rva)?.checked_add(size)? > extent
    {
        return None;
    }
    let offset = map_rva(sections, rva, size)?;
    parse_version(&read.read(offset, size as usize)?)
}

// Only report a dimension when a numeric group references an ordinary image
// resource in the same language (or neutral) with a matching bounded header.
// This deliberately does not decode pixels or infer the Windows shell's choice.
fn read_icon<R: Read + Seek>(
    read: &mut Bounded<R>,
    pe: &PeHeader,
    extract: bool,
) -> Option<(ApplicationIcon, Option<Vec<u8>>)> {
    let (resource_rva, extent, root) =
        resource_table(&pe.optional, pe.number_of_dirs, &pe.sections)?;
    let read_len = read.len;
    let mut bytes_at = |at: u32, len: usize| -> Option<Vec<u8>> {
        if u64::from(at).checked_add(len as u64)? > u64::from(extent) {
            return None;
        }
        read.read(root.checked_add(u64::from(at))?, len)
    };
    let types = resource_entries(&mut bytes_at, 0)?;
    let groups = resource_entries(&mut bytes_at, numeric_dir(&types, 14)?)?;
    let images = resource_entries(&mut bytes_at, numeric_dir(&types, 3)?)?;
    let (group_id, _) = groups
        .iter()
        .filter(|(id, dir)| *id <= u32::from(u16::MAX) && directory_bit(*dir))
        .min_by_key(|(id, _)| *id)?;
    let group_langs = resource_entries(&mut bytes_at, numeric_dir(&groups, *group_id)?)?;
    let (language, _) = group_langs
        .iter()
        .filter(|(id, entry)| *id <= u32::from(u16::MAX) && !directory_bit(*entry))
        .min_by_key(|(id, _)| (*id != 0x0409, *id))?;
    let range = |data: &[u8]| {
        let rva = le32(data, 0)?;
        let size = le32(data, 4)?;
        let relative = rva.checked_sub(resource_rva)?;
        (relative.checked_add(size)? <= extent).then_some((relative, size))
    };
    let (group_at, group_size) = range(&bytes_at(
        unique_value(&group_langs, *language, false)?,
        16,
    )?)?;
    if !(20..=230).contains(&group_size) {
        return None;
    }
    let group = bytes_at(group_at, group_size as usize)?;
    let count = usize::from(le16(&group, 4)?);
    if le16(&group, 0)? != 0
        || le16(&group, 2)? != 1
        || !(1..=16).contains(&count)
        || group.len() != 6 + count * 14
    {
        return None;
    }
    group[6..].as_chunks::<14>().0.iter().find_map(|entry| {
        let id = u32::from(le16(entry, 12)?);
        let languages = resource_entries(&mut bytes_at, numeric_dir(&images, id)?)?;
        let (selected, _) = languages
            .iter()
            .filter(|(id, entry)| (*id == *language || *id == 0) && !directory_bit(*entry))
            .min_by_key(|(id, _)| *id != *language)?;
        let leaf = unique_value(&languages, *selected, false)?;
        let (at, size) = range(&bytes_at(leaf, 16)?)?;
        if !(40..=1024 * 1024).contains(&size)
            || size != le32(entry, 8)?
            || root
                .checked_add(u64::from(at))?
                .checked_add(u64::from(size))?
                > read_len
        {
            return None;
        }
        let header = bytes_at(at, 40)?;
        let dimensions = icon_header(&header)?;
        let dim = |value: u8| if value == 0 { 256 } else { u16::from(value) };
        let group_depth = le16(entry, 6)?;
        if entry[3] != 0
            || dimensions.width != dim(entry[0])
            || dimensions.height != dim(entry[1])
            || (group_depth != 0 && group_depth != dimensions.bit_depth)
        {
            return None;
        }
        if !extract {
            return Some((dimensions, None));
        }
        if entry[2] != 0
            || !matches!(le16(entry, 4)?, 0 | 1)
            || (at < group_at.checked_add(group_size)? && group_at < at.checked_add(size)?)
            || !valid_dib_layout(&header, &dimensions, size)
        {
            return None;
        }
        Some((dimensions, Some(bytes_at(at, size as usize)?)))
    })
}

fn valid_dib_layout(header: &[u8], image: &ApplicationIcon, size: u32) -> bool {
    // Accept only uncompressed 24/32-bit BITMAPINFOHEADER images with no
    // palette. All pixel and mask values are legal; exact stride/length is
    // enough to validate their complete storage without re-encoding.
    if size > MAX_DIB_BYTES
        || le32(header, 0) != Some(40)
        || !matches!(image.bit_depth, 24 | 32)
        || le32(header, 32) != Some(0)
        || le32(header, 36) != Some(0)
    {
        return false;
    }
    let width = u32::from(image.width);
    let height = u32::from(image.height);
    let xor_bytes = (width * u32::from(image.bit_depth)).div_ceil(32) * 4 * height;
    let mask_bytes = width.div_ceil(32) * 4 * height;
    size == 40 + xor_bytes + mask_bytes
        && le32(header, 20).is_some_and(|declared| declared == 0 || declared == xor_bytes)
}

fn unique_value(entries: &[(u32, u32)], id: u32, directory: bool) -> Option<u32> {
    let mut matches = entries.iter().filter(|(key, _)| *key == id);
    let (_, value) = matches.next()?;
    (directory_bit(*value) == directory && matches.next().is_none()).then_some(*value & 0x7fff_ffff)
}

fn numeric_dir(entries: &[(u32, u32)], id: u32) -> Option<u32> {
    unique_value(entries, id, true)
}

fn icon_header(header: &[u8]) -> Option<ApplicationIcon> {
    let (width, height, bit_depth) = if header.starts_with(b"\x89PNG\r\n\x1a\n") {
        if header.get(8..16)? != b"\0\0\0\x0dIHDR" || header[26..28] != [0, 0] || header[28] > 1 {
            return None;
        }
        let width = u32::from_be_bytes(header[16..20].try_into().ok()?);
        let height = u32::from_be_bytes(header[20..24].try_into().ok()?);
        let depth = u16::from(header[24]);
        let channels = match (header[25], depth) {
            (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) => 1,
            (2, 8 | 16) => 3,
            (4, 8 | 16) => 2,
            (6, 8 | 16) => 4,
            _ => return None,
        };
        (width, height, depth * channels)
    } else {
        // Standard uncompressed BITMAPINFOHEADER only. Its height includes
        // the XOR image and AND mask.
        let double_height = le32(header, 8)?;
        let depth = le16(header, 14)?;
        if le32(header, 0)? != 40
            || double_height % 2 != 0
            || le16(header, 12)? != 1
            || !matches!(depth, 1 | 4 | 8 | 16 | 24 | 32)
            || le32(header, 16)? != 0
        {
            return None;
        }
        (le32(header, 4)?, double_height / 2, depth)
    };
    ((1..=256).contains(&width) && (1..=256).contains(&height)).then_some(ApplicationIcon {
        width: width as u16,
        height: height as u16,
        bit_depth,
    })
}

fn directory_bit(n: u32) -> bool {
    n & 0x8000_0000 != 0
}

fn resource_entries(
    read: &mut impl FnMut(u32, usize) -> Option<Vec<u8>>,
    base: u32,
) -> Option<Vec<(u32, u32)>> {
    let header = read(base, 16)?;
    let count = usize::from(le16(&header, 12)?) + usize::from(le16(&header, 14)?);
    if count > MAX_RESOURCE_ENTRIES {
        return None;
    }
    let entries = read(base.checked_add(16)?, count * 8)?;
    entries
        .as_chunks::<8>()
        .0
        .iter()
        .map(|entry| Some((le32(entry, 0)?, le32(entry, 4)?)))
        .collect()
}

fn map_rva(sections: &[u8], rva: u32, size: u32) -> Option<u64> {
    let mut found = None;
    for section in sections.as_chunks::<40>().0 {
        let section_rva = le32(section, 12)?;
        let raw_size = le32(section, 16)?;
        let raw_offset = le32(section, 20)?;
        if let Some(relative) = rva.checked_sub(section_rva) {
            if relative
                .checked_add(size)
                .is_some_and(|end| end <= raw_size)
            {
                if found.is_some() || raw_offset == 0 {
                    return None;
                }
                found = Some(u64::from(raw_offset) + u64::from(relative));
            }
        }
    }
    found
}

struct Block<'a> {
    key: String,
    value: &'a [u8],
    children: &'a [u8],
    length: usize,
}

fn aligned(n: usize) -> Option<usize> {
    Some(n.checked_add(3)? & !3)
}

fn block(mut bytes: &[u8]) -> Option<Block<'_>> {
    let length = usize::from(le16(bytes, 0)?);
    bytes = bytes.get(..length)?;
    let value_len = usize::from(le16(bytes, 2)?);
    let unit = match le16(bytes, 4)? {
        0 => 1,
        1 => 2,
        _ => return None,
    };
    let mut pos = 6;
    let mut key = Vec::new();
    loop {
        let code = le16(bytes, pos)?;
        pos += 2;
        if code == 0 {
            break;
        }
        if key.len() >= 128 {
            return None;
        }
        key.push(code);
    }
    let begin = aligned(pos)?;
    // A childless zero-length node need not end with alignment padding.
    let end = begin.checked_add(value_len.checked_mul(unit)?)?;
    let value = if value_len == 0 {
        &[]
    } else {
        bytes.get(begin..end)?
    };
    let children = bytes.get(aligned(end)?..).unwrap_or_default();
    Some(Block {
        key: String::from_utf16(&key).ok()?,
        value,
        children,
        length,
    })
}

fn blocks(mut bytes: &[u8]) -> impl Iterator<Item = Block<'_>> {
    std::iter::from_fn(move || {
        let next = block(bytes)?;
        bytes = bytes.get(aligned(next.length)?..).unwrap_or_default();
        Some(next)
    })
}

fn clean_string(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf16(
        &bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .take_while(|&c| c != 0)
            .take(512)
            .collect::<Vec<_>>(),
    )
    .ok()?;
    let text = text
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect::<String>();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn parse_version(data: &[u8]) -> Option<Fields> {
    let root = block(data)?;
    if !root.key.eq_ignore_ascii_case("VS_VERSION_INFO") {
        return None;
    }
    let mut fields = Fields::default();
    let mut product_version = None;
    let mut file_version = None;
    for info in blocks(root.children).take(16) {
        if !info.key.eq_ignore_ascii_case("StringFileInfo") {
            continue;
        }
        for table in blocks(info.children).take(16) {
            for string in blocks(table.children).take(64) {
                let field = if string.key.eq_ignore_ascii_case("ProductName") {
                    &mut fields.name
                } else if string.key.eq_ignore_ascii_case("CompanyName") {
                    &mut fields.publisher
                } else if string.key.eq_ignore_ascii_case("FileDescription") {
                    &mut fields.description
                } else if string.key.eq_ignore_ascii_case("ProductVersion") {
                    &mut product_version
                } else if string.key.eq_ignore_ascii_case("FileVersion") {
                    &mut file_version
                } else {
                    continue;
                };
                if field.is_none() {
                    *field = clean_string(string.value);
                }
            }
        }
    }
    fields.version = product_version.or(file_version).or_else(|| {
        if le32(root.value, 0)? != 0xfeef_04bd || root.value.len() < 52 {
            return None;
        }
        let ms = le32(root.value, 8)?;
        let ls = le32(root.value, 12)?;
        (ms != 0 || ls != 0)
            .then(|| format!("{}.{}.{}.{}", ms >> 16, ms & 0xffff, ls >> 16, ls & 0xffff))
    });
    Some(fields)
}

#[cfg(test)]
pub(super) fn fixture(machine: u16, version: bool) -> Vec<u8> {
    fn put16(b: &mut [u8], at: usize, n: u16) {
        b[at..at + 2].copy_from_slice(&n.to_le_bytes());
    }
    fn put32(b: &mut [u8], at: usize, n: u32) {
        b[at..at + 4].copy_from_slice(&n.to_le_bytes());
    }
    fn node(key: &str, text: Option<&str>, children: &[Vec<u8>]) -> Vec<u8> {
        let mut data = vec![0; 6];
        data.extend(key.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes));
        data.resize(aligned(data.len()).unwrap(), 0);
        if let Some(text) = text {
            let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
            put16(&mut data, 2, wide.len() as u16);
            put16(&mut data, 4, 1);
            data.extend(wide.into_iter().flat_map(u16::to_le_bytes));
        }
        for child in children {
            data.resize(aligned(data.len()).unwrap(), 0);
            data.extend(child);
        }
        let n = data.len() as u16;
        put16(&mut data, 0, n);
        data
    }
    let mut b = vec![0; 1536];
    b[..2].copy_from_slice(b"MZ");
    put32(&mut b, 60, 0x40);
    b[0x40..0x44].copy_from_slice(b"PE\0\0");
    put16(&mut b, 0x44, machine);
    put16(&mut b, 0x46, 1);
    put16(&mut b, 0x54, 240);
    put16(&mut b, 0x56, 0x0002);
    let optional = 0x58;
    put16(&mut b, optional, 0x020b);
    put32(&mut b, optional + 108, 16);
    let section = optional + 240;
    put32(&mut b, section + 12, 0x1000);
    put32(&mut b, section + 16, 1024);
    put32(&mut b, section + 20, 512);
    if version {
        put32(&mut b, optional + 128, 0x1000);
        put32(&mut b, optional + 132, 1024);
        let root = 512;
        for (offset, id, target) in [(0, 16, 0x8000_0020), (32, 1, 0x8000_0040), (64, 0x0409, 96)] {
            put16(&mut b, root + offset + 14, 1);
            put32(&mut b, root + offset + 16, id);
            put32(&mut b, root + offset + 20, target);
        }
        let data = node(
            "VS_VERSION_INFO",
            None,
            &[node(
                "StringFileInfo",
                None,
                &[node(
                    "040904b0",
                    None,
                    &[
                        node("ProductName", Some("Example Tool"), &[]),
                        node("ProductVersion", Some("3.2.1"), &[]),
                        node("CompanyName", Some("Example Publisher"), &[]),
                        node("FileDescription", Some("Synthetic example"), &[]),
                    ],
                )],
            )],
        );
        put32(&mut b, root + 96, 0x1000 + 112);
        put32(&mut b, root + 100, data.len() as u32);
        b[root + 112..root + 112 + data.len()].copy_from_slice(&data);
    }
    b
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn version_resource_and_missing_fields_are_distinguished() {
        let (arch, fields) = inspect(Cursor::new(fixture(0x8664, true))).unwrap();
        assert_eq!(arch, "x64");
        assert_eq!(fields.name.as_deref(), Some("Example Tool"));
        assert_eq!(fields.version.as_deref(), Some("3.2.1"));
        assert_eq!(fields.publisher.as_deref(), Some("Example Publisher"));
        assert_eq!(fields.description.as_deref(), Some("Synthetic example"));
        for (machine, arch) in [(0x014c, "x86"), (0xaa64, "arm64"), (0x0200, "unknown")] {
            let (got, fields) = inspect(Cursor::new(fixture(machine, false))).unwrap();
            assert_eq!(got, arch);
            assert!(
                fields.name.is_none()
                    && fields.version.is_none()
                    && fields.publisher.is_none()
                    && fields.description.is_none()
            );
        }
    }

    #[test]
    fn classifies_bounded_load_time_and_rva_delay_imports() {
        let mut pe = fixture(0x8664, false);
        let opt = 0x58 + 112;
        let set = |bytes: &mut [u8], at: usize, value: u32| {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        };
        set(&mut pe, opt + 8, 0x1000);
        set(&mut pe, opt + 12, 40);
        set(&mut pe, opt + 13 * 8, 0x1040);
        set(&mut pe, opt + 13 * 8 + 4, 64);
        set(&mut pe, 512 + 12, 0x1080);
        set(&mut pe, 576, 1);
        set(&mut pe, 576 + 4, 0x10c0);
        pe[640..658].copy_from_slice(b"webview2loader.DLL");
        pe[704..721].copy_from_slice(b"vcruntime140.dll\0");
        let (_, f) = inspect(Cursor::new(&pe)).unwrap();
        assert!(f.runtime_imports.load_time.webview2);
        assert!(!f.runtime_imports.load_time.visual_cpp);
        assert!(f.runtime_imports.delay_load.visual_cpp);

        // Legacy delay descriptors and unterminated normal tables must not
        // produce positive evidence even with a known name in the image.
        set(&mut pe, 576, 0);
        set(&mut pe, 512 + 32, 0x1080);
        let (_, f) = inspect(Cursor::new(&pe)).unwrap();
        assert!(!f.runtime_imports.load_time.webview2);
        assert!(!f.runtime_imports.delay_load.visual_cpp);

        set(&mut pe, 512 + 32, 0);
        set(&mut pe, opt + 12, 41);
        let (_, f) = inspect(Cursor::new(&pe)).unwrap();
        assert!(!f.runtime_imports.load_time.webview2);
        set(&mut pe, opt + 12, 2561);
        let (_, f) = inspect(Cursor::new(&pe)).unwrap();
        assert!(!f.runtime_imports.load_time.webview2);
    }

    pub(crate) fn icon_fixture() -> Vec<u8> {
        let mut b = fixture(0x8664, false);
        fn put16(b: &mut [u8], at: usize, n: u16) {
            b[at..at + 2].copy_from_slice(&n.to_le_bytes());
        }
        fn put32(b: &mut [u8], at: usize, n: u32) {
            b[at..at + 4].copy_from_slice(&n.to_le_bytes());
        }
        put32(&mut b, 0x58 + 128, 0x1000);
        put32(&mut b, 0x58 + 132, 1024);
        let root = 512;
        put16(&mut b, root + 14, 2);
        put32(&mut b, root + 16, 3);
        put32(&mut b, root + 20, 0x8000_0060);
        put32(&mut b, root + 24, 14);
        put32(&mut b, root + 28, 0x8000_0020);
        for (offset, id, target) in [
            (32, 1, 0x8000_0040),
            (64, 0x409, 128),
            (96, 7, 0x8000_00a0),
            (160, 0x409, 184),
        ] {
            put16(&mut b, root + offset + 14, 1);
            put32(&mut b, root + offset + 16, id);
            put32(&mut b, root + offset + 20, target);
        }
        put32(&mut b, root + 128, 0x1000 + 144);
        put32(&mut b, root + 132, 20);
        let group = root + 144;
        put16(&mut b, group + 2, 1);
        put16(&mut b, group + 4, 1);
        b[group + 6..group + 8].copy_from_slice(&[1, 1]);
        put16(&mut b, group + 10, 1);
        put16(&mut b, group + 12, 32);
        put32(&mut b, group + 14, 48);
        put16(&mut b, group + 18, 7);
        put32(&mut b, root + 184, 0x1000 + 200);
        put32(&mut b, root + 188, 48);
        let image = root + 200;
        put32(&mut b, image, 40);
        put32(&mut b, image + 4, 1);
        put32(&mut b, image + 8, 2);
        put16(&mut b, image + 12, 1);
        put16(&mut b, image + 14, 32);
        b
    }

    #[test]
    fn icon_description_confirms_group_image_pair() {
        let (_, fields) = inspect(Cursor::new(icon_fixture())).unwrap();
        assert_eq!(
            fields.application_icon,
            Some(ApplicationIcon {
                width: 1,
                height: 1,
                bit_depth: 32,
            })
        );
        let (_, fields) = inspect(Cursor::new(fixture(0x8664, true))).unwrap();
        assert_eq!(fields.application_icon, None);
        assert_eq!(fields.name.as_deref(), Some("Example Tool"));
    }

    #[test]
    fn icon_description_refuses_inconsistent_or_unmapped_resources() {
        for (offset, byte) in [
            (144 + 6, 2),    // group dimension
            (144 + 18, 8),   // missing resource ID
            (144 + 4, 17),   // group count limit
            (188, 47),       // image-size disagreement
            (200 + 8, 3),    // invalid DIB height
            (184 + 1, 0x17), // image RVA outside resource range
            (176, 0x11),     // different image language, not neutral
        ] {
            let mut file = icon_fixture();
            file[512 + offset] = byte;
            let (_, fields) = inspect(Cursor::new(file)).unwrap();
            assert_eq!(fields.application_icon, None, "offset {offset}");
        }
        let (_, fields) = inspect(Cursor::new(&icon_fixture()[..512 + 247])).unwrap();
        assert_eq!(fields.application_icon, None);
    }

    #[test]
    fn full_extraction_refuses_truncated_oversized_and_ambiguous_icon_data() {
        let file = icon_fixture();
        assert!(extract_icon(Cursor::new(&file[..759])).is_none());
        let variants = [
            (512 + 14, 3),       // Duplicate type ID added below.
            (512 + 144 + 6, 2),  // Inconsistent dimensions.
            (512 + 200 + 20, 3), // Incorrect declared image byte count.
            (512 + 200 + 32, 1), // Unsupported palette.
        ];
        for (at, value) in variants {
            let mut file = file.clone();
            file[at] = value;
            if at == 512 + 14 {
                // A duplicate type entry is refused instead of silently picking.
                file[512 + 32..512 + 40].copy_from_slice(&[3, 0, 0, 0, 96, 0, 0, 128]);
            }
            assert!(extract_icon(Cursor::new(file)).is_none(), "{at}");
        }
        let mut oversized = file;
        let excessive = MAX_DIB_BYTES + 1;
        let raw_size = excessive + 512;
        oversized.resize(raw_size as usize + 512, 0);
        oversized[0x58 + 132..0x58 + 136].copy_from_slice(&raw_size.to_le_bytes());
        oversized[0x58 + 240 + 16..0x58 + 240 + 20].copy_from_slice(&raw_size.to_le_bytes());
        oversized[512 + 158..512 + 162].copy_from_slice(&excessive.to_le_bytes());
        oversized[512 + 188..512 + 192].copy_from_slice(&excessive.to_le_bytes());
        assert!(extract_icon(Cursor::new(oversized)).is_none());
    }

    #[test]
    fn png_header_requires_dimensions_and_supported_pixel_format() {
        let mut header = [0; 40];
        header[..16].copy_from_slice(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR");
        header[16..20].copy_from_slice(&256u32.to_be_bytes());
        header[20..24].copy_from_slice(&64u32.to_be_bytes());
        header[24..26].copy_from_slice(&[8, 6]);
        assert_eq!(
            icon_header(&header),
            Some(ApplicationIcon {
                width: 256,
                height: 64,
                bit_depth: 32,
            })
        );
        header[24] = 4;
        assert_eq!(icon_header(&header), None);
    }

    #[test]
    fn non_image_dll_and_incomplete_file_are_not_candidates() {
        assert!(inspect(Cursor::new(b"not an image")).is_none());
        let mut file = fixture(0x8664, true);
        assert!(inspect(Cursor::new(&file[..100])).is_none());
        file[0x57] = 0x20; // IMAGE_FILE_DLL
        assert!(inspect(Cursor::new(file)).is_none());
    }
}
