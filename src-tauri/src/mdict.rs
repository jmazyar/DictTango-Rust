//! Reader for MDict dictionary files (`.mdx` entries and `.mdd` resources).
//!
//! Supports file format versions 1.x and 2.x with zlib, LZO or no compression,
//! including dictionaries whose key index is encrypted (`Encrypted="2"`).
//! Dictionaries that require a registration code (`Encrypted="1"`) and the
//! newer 3.0 format are rejected with an error.

use encoding_rs::{Encoding, GB18030, UTF_16BE, UTF_16LE, UTF_8};
use ripemd::{Digest, Ripemd128};
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

type Res<T> = Result<T, String>;

/// Number of decompressed record blocks kept in memory per file.
const BLOCK_CACHE_SIZE: usize = 16;
/// Upper bound for a single record, to guard against corrupt files.
const MAX_RECORD_SIZE: u64 = 256 * 1024 * 1024;

pub struct KeyEntry {
    pub offset: u64,
    pub text: String,
}

struct RecordBlock {
    file_offset: u64,
    compressed_size: u64,
    decompressed_offset: u64,
    decompressed_size: u64,
}

pub struct MdictFile {
    path: PathBuf,
    attributes: HashMap<String, String>,
    encoding: &'static Encoding,
    /// Keys sorted by record offset (the order they appear in the file).
    pub keys: Vec<KeyEntry>,
    blocks: Vec<RecordBlock>,
    total_size: u64,
    stylesheet: HashMap<String, (String, String)>,
    cache: Mutex<VecDeque<(usize, Arc<Vec<u8>>)>>,
}

