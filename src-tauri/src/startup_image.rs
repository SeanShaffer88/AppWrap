//! Startup-only classification of the executable image. This is a structural
//! layout check, not Authenticode or embedded-payload trust verification.
use appwrap_core::archive::{ARCHIVE_MAGIC, OVERLAY_MAGIC, OVERLAY_TRAILER_LEN};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

const MAX_PE_OFFSET: u64 = 1024 * 1024;
const MAX_SECTIONS: usize = 96;
const MAX_OPTIONAL: usize = 4096;
const MAX_CERTIFICATES: usize = 64;

type LayoutResult<T> = Result<T, String>;

fn invalid(detail: &'static str) -> String {
    format!("Invalid executable layout: {detail}")
}
fn at<R: Read + Seek>(reader: &mut R, len: u64, offset: u64, bytes: &mut [u8]) -> LayoutResult<()> {
    if offset
        .checked_add(bytes.len() as u64)
        .is_none_or(|end| end > len)
    {
        return Err(invalid("read outside the file"));
    }
    reader
        .seek(SeekFrom::Start(offset))
        .map_err(|e| e.to_string())?;
    reader.read_exact(bytes).map_err(|e| e.to_string())
}
fn u16le(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}
fn u32le(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

/// End of the ordinary PE image on disk, including any structurally described
/// certificate table. The certificate bytes are not interpreted as a signature.
fn image_end<R: Read + Seek>(reader: &mut R, len: u64) -> LayoutResult<u64> {
    let mut dos = [0; 64];
    at(reader, len, 0, &mut dos)?;
    if &dos[..2] != b"MZ" {
        return Err(invalid("DOS header"));
    }
    let pe = u32le(&dos, 60) as u64;
    if !(64..=MAX_PE_OFFSET).contains(&pe) {
        return Err(invalid("PE header offset"));
    }
    let mut header = [0; 24];
    at(reader, len, pe, &mut header)?;
    if &header[..4] != b"PE\0\0" {
        return Err(invalid("PE signature"));
    }
    let sections = u16le(&header, 6) as usize;
    let opt_len = u16le(&header, 20) as usize;
    if !(1..=MAX_SECTIONS).contains(&sections) || !(96..=MAX_OPTIONAL).contains(&opt_len) {
        return Err(invalid("header count or size"));
    }
    let opt_start = pe + 24;
    let mut opt = vec![0; opt_len];
    at(reader, len, opt_start, &mut opt)?;
    let directory_start = match u16le(&opt, 0) {
        0x10b => 96,
        0x20b => 112,
        _ => return Err(invalid("optional header kind")),
    };
    if opt_len < directory_start {
        return Err(invalid("optional header truncated"));
    }
    let directories = u32le(&opt, directory_start - 4) as usize;
    if directories > (opt_len - directory_start) / 8 {
        return Err(invalid("directory count"));
    }
    let section_start = opt_start + opt_len as u64;
    let section_end = section_start + (sections * 40) as u64;
    let headers_end = u32le(&opt, 60) as u64;
    if headers_end < section_end || headers_end > len {
        return Err(invalid("size of headers"));
    }
    let mut records = vec![0; sections * 40];
    at(reader, len, section_start, &mut records)?;
    let mut spans = Vec::with_capacity(sections);
    for row in records.as_chunks::<40>().0 {
        let size = u32le(row, 16) as u64;
        if size == 0 {
            continue;
        }
        let offset = u32le(row, 20) as u64;
        let end = offset
            .checked_add(size)
            .ok_or_else(|| invalid("section range overflow"))?;
        if offset < headers_end || end > len {
            return Err(invalid("section range"));
        }
        spans.push((offset, end));
    }
    spans.sort_unstable();
    let mut end = headers_end;
    for (start, next) in spans {
        if start < end {
            return Err(invalid("overlapping raw sections"));
        }
        end = next;
    }
    if directories <= 4 {
        return Ok(end);
    }
    // The security directory is a file offset, not an RVA.
    let cert_offset = u32le(&opt, directory_start + 32) as u64;
    let cert_size = u32le(&opt, directory_start + 36) as u64;
    if cert_offset == 0 && cert_size == 0 {
        return Ok(end);
    }
    if cert_offset == 0
        || cert_size < 8
        || !cert_offset.is_multiple_of(8)
        || cert_offset < end
        || cert_offset - end > 7
    {
        return Err(invalid("certificate table placement"));
    }
    let cert_end = cert_offset
        .checked_add(cert_size)
        .ok_or_else(|| invalid("certificate table overflow"))?;
    if cert_end > len {
        return Err(invalid("certificate table range"));
    }
    let mut gap = [0; 7];
    let gap_len = (cert_offset - end) as usize;
    at(reader, len, end, &mut gap[..gap_len])?;
    if gap[..gap_len].iter().any(|&b| b != 0) {
        return Err(invalid("certificate alignment padding"));
    }
    let mut cursor = cert_offset;
    let mut entries = 0;
    while cursor < cert_end {
        entries += 1;
        if entries > MAX_CERTIFICATES || cert_end - cursor < 8 {
            return Err(invalid("certificate entry count or header"));
        }
        let mut record = [0; 8];
        at(reader, len, cursor, &mut record)?;
        let size = u32le(&record, 0) as u64;
        // WIN_CERTIFICATE, PKCS signed-data; layout only, not trust.
        if size <= 8 || !matches!(u16le(&record, 4), 0x0100 | 0x0200) || u16le(&record, 6) != 2 {
            return Err(invalid("certificate record"));
        }
        let padded = size
            .checked_add(7)
            .ok_or_else(|| invalid("certificate alignment overflow"))?
            & !7;
        let next = cursor
            .checked_add(padded)
            .ok_or_else(|| invalid("certificate range overflow"))?;
        if next > cert_end {
            return Err(invalid("certificate entry range"));
        }
        let mut padding = [0; 7];
        let pad_len = (padded - size) as usize;
        at(reader, len, cursor + size, &mut padding[..pad_len])?;
        if padding[..pad_len].iter().any(|&b| b != 0) {
            return Err(invalid("certificate entry padding"));
        }
        cursor = next;
    }
    Ok(cert_end)
}

fn classify_layout<R: Read + Seek>(reader: &mut R, len: u64) -> LayoutResult<bool> {
    let end = image_end(reader, len)?;
    if end == len {
        return Ok(false);
    }
    // A valid package appends an archive immediately after its runtime, then
    // the existing signed trailer. A damaged marker cannot silently become
    // the authoring application. Cryptographic checks remain in load_package.
    let trailer = len
        .checked_sub(OVERLAY_TRAILER_LEN)
        .ok_or_else(|| invalid("incomplete package trailer"))?;
    let mut header = [0; 24];
    at(reader, len, trailer, &mut header)?;
    if &header[..16] != OVERLAY_MAGIC {
        return Err(invalid(
            "unexpected trailing data or damaged package marker",
        ));
    }
    let archive_len = u64::from_le_bytes(header[16..24].try_into().unwrap());
    if archive_len < ARCHIVE_MAGIC.len() as u64 || trailer.checked_sub(archive_len) != Some(end) {
        return Err(invalid("package archive range"));
    }
    let mut magic = [0; 8];
    at(reader, len, end, &mut magic)?;
    if &magic != ARCHIVE_MAGIC {
        return Err(invalid("package archive marker"));
    }
    Ok(true)
}

pub(crate) fn generated_installer(path: &Path) -> LayoutResult<bool> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    classify_layout(&mut file, len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    fn put16(b: &mut [u8], o: usize, v: u16) {
        b[o..o + 2].copy_from_slice(&v.to_le_bytes());
    }
    fn put32(b: &mut [u8], o: usize, v: u32) {
        b[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn plain() -> Vec<u8> {
        let mut b = vec![0; 1024];
        b[..2].copy_from_slice(b"MZ");
        put32(&mut b, 60, 128);
        b[128..132].copy_from_slice(b"PE\0\0");
        put16(&mut b, 134, 1);
        put16(&mut b, 148, 240);
        put16(&mut b, 152, 0x20b);
        put32(&mut b, 152 + 60, 512);
        put32(&mut b, 152 + 108, 16);
        put32(&mut b, 392 + 16, 512);
        put32(&mut b, 392 + 20, 512);
        b
    }
    fn check(bytes: &[u8]) -> LayoutResult<bool> {
        classify_layout(&mut Cursor::new(bytes), bytes.len() as u64)
    }
    fn package(mut b: Vec<u8>) -> Vec<u8> {
        b.extend_from_slice(ARCHIVE_MAGIC);
        b.extend_from_slice(b"dummy signed archive metadata");
        let archive_len = (ARCHIVE_MAGIC.len() + b"dummy signed archive metadata".len()) as u64;
        let mut trailer = vec![0; OVERLAY_TRAILER_LEN as usize];
        trailer[..16].copy_from_slice(OVERLAY_MAGIC);
        trailer[16..24].copy_from_slice(&archive_len.to_le_bytes());
        b.extend_from_slice(&trailer);
        b
    }
    fn certified(mut b: Vec<u8>) -> Vec<u8> {
        put32(&mut b, 152 + 112 + 32, 1024);
        put32(&mut b, 152 + 112 + 36, 16);
        b.resize(1040, 0);
        put32(&mut b, 1024, 12);
        put16(&mut b, 1028, 0x0200);
        put16(&mut b, 1030, 2);
        b[1032..1036].copy_from_slice(b"fake");
        b
    }
    #[test]
    fn plain_bare_and_cert_layout_are_studio() {
        assert_eq!(check(&plain()), Ok(false));
        assert_eq!(check(&certified(plain())), Ok(false));
        assert_eq!(check(&package(plain())), Ok(true));
        assert_eq!(check(&package(certified(plain()))), Ok(true));
    }
    #[test]
    fn damaged_package_cannot_fall_back() {
        let b = package(plain());
        let trailer = b.len() - OVERLAY_TRAILER_LEN as usize;
        let mut wrong = b.clone();
        wrong[trailer] ^= 1;
        assert!(check(&wrong).is_err());
        let mut wrong = b.clone();
        wrong[1024] ^= 1;
        assert!(check(&wrong).is_err());
        let mut wrong = b.clone();
        wrong[trailer + 16..trailer + 24].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(check(&wrong).is_err());
        assert!(check(&b[..b.len() - 1]).is_err());
        let mut extra = plain();
        extra.push(0);
        assert!(check(&extra).is_err());
        // A completely stripped overlay is byte-identical to the runtime.
        assert_eq!(check(&b[..1024]), Ok(false));
    }
    #[test]
    fn malformed_pe_and_certificate_ranges_are_errors() {
        assert!(check(&plain()[..63]).is_err());
        let mut b = plain();
        put32(&mut b, 60, u32::MAX);
        assert!(check(&b).is_err());
        let mut b = plain();
        put32(&mut b, 392 + 20, u32::MAX);
        assert!(check(&b).is_err());
        let mut b = plain();
        put16(&mut b, 134, 97);
        assert!(check(&b).is_err());
        let mut b = plain();
        put32(&mut b, 152 + 108, u32::MAX);
        assert!(check(&b).is_err());
        let mut b = certified(plain());
        put32(&mut b, 152 + 112 + 32, u32::MAX);
        assert!(check(&b).is_err());
        let mut b = certified(plain());
        put32(&mut b, 1024, u32::MAX);
        assert!(check(&b).is_err());
        let mut b = certified(plain());
        b[1039] = 1;
        assert!(check(&b).is_err());
        let mut b = certified(plain());
        b.push(1);
        assert!(check(&b).is_err());
        assert!(generated_installer(Path::new("nonexistent-AppWrap-fixture.exe")).is_err());
    }
}
