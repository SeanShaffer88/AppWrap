//! Read small ranges from an inert PE file. No Windows image/resource loader.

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

pub(super) fn inspect<R: Read + Seek>(mut reader: R) -> Option<(&'static str, Fields)> {
    let len = reader.seek(SeekFrom::End(0)).ok()?;
    let mut read = Bounded {
        reader,
        len,
        remaining: MAX_READ,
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
    let fields = read_version(&mut read, &optional, number_of_dirs, &sections).unwrap_or_default();
    Some((architecture, fields))
}

fn read_version<R: Read + Seek>(
    read: &mut Bounded<R>,
    optional: &[u8],
    number_of_dirs: usize,
    sections: &[u8],
) -> Option<Fields> {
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
mod tests {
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
    fn non_image_dll_and_incomplete_file_are_not_candidates() {
        assert!(inspect(Cursor::new(b"not an image")).is_none());
        let mut file = fixture(0x8664, true);
        assert!(inspect(Cursor::new(&file[..100])).is_none());
        file[0x57] = 0x20; // IMAGE_FILE_DLL
        assert!(inspect(Cursor::new(file)).is_none());
    }
}