impl MdictFile {
    /// Opens an MDict file and reads its key index. Record data is read lazily.
    pub fn open(path: &Path, is_mdd: bool) -> Res<Self> {
        let file = File::open(path).map_err(|e| format!("cannot open file: {e}"))?;
        let file_len = file
            .metadata()
            .map_err(|e| format!("cannot read file metadata: {e}"))?
            .len();
        let mut reader = BufReader::new(file);

        let header_len = u32::from_be_bytes(read_array(&mut reader)?) as u64;
        let header = read_vec(&mut reader, header_len, file_len)?;
        let _header_checksum: [u8; 4] = read_array(&mut reader)?;
        let (header_text, _) = UTF_16LE.decode_without_bom_handling(&header);
        let attributes = parse_attributes(&header_text);

        let version: f32 = attributes
            .get("GeneratedByEngineVersion")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(2.0);
        if version >= 3.0 {
            return Err(format!("MDict format version {version} is not supported"));
        }
        let encrypted: u32 = match attributes.get("Encrypted").map(|v| v.trim()) {
            None | Some("") => 0,
            Some(v) if v.eq_ignore_ascii_case("no") => 0,
            Some(v) if v.eq_ignore_ascii_case("yes") => 1,
            Some(v) => v.parse().unwrap_or(0),
        };
        if encrypted & 1 != 0 {
            return Err(
                "this dictionary is locked with a registration code, which is not supported"
                    .into(),
            );
        }

        let encoding = if is_mdd {
            UTF_16LE
        } else {
            encoding_for(attributes.get("Encoding").map(String::as_str))
        };
        let utf16 = encoding == UTF_16LE || encoding == UTF_16BE;
        let v2 = version >= 2.0;
        let number_width = if v2 { 8 } else { 4 };

        // Key section header.
        let key_header = read_vec(&mut reader, if v2 { 40 } else { 16 }, file_len)?;
        if v2 {
            let _checksum: [u8; 4] = read_array(&mut reader)?;
        }
        let mut pos = 0;
        let _num_key_blocks = read_number(&key_header, &mut pos, number_width)?;
        let _num_entries = read_number(&key_header, &mut pos, number_width)?;
        if v2 {
            let _key_info_decompressed_size = read_number(&key_header, &mut pos, number_width)?;
        }
        let key_info_size = read_number(&key_header, &mut pos, number_width)?;
        let key_blocks_size = read_number(&key_header, &mut pos, number_width)?;

        let key_info = read_vec(&mut reader, key_info_size, file_len)?;
        let key_block_sizes =
            parse_key_block_info(&key_info, v2, encrypted, utf16, number_width)?;

        let key_data = read_vec(&mut reader, key_blocks_size, file_len)?;
        let mut keys = Vec::new();
        let mut pos = 0usize;
        for (compressed, decompressed) in key_block_sizes {
            let end = pos
                .checked_add(compressed as usize)
                .filter(|end| *end <= key_data.len())
                .ok_or("key block extends past the end of the key section")?;
            let block = decompress_block(&key_data[pos..end], decompressed as usize)?;
            split_keys(&block, number_width, utf16, encoding, &mut keys)?;
            pos = end;
        }
        drop(key_data);

        // Record section header.
        let record_header = read_vec(&mut reader, number_width as u64 * 4, file_len)?;
        let mut pos = 0;
        let num_record_blocks = read_number(&record_header, &mut pos, number_width)?;
        let _num_entries = read_number(&record_header, &mut pos, number_width)?;
        let record_info_size = read_number(&record_header, &mut pos, number_width)?;
        let _record_blocks_size = read_number(&record_header, &mut pos, number_width)?;
        let record_info = read_vec(&mut reader, record_info_size, file_len)?;

        let mut file_offset = reader
            .stream_position()
            .map_err(|e| format!("cannot read file position: {e}"))?;
        let mut decompressed_offset = 0;
        let mut blocks = Vec::new();
        let mut pos = 0;
        for _ in 0..num_record_blocks {
            let compressed_size = read_number(&record_info, &mut pos, number_width)?;
            let decompressed_size = read_number(&record_info, &mut pos, number_width)?;
            blocks.push(RecordBlock {
                file_offset,
                compressed_size,
                decompressed_offset,
                decompressed_size,
            });
            file_offset += compressed_size;
            decompressed_offset += decompressed_size;
        }

        keys.sort_by_key(|key| key.offset);
        let stylesheet = parse_stylesheet(attributes.get("StyleSheet").map(String::as_str));

        Ok(Self {
            path: path.to_path_buf(),
            attributes,
            encoding,
            keys,
            blocks,
            total_size: decompressed_offset,
            stylesheet,
            cache: Mutex::new(VecDeque::new()),
        })
    }

    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes.get(name).map(String::as_str)
    }

    /// Raw bytes of the record that belongs to `self.keys[index]`.
    pub fn record_bytes(&self, index: usize) -> Res<Vec<u8>> {
        let start = self.keys.get(index).ok_or("entry not found")?.offset;
        let next = self.keys.partition_point(|key| key.offset <= start);
        let end = self.keys.get(next).map_or(self.total_size, |key| key.offset);
        if end < start || end - start > MAX_RECORD_SIZE {
            return Err("invalid record size".into());
        }
        self.read_range(start, end)
    }

    /// Decoded text of the record that belongs to `self.keys[index]`.
    pub fn record_text(&self, index: usize) -> Res<String> {
        let bytes = self.record_bytes(index)?;
        let (text, _) = self.encoding.decode_without_bom_handling(&bytes);
        let text = text.trim_end_matches(|ch: char| ch == '\0' || ch.is_whitespace());
        Ok(self.apply_stylesheet(text))
    }

    fn read_range(&self, start: u64, end: u64) -> Res<Vec<u8>> {
        let mut out = Vec::with_capacity((end - start) as usize);
        let mut pos = start;
        while pos < end {
            let index = self
                .blocks
                .partition_point(|b| b.decompressed_offset + b.decompressed_size <= pos);
            let Some(info) = self.blocks.get(index) else {
                return Err("record offset is outside the record section".into());
            };
            let block = self.block(index)?;
            let from = (pos - info.decompressed_offset) as usize;
            let to = (end.min(info.decompressed_offset + info.decompressed_size)
                - info.decompressed_offset) as usize;
            let slice = block
                .get(from..to)
                .ok_or("record block is smaller than declared")?;
            out.extend_from_slice(slice);
            pos = info.decompressed_offset + to as u64;
        }
        Ok(out)
    }

    fn block(&self, index: usize) -> Res<Arc<Vec<u8>>> {
        {
            let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((_, data)) = cache.iter().find(|(i, _)| *i == index) {
                return Ok(data.clone());
            }
        }
        let info = &self.blocks[index];
        let mut file = File::open(&self.path).map_err(|e| format!("cannot open file: {e}"))?;
        let file_len = file.metadata().map(|m| m.len()).unwrap_or(u64::MAX);
        file.seek(SeekFrom::Start(info.file_offset))
            .map_err(|e| format!("cannot seek in file: {e}"))?;
        let raw = read_vec(&mut file, info.compressed_size, file_len)?;
        let data = Arc::new(decompress_block(&raw, info.decompressed_size as usize)?);

        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.push_front((index, data.clone()));
        cache.truncate(BLOCK_CACHE_SIZE);
        Ok(data)
    }

    /// Expands the `` `n` `` style markers used by some dictionaries.
    fn apply_stylesheet(&self, text: &str) -> String {
        if self.stylesheet.is_empty() || !text.contains('`') {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len() * 2);
        let mut current: Option<&(String, String)> = None;
        let mut segment_start = 0;
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'`' {
                let digits = bytes[i + 1..]
                    .iter()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                let close = i + 1 + digits;
                if digits > 0 && bytes.get(close) == Some(&b'`') {
                    push_styled(&mut out, &text[segment_start..i], current);
                    current = self.stylesheet.get(&text[i + 1..close]);
                    i = close + 1;
                    segment_start = i;
                    continue;
                }
            }
            i += 1;
        }
        push_styled(&mut out, &text[segment_start..], current);
        out
    }
}

