pub mod file;
pub mod reedline_store;

use std::collections::HashSet;
use std::io;
use std::time::{SystemTime, UNIX_EPOCH};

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
pub struct HistoryEntry {
    pub timestamp: u64,
    pub command: String,
}

pub trait HistoryStore {
    fn load(&self) -> io::Result<Vec<HistoryEntry>>;
    fn append(&mut self, entry: &HistoryEntry) -> io::Result<()>;
}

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

#[derive(Debug, Default)]
pub struct History {
    entries: Vec<HistoryEntry>,
    filter: PrivacyFilter,
    nav_index: Option<usize>,
    draft: String,
}

impl History {
    pub fn new(filter: PrivacyFilter) -> History {
        History {
            entries: Vec::new(),
            filter,
            nav_index: None,
            draft: String::new(),
        }
    }

    pub fn from_entries(raw: Vec<HistoryEntry>, filter: PrivacyFilter) -> History {
        let mut seen = HashSet::new();
        let mut deduped = Vec::new();

        for entry in raw.into_iter().rev() {
            if seen.insert(entry.command.clone()) {
                deduped.push(entry);
            }
        }

        deduped.reverse();

        History {
            entries: deduped,
            filter,
            nav_index: None,
            draft: String::new(),
        }
    }

    pub fn load_from(store: &dyn HistoryStore, filter: PrivacyFilter) -> io::Result<History> {
        let entries = store.load()?;
        Ok(History::from_entries(entries, filter))
    }

    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn push(&mut self, command: &str, timestamp: u64) -> Option<HistoryEntry> {
        self.reset_nav();

        if self.filter.should_ignore(command) {
            return None;
        }

        if self.entries.last().is_some_and(|e| e.command == command) {
            return None;
        }

        if let Some(pos) = self.entries.iter().rposition(|e| e.command == command) {
            self.entries.remove(pos);
        }

        let entry = HistoryEntry {
            timestamp,
            command: String::from(command),
        };
        self.entries.push(entry.clone());
        Some(entry)
    }

    pub fn record(
        &mut self,
        command: &str,
        store: Option<&mut dyn HistoryStore>,
    ) -> io::Result<bool> {
        let Some(entry) = self.push(command, now_unix_secs()) else {
            return Ok(false);
        };

        if let Some(store) = store {
            store.append(&entry)?;
        }

        Ok(true)
    }

    pub fn older(&mut self, current: &str) -> Option<&str> {
        if self.entries.is_empty() {
            return None;
        }

        let next_idx = match self.nav_index {
            None => {
                self.draft.clear();
                self.draft.push_str(current);
                self.entries.len() - 1
            }
            Some(0) => return None,
            Some(idx) => idx - 1,
        };

        self.nav_index = Some(next_idx);
        Some(&self.entries[next_idx].command)
    }

    pub fn newer(&mut self) -> Option<&str> {
        let idx = self.nav_index?;

        if idx + 1 < self.entries.len() {
            self.nav_index = Some(idx + 1);
            return Some(&self.entries[idx + 1].command);
        }

        self.nav_index = None;
        Some(&self.draft)
    }

    pub fn reset_nav(&mut self) {
        self.nav_index = None;
        self.draft.clear();
    }

    pub fn search_back(&self, query: &str, skip: usize) -> Option<&str> {
        let needle = query.to_lowercase();
        let mut matched = 0;

        for entry in self.entries.iter().rev() {
            if needle.is_empty() || entry.command.to_lowercase().contains(&needle) {
                if matched == skip {
                    return Some(&entry.command);
                }

                matched += 1;
            }
        }

        None
    }
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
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
    use super::*;

    struct FakeStore {
        entries: Vec<HistoryEntry>,
    }

    impl HistoryStore for FakeStore {
        fn load(&self) -> io::Result<Vec<HistoryEntry>> {
            Ok(self.entries.clone())
        }

        fn append(&mut self, entry: &HistoryEntry) -> io::Result<()> {
            self.entries.push(entry.clone());
            Ok(())
        }
    }

    fn entry(ts: u64, cmd: &str) -> HistoryEntry {
        HistoryEntry {
            timestamp: ts,
            command: String::from(cmd),
        }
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
    fn deduplicates_to_most_recent_and_syncs_store() {
        let mut store = FakeStore {
            entries: vec![entry(1, "ls"), entry(2, "pwd"), entry(3, "ls")],
        };

        let mut history = History::load_from(&store, PrivacyFilter::default()).expect("load");
        assert_eq!(history.entries(), &[entry(2, "pwd"), entry(3, "ls")]);

        assert!(!history.record("ls", Some(&mut store)).expect("dup"));
        assert!(!history.record(" secret", Some(&mut store)).expect("space"));
        assert!(history.record("pwd", Some(&mut store)).expect("new"));

        assert_eq!(history.len(), 2);
        assert_eq!(history.entries()[0].command, "ls");
        assert_eq!(history.entries()[1].command, "pwd");
        assert_eq!(store.entries.len(), 4);
    }

    #[test]
    fn navigates_history_preserving_draft_and_searches_backwards() {
        let mut history = History::from_entries(
            vec![
                entry(1, "git status"),
                entry(2, "cargo test"),
                entry(3, "git diff"),
            ],
            PrivacyFilter::default(),
        );

        assert_eq!(history.newer(), None);
        assert_eq!(history.older("echo draft"), Some("git diff"));
        assert_eq!(history.older("ignored"), Some("cargo test"));
        assert_eq!(history.older("ignored"), Some("git status"));
        assert_eq!(history.older("ignored"), None);

        assert_eq!(history.newer(), Some("cargo test"));
        assert_eq!(history.newer(), Some("git diff"));
        assert_eq!(history.newer(), Some("echo draft"));
        assert_eq!(history.newer(), None);

        assert_eq!(history.search_back("GIT", 0), Some("git diff"));
        assert_eq!(history.search_back("GIT", 1), Some("git status"));
        assert_eq!(history.search_back("GIT", 2), None);
        assert_eq!(history.search_back("", 0), Some("git diff"));
    }
}
