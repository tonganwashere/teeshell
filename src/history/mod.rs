use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use reedline::{
    CommandLineSearch, FileBackedHistory, History, HistoryItem, HistoryItemId, HistorySessionId,
    Result, SearchQuery,
};

pub const DEFAULT_CAPACITY: usize = 10_000;

const SECRET_KEYWORDS: &[&str] = &[
    "PASSWORD",
    "PASSWD",
    "SECRET",
    "TOKEN",
    "API_KEY",
    "APIKEY",
    "PRIVATE_KEY",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyFilter {
    pub ignore_leading_space: bool,
    pub filter_secrets: bool,
    pub extra_patterns: Vec<String>,
}

impl Default for PrivacyFilter {
    fn default() -> PrivacyFilter {
        PrivacyFilter {
            ignore_leading_space: true,
            filter_secrets: true,
            extra_patterns: Vec::new(),
        }
    }
}

impl PrivacyFilter {
    pub fn should_ignore(&self, cmd: &str) -> bool {
        if cmd.trim().is_empty() {
            return true;
        }

        if self.ignore_leading_space && cmd.starts_with(char::is_whitespace) {
            return true;
        }

        if self.filter_secrets && looks_like_secret(cmd) {
            return true;
        }

        if !self.extra_patterns.is_empty() {
            let lower = cmd.to_lowercase();

            for pattern in &self.extra_patterns {
                if !pattern.is_empty() && lower.contains(&pattern.to_lowercase()) {
                    return true;
                }
            }
        }

        false
    }
}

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
        Ok(self.search(query)?.len() as i64)
    }

    fn search(&self, mut query: SearchQuery) -> Result<Vec<HistoryItem>> {
        let needle = match &query.filter.command_line {
            Some(CommandLineSearch::Substring(needle)) => needle.to_lowercase(),
            _ => return self.inner.search(query),
        };

        query.filter.command_line = None;
        let limit = query.limit.take();
        let mut items: Vec<HistoryItem> = self
            .inner
            .search(query)?
            .into_iter()
            .filter(|item| item.command_line.to_lowercase().contains(&needle))
            .collect();

        if let Some(limit) = limit {
            items.truncate(limit.max(0) as usize);
        }

        Ok(items)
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

fn looks_like_secret(cmd: &str) -> bool {
    let upper = cmd.to_ascii_uppercase();

    if upper.contains("AUTHORIZATION:") || upper.contains("BEARER ") {
        return true;
    }

    let tokens: Vec<&str> = cmd.split_whitespace().collect();

    for (idx, token) in tokens.iter().enumerate() {
        if let Some((lhs, rhs)) = token.split_once('=')
            && !rhs.is_empty()
            && has_secret_keyword(lhs)
        {
            return true;
        }

        if (*token == "set" || *token == "export") && assigns_secret_var(&tokens[idx + 1..]) {
            return true;
        }
    }

    false
}

fn assigns_secret_var(rest: &[&str]) -> bool {
    let mut iter = rest.iter().copied().skip_while(|t| t.starts_with('-'));

    let Some(name) = iter.next() else {
        return false;
    };

    let has_value = iter.next().is_some();
    has_value && has_secret_keyword(name)
}

fn has_secret_keyword(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();

    for keyword in SECRET_KEYWORDS {
        if upper.contains(keyword) {
            return true;
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use reedline::SearchDirection;

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let path =
                std::env::temp_dir().join(format!("teesh_hist_{}_{name}", std::process::id()));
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
    fn filters_spaces_secrets_and_extra_patterns() {
        let mut filter = PrivacyFilter::default();
        filter.extra_patterns.push(String::from("corp-key"));
        filter.extra_patterns.push(String::new());

        let ignored = [
            "",
            "   \t ",
            " ls -la",
            "\techo hi",
            "OPENAI_API_KEY=sk-123 curl x",
            "set DB_PASSWORD hunter2",
            "export -x GITHUB_TOKEN ghp_abc",
            "curl -H \"Authorization: Bearer xyz\"",
            "echo my-CORP-KEY-1",
        ];

        for cmd in ignored {
            assert!(filter.should_ignore(cmd), "should ignore: {cmd:?}");
        }

        let allowed = [
            "ls -la",
            "echo $API_KEY",
            "unset DB_PASSWORD",
            "rg SECRET src/",
            "git commit -m \"add token\"",
            "export API_KEY",
        ];

        for cmd in allowed {
            assert!(!filter.should_ignore(cmd), "should allow: {cmd:?}");
        }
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

        let found = history
            .search(SearchQuery::all_that_contain_rev(String::from("HELLO")))
            .expect("case-insensitive search");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].command_line, "echo hello");

        let miss = history
            .search(SearchQuery::last_with_prefix(String::from("git"), None))
            .expect("prefix search");
        assert!(miss.is_empty());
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