fn push_styled(out: &mut String, segment: &str, style: Option<&(String, String)>) {
    match style {
        None => out.push_str(segment),
        Some((begin, end)) if segment.ends_with('\n') => {
            out.push_str(begin);
            out.push_str(segment.trim_end());
            out.push_str(end);
            out.push_str("\r\n");
        }
        Some((begin, end)) => {
            out.push_str(begin);
            out.push_str(segment);
            out.push_str(end);
        }
    }
}

fn read_array<const N: usize>(reader: &mut impl Read) -> Res<[u8; N]> {
    let mut buf = [0u8; N];
    reader
        .read_exact(&mut buf)
        .map_err(|e| format!("unexpected end of file: {e}"))?;
    Ok(buf)
}

fn read_vec(reader: &mut impl Read, len: u64, file_len: u64) -> Res<Vec<u8>> {
    if len > file_len {
        return Err("file is truncated or corrupt".into());
    }
    let mut buf = vec![0u8; len as usize];
    reader
        .read_exact(&mut buf)
        .map_err(|e| format!("unexpected end of file: {e}"))?;
    Ok(buf)
}

fn read_number(data: &[u8], pos: &mut usize, width: usize) -> Res<u64> {
    let bytes = data
        .get(*pos..*pos + width)
        .ok_or("unexpected end of index data")?;
    *pos += width;
    Ok(bytes.iter().fold(0u64, |acc, &b| (acc << 8) | b as u64))
}

fn zlib(data: &[u8]) -> Res<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(data)
        .read_to_end(&mut out)
        .map_err(|e| format!("zlib decompression failed: {e}"))?;
    Ok(out)
}

fn decompress_block(block: &[u8], decompressed_size: usize) -> Res<Vec<u8>> {
    if block.len() < 8 {
        return Err("compressed block is too small".into());
    }
    let payload = &block[8..];
    match block[0] {
        0 => Ok(payload.to_vec()),
        1 => lzokay_native::decompress_all(payload, Some(decompressed_size))
            .map_err(|e| format!("LZO decompression failed: {e}")),
        2 => zlib(payload),
        other => Err(format!("unknown compression type {other}")),
    }
}

fn decrypt_key_info(data: &[u8]) -> Vec<u8> {
    let mut hasher = Ripemd128::new();
    hasher.update(&data[4..8]);
    hasher.update(0x3695u32.to_le_bytes());
    let key = hasher.finalize();

    let mut out = data[..8].to_vec();
    let mut previous = 0x36u8;
    for (i, &byte) in data[8..].iter().enumerate() {
        out.push(byte.rotate_left(4) ^ previous ^ (i as u8) ^ key[i % key.len()]);
        previous = byte;
    }
    out
}

