use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use reedline::{
    FileBackedHistory, History, HistoryItem, HistoryItemId, HistorySessionId, Result, SearchQuery,
};

use crate::history::PrivacyFilter;

pub const DEFAULT_CAPACITY: usize = 10_000;

pub struct FilteredHistory {
    inner: FileBackedHistory,
    filter: PrivacyFilter,
}

impl FilteredHistory {
    pub fn in_memory(capacity: usize, filter: PrivacyFilter) -> Result<FilteredHistory> {
        Ok(FilteredHistory {
            inner: FileBackedHistory::new(capacity)?,
            filter,
        })
    }

    pub fn with_file(
        path: PathBuf,
        capacity: usize,
        filter: PrivacyFilter,
    ) -> Result<FilteredHistory> {
        prepare_private_file(&path)?;

        Ok(FilteredHistory {
            inner: FileBackedHistory::with_file(capacity, path)?,
            filter,
        })
    }
}

impl History for FilteredHistory {
    fn save(&mut self, item: HistoryItem) -> Result<HistoryItem> {
        if self.filter.should_ignore(&item.command_line) {
            return Ok(HistoryItem { id: None, ..item });
        }

        self.inner.save(item)
    }

    fn load(&self, id: HistoryItemId) -> Result<HistoryItem> {
        self.inner.load(id)
    }

    fn count(&self, query: SearchQuery) -> Result<i64> {
        self.inner.count(query)
    }

    fn search(&self, query: SearchQuery) -> Result<Vec<HistoryItem>> {
        self.inner.search(query)
    }

    fn update(
        &mut self,
        id: HistoryItemId,
        updater: &dyn Fn(HistoryItem) -> HistoryItem,
    ) -> Result<()> {
        self.inner.update(id, updater)
    }

    fn clear(&mut self) -> Result<()> {
        self.inner.clear()
    }

    fn delete(&mut self, id: HistoryItemId) -> Result<()> {
        self.inner.delete(id)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.inner.sync()
    }

    fn session(&self) -> Option<HistorySessionId> {
        self.inner.session()
    }
}

fn prepare_private_file(path: &Path) -> io::Result<()> {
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

    opts.open(path)?;
    Ok(())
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
    use reedline::SearchDirection;

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let path =
                std::env::temp_dir().join(format!("teesh_rl_hist_{}_{name}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp dir");
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn saved_commands(history: &dyn History) -> Vec<String> {
        history
            .search(SearchQuery::everything(SearchDirection::Forward, None))
            .expect("search")
            .into_iter()
            .map(|item| item.command_line)
            .collect()
    }

    #[test]
    fn skips_ignored_commands_and_saves_normal_ones() {
        let mut filter = PrivacyFilter::default();
        filter.extra_patterns.push(String::from("corp-token"));

        let mut history = FilteredHistory::in_memory(100, filter).expect("in_memory");

        let blocked = ["", " secret", "API_KEY=abc curl x", "echo my-CORP-TOKEN"];

        for cmd in blocked {
            let out = history
                .save(HistoryItem::from_command_line(cmd))
                .expect("save blocked");
            assert_eq!(out.id, None, "should not save {cmd:?}");
        }

        let kept = history
            .save(HistoryItem::from_command_line("echo hello"))
            .expect("save allowed");
        assert!(kept.id.is_some());
        assert_eq!(saved_commands(&history), vec!["echo hello"]);
    }

    #[test]
    fn persists_multiline_history_privately_across_sessions() {
        let dir = TempDir::new("persist");
        let path = dir.0.join("nested").join("history");

        {
            let mut h1 = FilteredHistory::with_file(
                path.clone(),
                DEFAULT_CAPACITY,
                PrivacyFilter::default(),
            )
            .expect("open h1");

            h1.save(HistoryItem::from_command_line("echo café"))
                .expect("save 1");
            h1.save(HistoryItem::from_command_line(" secret"))
                .expect("save secret");
            h1.save(HistoryItem::from_command_line("echo 'line 1\nline 2'"))
                .expect("save multiline");
            h1.sync().expect("sync");
        }

        let h2 =
            FilteredHistory::with_file(path.clone(), DEFAULT_CAPACITY, PrivacyFilter::default())
                .expect("open h2");

        assert_eq!(
            saved_commands(&h2),
            vec!["echo café", "echo 'line 1\nline 2'"]
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }
}
