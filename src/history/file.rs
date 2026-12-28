use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use crate::history::{HistoryEntry, HistoryStore};

#[derive(Debug, Clone)]
pub struct FileHistoryStore {
    path: PathBuf,
}

impl FileHistoryStore {
    pub fn new(path: PathBuf) -> FileHistoryStore {
        FileHistoryStore { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl HistoryStore for FileHistoryStore {
    fn load(&self) -> io::Result<Vec<HistoryEntry>> {
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err),
        };

        let mut reader = BufReader::new(file);
        let mut raw = Vec::new();
        let mut entries = Vec::new();

        loop {
            raw.clear();
            let read = reader.read_until(b'\n', &mut raw)?;

            if read == 0 {
                break;
            }

            if !raw.ends_with(b"\n") {
                // skip partial trailing line from an interrupted write
                break;
            }

            raw.pop();

            if raw.ends_with(b"\r") {
                raw.pop();
            }

            if let Ok(line) = std::str::from_utf8(&raw)
                && let Some(entry) = decode_line(line)
            {
                entries.push(entry);
            }
        }

        Ok(entries)
    }

    fn append(&mut self, entry: &HistoryEntry) -> io::Result<()> {
        let encoded = encode_entry(entry);
        let mut file = open_private_append(&self.path)?;
        file.write_all(encoded.as_bytes())
    }
}

fn encode_entry(entry: &HistoryEntry) -> String {
    let mut out = format!("{}\t", entry.timestamp);

    for ch in entry.command.chars() {
        match ch {
            '\\' => out.push_str(r"\\"),
            '\n' => out.push_str(r"\n"),
            '\r' => out.push_str(r"\r"),
            '\t' => out.push_str(r"\t"),
            _ => out.push(ch),
        }
    }

    out.push('\n');
    out
}

fn decode_line(line: &str) -> Option<HistoryEntry> {
    let (ts_str, raw_cmd) = line.split_once('\t')?;
    let timestamp = ts_str.parse::<u64>().ok()?;
    let command = unescape(raw_cmd)?;

    Some(HistoryEntry { timestamp, command })
}

fn unescape(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();

    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }

        match chars.next()? {
            '\\' => out.push('\\'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            _ => return None,
        }
    }

    Some(out)
}

fn open_private_append(path: &Path) -> io::Result<File> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        create_private_dir(parent)?;
    }

    let mut opts = OpenOptions::new();
    opts.create(true).append(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    opts.open(path)
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;

    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let path =
                std::env::temp_dir().join(format!("teesh_hist_{}_{name}", std::process::id()));
            fs::create_dir_all(&path).expect("create temp dir");
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn entry(timestamp: u64, cmd: &str) -> HistoryEntry {
        HistoryEntry {
            timestamp,
            command: String::from(cmd),
        }
    }

    #[test]
    fn round_trips_multiline_escapes_and_unicode() {
        let dir = TempDir::new("roundtrip");
        let path = dir.0.join("nested").join("history");
        let mut store = FileHistoryStore::new(path);

        let items = vec![
            entry(10, "echo hi"),
            entry(20, "echo 'line 1\nline 2'"),
            entry(30, r"printf '\n\t\\'"),
            entry(40, "echo\ta\rb café 中 🚀"),
        ];

        for item in &items {
            store.append(item).expect("append");
        }

        assert_eq!(store.load().expect("load"), items);
    }

    #[test]
    fn handles_missing_file_and_skips_corrupt_or_truncated_lines() {
        let dir = TempDir::new("corrupt");
        let path = dir.0.join("history");
        let store = FileHistoryStore::new(path.clone());

        assert_eq!(store.load().expect("missing file"), Vec::new());

        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"1\techo ok\n");
        bytes.extend_from_slice(b"bad_ts\techo nope\n");
        bytes.extend_from_slice(b"missing_tab\n");
        bytes.extend_from_slice(b"2\tbad\\escape\n");
        bytes.extend_from_slice(b"3\t\xff\xfe\n");
        bytes.extend_from_slice(b"4\techo second\n");
        bytes.extend_from_slice(b"5\ttruncated_without_newline");
        fs::write(&path, bytes).expect("write corrupt file");

        assert_eq!(
            store.load().expect("load valid subset"),
            vec![entry(1, "echo ok"), entry(4, "echo second")]
        );
    }

    #[test]
    fn appends_across_sessions_and_sets_user_only_permissions() {
        let dir = TempDir::new("sessions");
        let path = dir.0.join("history");
        let mut session_a = FileHistoryStore::new(path.clone());
        let mut session_b = FileHistoryStore::new(path.clone());

        session_a.append(&entry(1, "git status")).expect("a1");
        session_b.append(&entry(2, "cargo test")).expect("b1");
        session_a.append(&entry(3, "git diff")).expect("a2");

        assert_eq!(
            session_b.load().expect("load"),
            vec![
                entry(1, "git status"),
                entry(2, "cargo test"),
                entry(3, "git diff"),
            ]
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }
}