/// Returns `(compressed, decompressed)` sizes of every key block.
fn parse_key_block_info(
    raw: &[u8],
    v2: bool,
    encrypted: u32,
    utf16: bool,
    number_width: usize,
) -> Res<Vec<(u64, u64)>> {
    let data = if v2 {
        if raw.len() < 8 || raw[..4] != [2, 0, 0, 0] {
            return Err("unsupported key index compression".into());
        }
        if encrypted & 2 != 0 {
            zlib(&decrypt_key_info(raw)[8..])?
        } else {
            zlib(&raw[8..])?
        }
    } else {
        raw.to_vec()
    };

    let (size_width, terminator) = if v2 { (2, 1) } else { (1, 0) };
    let text_bytes = |len: usize| {
        if utf16 {
            (len + terminator) * 2
        } else {
            len + terminator
        }
    };
    let mut sizes = Vec::new();
    let mut pos = 0;
    while pos < data.len() {
        let _entries = read_number(&data, &mut pos, number_width)?;
        let head_len = read_number(&data, &mut pos, size_width)? as usize;
        pos += text_bytes(head_len);
        let tail_len = read_number(&data, &mut pos, size_width)? as usize;
        pos += text_bytes(tail_len);
        let compressed = read_number(&data, &mut pos, number_width)?;
        let decompressed = read_number(&data, &mut pos, number_width)?;
        sizes.push((compressed, decompressed));
    }
    Ok(sizes)
}

fn split_keys(
    data: &[u8],
    number_width: usize,
    utf16: bool,
    encoding: &'static Encoding,
    keys: &mut Vec<KeyEntry>,
) -> Res<()> {
    let mut pos = 0;
    while pos + number_width <= data.len() {
        let offset = read_number(data, &mut pos, number_width)?;
        let end = if utf16 {
            let mut j = pos;
            while j + 1 < data.len() && !(data[j] == 0 && data[j + 1] == 0) {
                j += 2;
            }
            j.min(data.len())
        } else {
            data[pos..]
                .iter()
                .position(|&b| b == 0)
                .map_or(data.len(), |i| pos + i)
        };
        let (text, _) = encoding.decode_without_bom_handling(&data[pos..end]);
        keys.push(KeyEntry {
            offset,
            text: text.into_owned(),
        });
        pos = end + if utf16 { 2 } else { 1 };
    }
    Ok(())
}

fn encoding_for(label: Option<&str>) -> &'static Encoding {
    let label = label.unwrap_or("").trim().to_ascii_lowercase();
    match label.as_str() {
        "" => UTF_8,
        "gbk" | "gb2312" => GB18030,
        _ => Encoding::for_label(label.as_bytes()).unwrap_or(UTF_8),
    }
}

