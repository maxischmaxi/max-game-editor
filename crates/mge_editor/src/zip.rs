//! Writes zip archives of built games. Only what that needs: deflate, no zip64.

use std::{
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};

/// The format without zip64 ends here.
const LIMIT: u64 = u32::MAX as u64;
const LOCAL: u32 = 0x0403_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;
/// Deflate, and names in UTF-8.
const VERSION: u16 = 20;
const UTF8: u16 = 0x0800;
const STORED: u16 = 0;
const DEFLATED: u16 = 8;
/// Made on unix, so the mode of a file is kept.
const MADE_BY: u16 = (3 << 8) | VERSION;
/// 1980-01-01, files of a build have no date worth keeping.
const DATE: u16 = (1 << 5) | 1;

/// A file that goes into an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Path inside the archive, with forward slashes.
    pub name: String,
    pub file: PathBuf,
    pub executable: bool,
}

/// Every file below `root`, named with `prefix` in front. Sorted, so archives do not differ by chance.
pub fn folder(root: &Path, prefix: &str) -> io::Result<Vec<Entry>> {
    fn walk(folder: &Path, name: &str, entries: &mut Vec<Entry>) -> io::Result<()> {
        let mut children: Vec<_> = fs::read_dir(folder)?.collect::<io::Result<_>>()?;
        children.sort_by_key(|child| child.file_name());
        for child in children {
            let file = child.file_name();
            let name = match name {
                "" => file.to_string_lossy().into_owned(),
                name => format!("{name}/{}", file.to_string_lossy()),
            };
            if child.file_type()?.is_dir() {
                walk(&child.path(), &name, entries)?;
            } else {
                entries.push(Entry {
                    name,
                    file: child.path(),
                    executable: false,
                });
            }
        }
        Ok(())
    }
    let mut entries = Vec::new();
    walk(root, prefix.trim_matches('/'), &mut entries)?;
    Ok(entries)
}

