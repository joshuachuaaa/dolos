use rustix::fs::OFlags;
use std::fs::{self, File, Metadata};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

// A writer can swap the path between stat and open. Never block on a FIFO.
pub(crate) fn regular(path: &Path) -> io::Result<(File, Metadata)> {
    let check = |m: Metadata| {
        if m.is_file() {
            Ok(m)
        } else {
            Err(io::Error::other("not a regular file"))
        }
    };
    check(fs::metadata(path)?)?;
    let file = File::options()
        .read(true)
        .custom_flags(OFlags::NONBLOCK.bits() as i32)
        .open(path)?;
    let meta = check(file.metadata()?)?;
    Ok((file, meta))
}

const LIMIT: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct Tail {
    identity: Option<(u64, u64)>,
    change: (i64, i64),
    offset: u64,
    guard: Option<[u8; 128]>,
    partial: Vec<u8>,
    skipping: bool,
    oversized: bool,
}

impl Tail {
    fn guard(&self, file: &File) -> io::Result<[u8; 128]> {
        let mut bytes = [0; 128];
        let n = self.offset.min(bytes.len() as u64);
        file.read_exact_at(&mut bytes[..n as usize], self.offset - n)?;
        Ok(bytes)
    }

    pub fn reset_needed(&self, file: &File, meta: &Metadata) -> io::Result<bool> {
        if self.identity.is_none() {
            return Ok(false);
        }
        if self.identity != Some((meta.dev(), meta.ino())) || meta.len() < self.offset {
            return Ok(true);
        }
        // Truncation followed by regrowth can happen entirely between polls.
        if self.offset > 0
            && (meta.len() != self.offset || self.change != (meta.ctime(), meta.ctime_nsec()))
        {
            return Ok(Some(self.guard(file)?) != self.guard);
        }
        Ok(false)
    }

    pub fn warning(&self) -> Option<&'static str> {
        if self.oversized {
            Some("line exceeds 16 MiB")
        } else if !self.partial.is_empty() {
            Some("incomplete record")
        } else {
            None
        }
    }

    pub fn read(
        &mut self,
        mut file: File,
        meta: &Metadata,
        snapshot: bool,
        mut line: impl FnMut(&str),
    ) -> io::Result<()> {
        self.identity = Some((meta.dev(), meta.ino()));
        self.change = (meta.ctime(), meta.ctime_nsec());
        if meta.len() == self.offset {
            return Ok(());
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut reader = BufReader::with_capacity(65536, (&file).take(meta.len() - self.offset));
        loop {
            // Bound read_until itself. Discard a too-long line through its
            // delimiter, never interpreting a JSON-looking suffix as an event.
            let room = LIMIT + 1 - self.partial.len();
            let n = reader
                .by_ref()
                .take(room as u64)
                .read_until(b'\n', &mut self.partial)?;
            if n == 0 {
                break;
            }
            self.offset += n as u64;
            let complete = self.partial.ends_with(b"\n");
            if self.partial.len() > LIMIT {
                self.oversized = true;
                self.skipping = true;
            }
            if complete && !self.skipping {
                line(&String::from_utf8_lossy(&self.partial));
            }
            if complete || self.skipping {
                self.partial.clear();
                self.skipping = !complete;
            }
        }
        if snapshot && !self.partial.is_empty() {
            let text = String::from_utf8_lossy(&self.partial);
            if serde_json::from_str::<serde_json::Value>(&text).is_ok() {
                line(&text);
                self.partial.clear();
            }
        }
        if self.partial.is_empty() && self.partial.capacity() > 65536 {
            self.partial = Vec::new();
        }
        self.guard = Some(self.guard(&file)?);
        Ok(())
    }
}

#[test]
fn oversized_partial_is_consumed_once_and_recovers_at_newline() {
    let dir = Path::new("scratch");
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("tail-{}", std::process::id()));
    let file = File::create(&path).unwrap();
    file.set_len(LIMIT as u64 + 1).unwrap();
    let mut tail = Tail::default();
    let mut lines = Vec::new();
    for _ in 0..2 {
        let (f, m) = regular(&path).unwrap();
        tail.read(f, &m, false, |s| lines.push(s.to_owned()))
            .unwrap();
        assert_eq!(tail.offset, m.len());
        assert!(tail.partial.is_empty());
    }
    file.write_all_at(b"ignored\nok\n", tail.offset).unwrap();
    let (f, m) = regular(&path).unwrap();
    tail.read(f, &m, false, |s| lines.push(s.to_owned()))
        .unwrap();
    assert_eq!(lines, ["ok\n"]);
    fs::remove_file(path).unwrap();
}