fn parse_attributes(text: &str) -> HashMap<String, String> {
    let mut attributes = HashMap::new();
    let mut rest = text;
    while let Some(eq) = rest.find("=\"") {
        let name_start = rest[..eq]
            .char_indices()
            .rev()
            .find(|(_, ch)| !(ch.is_alphanumeric() || *ch == '_'))
            .map_or(0, |(i, ch)| i + ch.len_utf8());
        let name = rest[name_start..eq].to_string();
        let after = &rest[eq + 2..];
        let Some(close) = after.find('"') else { break };
        attributes.insert(name, unescape(&after[..close]));
        rest = &after[close + 1..];
    }
    attributes
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

fn parse_stylesheet(text: Option<&str>) -> HashMap<String, (String, String)> {
    let mut styles = HashMap::new();
    let Some(text) = text else { return styles };
    let lines: Vec<&str> = text.lines().collect();
    for chunk in lines.chunks(3) {
        if let [number, begin, end] = chunk {
            styles.insert(
                number.trim().to_string(),
                (begin.to_string(), end.to_string()),
            );
        }
    }
    styles
}

#[cfg(test)]
pub(crate) mod test_writer {
    //! Minimal MDict writer used to produce fixtures for the tests.
    use super::*;
    use std::io::Write;

    pub struct Options {
        pub v2: bool,
        pub utf16: bool,
        pub encrypt_index: bool,
        pub compression: u8,
        pub title: &'static str,
    }

    fn number(out: &mut Vec<u8>, value: u64, v2: bool) {
        if v2 {
            out.extend_from_slice(&value.to_be_bytes());
        } else {
            out.extend_from_slice(&(value as u32).to_be_bytes());
        }
    }

    fn text(value: &str, utf16: bool) -> Vec<u8> {
        if utf16 {
            value.encode_utf16().flat_map(u16::to_le_bytes).collect()
        } else {
            value.as_bytes().to_vec()
        }
    }

    fn compress(data: &[u8], compression: u8) -> Vec<u8> {
        let mut out = vec![compression, 0, 0, 0, 0, 0, 0, 0];
        match compression {
            0 => out.extend_from_slice(data),
            2 => {
                let mut encoder =
                    flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(data).unwrap();
                out.extend(encoder.finish().unwrap());
            }
            _ => unimplemented!(),
        }
        out
    }

    fn encrypt(data: &[u8]) -> Vec<u8> {
        let mut hasher = Ripemd128::new();
        hasher.update(&data[4..8]);
        hasher.update(0x3695u32.to_le_bytes());
        let key = hasher.finalize();
        let mut out = data[..8].to_vec();
        let mut previous = 0x36u8;
        for (i, &plain) in data[8..].iter().enumerate() {
            let cipher = (plain ^ previous ^ (i as u8) ^ key[i % key.len()]).rotate_left(4);
            out.push(cipher);
            previous = cipher;
        }
        out
    }

    /// Writes entries (already sorted) using two key blocks and two record
    /// blocks, with the record split in the middle of an entry.
    pub fn build(entries: &[(&str, &[u8])], o: &Options) -> Vec<u8> {
        let v2 = o.v2;
        let encoding = if o.utf16 { "UTF-16" } else { "UTF-8" };
        let header = format!(
            "<Dictionary GeneratedByEngineVersion=\"{}\" Encrypted=\"{}\" Encoding=\"{encoding}\" Title=\"{}\"/>\r\n\0",
            if v2 { "2.0" } else { "1.2" },
            if o.encrypt_index { 2 } else { 0 },
            o.title
        );
        let header = text(&header, true);
        let mut out = Vec::new();
        out.extend_from_slice(&(header.len() as u32).to_be_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(&[0; 4]);

        let mut records = Vec::new();
        let mut offsets = Vec::new();
        for (_, record) in entries {
            offsets.push(records.len() as u64);
            records.extend_from_slice(record);
        }

        let terminator: &[u8] = if o.utf16 { &[0, 0] } else { &[0] };
        let middle = entries.len() / 2;
        let mut key_info = Vec::new();
        let mut key_blocks = Vec::new();
        for range in [0..middle, middle..entries.len()] {
            let mut block = Vec::new();
            for i in range.clone() {
                number(&mut block, offsets[i], v2);
                block.extend(text(entries[i].0, o.utf16));
                block.extend_from_slice(terminator);
            }
            let compressed = compress(&block, o.compression);
            number(&mut key_info, range.len() as u64, v2);
            for word in [entries[range.start].0, entries[range.end - 1].0] {
                let len = word.chars().map(char::len_utf16).sum::<usize>();
                let len = if o.utf16 { len } else { word.len() };
                if v2 {
                    key_info.extend_from_slice(&(len as u16).to_be_bytes());
                    key_info.extend(text(word, o.utf16));
                    key_info.extend_from_slice(terminator);
                } else {
                    key_info.push(len as u8);
                    key_info.extend(text(word, o.utf16));
                }
            }
            number(&mut key_info, compressed.len() as u64, v2);
            number(&mut key_info, block.len() as u64, v2);
            key_blocks.extend(compressed);
        }
        let key_info_len = key_info.len() as u64;
        if v2 {
            key_info = compress(&key_info, 2);
            key_info[4..8].copy_from_slice(&[1, 2, 3, 4]);
            if o.encrypt_index {
                key_info = encrypt(&key_info);
            }
        }

        number(&mut out, 2, v2);
        number(&mut out, entries.len() as u64, v2);
        if v2 {
            number(&mut out, key_info_len, v2);
        }
        number(&mut out, key_info.len() as u64, v2);
        number(&mut out, key_blocks.len() as u64, v2);
        if v2 {
            out.extend_from_slice(&[0; 4]);
        }
        out.extend(key_info);
        out.extend(key_blocks);

        let split = (offsets[middle] as usize + 1).min(records.len());
        let parts = [&records[..split], &records[split..]];
        let compressed: Vec<Vec<u8>> = parts.iter().map(|p| compress(p, o.compression)).collect();
        number(&mut out, 2, v2);
        number(&mut out, entries.len() as u64, v2);
        number(&mut out, if v2 { 32 } else { 16 }, v2);
        number(&mut out, compressed.iter().map(|c| c.len() as u64).sum(), v2);
        for (part, block) in parts.iter().zip(&compressed) {
            number(&mut out, block.len() as u64, v2);
            number(&mut out, part.len() as u64, v2);
        }
        for block in compressed {
            out.extend(block);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::test_writer::{build, Options};
    use super::*;

    fn roundtrip(options: Options, is_mdd: bool) {
        let entries: Vec<(String, Vec<u8>)> = (0..40)
            .map(|i| {
                let word = format!("wörd{i:02}");
                let record = if options.utf16 {
                    format!("<p>{word} definition</p>\0")
                        .encode_utf16()
                        .flat_map(u16::to_le_bytes)
                        .collect()
                } else {
                    format!("<p>{word} definition</p>\0").into_bytes()
                };
                (word, record)
            })
            .collect();
        let borrowed: Vec<(&str, &[u8])> =
            entries.iter().map(|(w, r)| (w.as_str(), r.as_slice())).collect();
        let dir = std::env::temp_dir().join(format!(
            "mdict-rust-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.mdx");
        std::fs::write(&path, build(&borrowed, &options)).unwrap();

        let file = MdictFile::open(&path, is_mdd).unwrap();
        assert_eq!(file.keys.len(), 40);
        assert_eq!(file.attribute("Title"), Some(options.title));
        for (i, (word, record)) in entries.iter().enumerate() {
            assert_eq!(&file.keys[i].text, word);
            assert_eq!(&file.record_bytes(i).unwrap(), record);
            if !is_mdd {
                assert_eq!(file.record_text(i).unwrap(), format!("<p>{word} definition</p>"));
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_v2_zlib_with_encrypted_index() {
        let options = Options { v2: true, utf16: false, encrypt_index: true, compression: 2, title: "Enc" };
        roundtrip(options, false);
    }

    #[test]
    fn reads_v2_utf16() {
        let options = Options { v2: true, utf16: true, encrypt_index: false, compression: 2, title: "U16" };
        roundtrip(options, false);
    }

    #[test]
    fn reads_v1_uncompressed() {
        let options = Options { v2: false, utf16: false, encrypt_index: false, compression: 0, title: "Old" };
        roundtrip(options, false);
    }

    #[test]
    fn reads_v2_mdd() {
        let options = Options { v2: true, utf16: true, encrypt_index: false, compression: 2, title: "Res" };
        roundtrip(options, true);
    }

    #[test]
    fn parses_header_attributes() {
        let attrs = parse_attributes(
            r#"<Dictionary GeneratedByEngineVersion="2.0" Encrypted="2" Title="A &amp; B" Description="&lt;b&gt;x&lt;/b&gt;"/>"#,
        );
        assert_eq!(attrs["GeneratedByEngineVersion"], "2.0");
        assert_eq!(attrs["Encrypted"], "2");
        assert_eq!(attrs["Title"], "A & B");
        assert_eq!(attrs["Description"], "<b>x</b>");
    }

    #[test]
    fn splits_utf8_keys() {
        let mut data = Vec::new();
        data.extend_from_slice(&0u64.to_be_bytes());
        data.extend_from_slice(b"apple\0");
        data.extend_from_slice(&42u64.to_be_bytes());
        data.extend_from_slice(b"banana\0");
        let mut keys = Vec::new();
        split_keys(&data, 8, false, UTF_8, &mut keys).unwrap();
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[1].text, "banana");
        assert_eq!(keys[1].offset, 42);
    }

    #[test]
    fn splits_utf16_keys() {
        let mut data = Vec::new();
        data.extend_from_slice(&7u32.to_be_bytes());
        for unit in "\\a.png".encode_utf16() {
            data.extend_from_slice(&unit.to_le_bytes());
        }
        data.extend_from_slice(&[0, 0]);
        let mut keys = Vec::new();
        split_keys(&data, 4, true, UTF_16LE, &mut keys).unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].text, "\\a.png");
        assert_eq!(keys[0].offset, 7);
    }
}