fn crc32(bytes: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = [0; 256];
        for (index, entry) in table.iter_mut().enumerate() {
            let mut value = index as u32;
            for _ in 0..8 {
                value = if value & 1 == 1 {
                    0xedb8_8320 ^ (value >> 1)
                } else {
                    value >> 1
                };
            }
            *entry = value;
        }
        table
    });
    let mut crc = u32::MAX;
    for byte in bytes {
        crc = table[((crc ^ u32::from(*byte)) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}

fn small(size: u64, what: &str) -> io::Result<u32> {
    u32::try_from(size).map_err(|_| io::Error::other(format!("{what} is larger than 4 GB")))
}

struct Written {
    name: String,
    method: u16,
    crc: u32,
    packed: u32,
    size: u32,
    offset: u32,
    mode: u32,
}

/// Writes the files into one archive. `step` is called after each file.
pub fn write(target: &Path, entries: &[Entry], mut step: impl FnMut()) -> io::Result<()> {
    let mut out = BufWriter::new(File::create(target)?);
    let mut offset = 0u64;
    let mut written = Vec::with_capacity(entries.len());
    for entry in entries {
        let name = entry.name.replace('\\', "/");
        let bytes = fs::read(&entry.file)?;
        let size = small(bytes.len() as u64, &name)?;
        let packed = miniz_oxide::deflate::compress_to_vec(&bytes, 6);
        // what does not get smaller is stored as it is
        let (method, data) = if packed.len() < bytes.len() {
            (DEFLATED, &packed)
        } else {
            (STORED, &bytes)
        };
        let file = Written {
            method,
            crc: crc32(&bytes),
            packed: data.len() as u32,
            size,
            offset: small(offset, "the archive")?,
            mode: if entry.executable {
                0o100_755
            } else {
                0o100_644
            },
            name,
        };
        out.write_all(&LOCAL.to_le_bytes())?;
        for value in [VERSION, UTF8, file.method, 0, DATE] {
            out.write_all(&value.to_le_bytes())?;
        }
        for value in [file.crc, file.packed, file.size] {
            out.write_all(&value.to_le_bytes())?;
        }
        out.write_all(&(file.name.len() as u16).to_le_bytes())?;
        out.write_all(&0u16.to_le_bytes())?;
        out.write_all(file.name.as_bytes())?;
        out.write_all(data)?;
        offset += 30 + file.name.len() as u64 + u64::from(file.packed);
        written.push(file);
        step();
    }

    let start = small(offset, "the archive")?;
    let mut length = 0u64;
    for file in &written {
        out.write_all(&CENTRAL.to_le_bytes())?;
        for value in [MADE_BY, VERSION, UTF8, file.method, 0, DATE] {
            out.write_all(&value.to_le_bytes())?;
        }
        for value in [file.crc, file.packed, file.size] {
            out.write_all(&value.to_le_bytes())?;
        }
        // name, extra field, comment, disk, internal attributes
        for value in [file.name.len() as u16, 0, 0, 0, 0] {
            out.write_all(&value.to_le_bytes())?;
        }
        out.write_all(&(file.mode << 16).to_le_bytes())?;
        out.write_all(&file.offset.to_le_bytes())?;
        out.write_all(file.name.as_bytes())?;
        length += 46 + file.name.len() as u64;
    }
    if offset + length > LIMIT || written.len() > usize::from(u16::MAX) {
        return Err(io::Error::other("the archive is larger than 4 GB"));
    }
    out.write_all(&END.to_le_bytes())?;
    let count = written.len() as u16;
    for value in [0, 0, count, count] {
        out.write_all(&value.to_le_bytes())?;
    }
    out.write_all(&(length as u32).to_le_bytes())?;
    out.write_all(&start.to_le_bytes())?;
    out.write_all(&0u16.to_le_bytes())?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mge_zip_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn short(bytes: &[u8], at: usize) -> usize {
        usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
    }

    fn long(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    /// Name, mode and content of every file, found through the central directory.
    fn read(archive: &Path) -> Vec<(String, u32, Vec<u8>)> {
        let bytes = fs::read(archive).unwrap();
        let end = bytes.len() - 22;
        assert_eq!(long(&bytes, end), END);
        let mut at = long(&bytes, end + 16) as usize;
        let mut files = Vec::new();
        for _ in 0..short(&bytes, end + 10) {
            assert_eq!(long(&bytes, at), CENTRAL);
            let method = short(&bytes, at + 10) as u16;
            let (crc, packed, size) = (
                long(&bytes, at + 16),
                long(&bytes, at + 20) as usize,
                long(&bytes, at + 24) as usize,
            );
            let name_length = short(&bytes, at + 28);
            let mode = long(&bytes, at + 38) >> 16;
            let local = long(&bytes, at + 42) as usize;
            let name = String::from_utf8(bytes[at + 46..at + 46 + name_length].to_vec()).unwrap();
            assert_eq!(long(&bytes, local), LOCAL);
            let data = local + 30 + short(&bytes, local + 26) + short(&bytes, local + 28);
            let data = &bytes[data..data + packed];
            let content = match method {
                STORED => data.to_vec(),
                _ => miniz_oxide::inflate::decompress_to_vec(data).unwrap(),
            };
            assert_eq!(content.len(), size);
            assert_eq!(crc32(&content), crc);
            files.push((name, mode, content));
            at += 46 + name_length;
        }
        files
    }

    #[test]
    fn the_checksum_is_the_one_of_zip() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn a_written_archive_reads_back() {
        let dir = scratch("back");
        let text = "money ".repeat(500);
        fs::write(dir.join("long.txt"), &text).unwrap();
        fs::write(dir.join("short.bin"), [7u8, 1, 3]).unwrap();
        fs::write(dir.join("empty"), []).unwrap();
        let entries = folder(&dir, "").unwrap();
        let archive = dir.with_extension("zip");
        let mut steps = 0;
        write(&archive, &entries, || steps += 1).unwrap();
        assert_eq!(steps, 3);
        assert!(fs::metadata(&archive).unwrap().len() < text.len() as u64);

        let files = read(&archive);
        let names: Vec<&str> = files.iter().map(|file| file.0.as_str()).collect();
        assert_eq!(names, ["empty", "long.txt", "short.bin"]);
        assert_eq!(files[0].2, b"");
        assert_eq!(files[1].2, text.as_bytes());
        assert_eq!(files[2].2, [7, 1, 3]);
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&archive);
    }

    #[test]
    fn executables_keep_their_mode() {
        let dir = scratch("mode");
        fs::write(dir.join("game"), b"binary").unwrap();
        fs::write(dir.join("notes.txt"), b"text").unwrap();
        let mut entries = folder(&dir, "").unwrap();
        entries[0].executable = true;
        let archive = dir.with_extension("zip");
        write(&archive, &entries, || {}).unwrap();
        let files = read(&archive);
        assert_eq!(files[0].1, 0o100_755);
        assert_eq!(files[1].1, 0o100_644);
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&archive);
    }

    #[test]
    fn names_use_forward_slashes() {
        let dir = scratch("names");
        fs::create_dir_all(dir.join("data/maps")).unwrap();
        fs::write(dir.join("data/maps/one.map.bin"), b"map").unwrap();
        fs::write(dir.join("game"), b"binary").unwrap();
        let mut entries = folder(&dir, "game-linux").unwrap();
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(
            names,
            ["game-linux/data/maps/one.map.bin", "game-linux/game"]
        );
        // a name that came from windows
        entries[1].name = "game-linux\\game".to_owned();
        let archive = dir.with_extension("zip");
        write(&archive, &entries, || {}).unwrap();
        let files = read(&archive);
        assert!(files.iter().all(|file| !file.0.contains('\\')));
        assert_eq!(files[1].0, "game-linux/game");
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&archive);
    }
}
