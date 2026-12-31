use std::cmp::Ordering;
use std::collections::HashMap;

use nucleo_matcher::chars::graphemes;
use nucleo_matcher::pattern::{Atom, AtomKind, CaseMatching, Normalization};
use nucleo_matcher::{Config, Matcher, Utf32Str};

use crate::completion::Candidate;

pub const DEFAULT_LIMIT: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankedCandidate {
    pub candidate: Candidate,
    pub match_indices: Vec<usize>,
}

pub struct Ranker {
    matcher: Matcher,
    utf32_buf: Vec<char>,
    idx_buf: Vec<u32>,
}

impl Default for Ranker {
    fn default() -> Ranker {
        Ranker::new()
    }
}

impl Ranker {
    pub fn new() -> Ranker {
        let mut config = Config::DEFAULT.match_paths();
        config.prefer_prefix = true;

        Ranker {
            matcher: Matcher::new(config),
            utf32_buf: Vec::new(),
            idx_buf: Vec::new(),
        }
    }

    pub fn rank(
        &mut self,
        query: &str,
        candidates: Vec<Candidate>,
        limit: usize,
    ) -> Vec<RankedCandidate> {
        if limit == 0 || candidates.is_empty() {
            return Vec::new();
        }

        let mut unique = dedup_candidates(candidates);

        if query.is_empty() {
            unique.sort_by(|a, b| {
                b.priority
                    .cmp(&a.priority)
                    .then_with(|| a.display.cmp(&b.display))
            });
            unique.truncate(limit);

            return unique
                .into_iter()
                .map(|candidate| RankedCandidate {
                    candidate,
                    match_indices: Vec::new(),
                })
                .collect();
        }

        let atom = Atom::new(
            query,
            CaseMatching::Smart,
            Normalization::Smart,
            AtomKind::Fuzzy,
            false,
        );
        let ignore_case = !query.chars().any(char::is_uppercase);

        let mut scored: Vec<(u8, u16, Candidate)> = Vec::new();

        for candidate in unique {
            let haystack = utf32_graphemes(&candidate.display, &mut self.utf32_buf);

            if let Some(score) = atom.score(haystack, &mut self.matcher) {
                let tier = prefix_tier(&candidate.display, query, ignore_case);
                scored.push((tier, score, candidate));
            }
        }

        scored.sort_by(compare_scored);
        scored.truncate(limit);

        let mut ranked = Vec::with_capacity(scored.len());

        for (_, _, candidate) in scored {
            self.idx_buf.clear();
            let haystack = utf32_graphemes(&candidate.display, &mut self.utf32_buf);
            let _ = atom.indices(haystack, &mut self.matcher, &mut self.idx_buf);
            let match_indices = self.idx_buf.iter().map(|&idx| idx as usize).collect();

            ranked.push(RankedCandidate {
                candidate,
                match_indices,
            });
        }

        ranked
    }
}

fn dedup_candidates(candidates: Vec<Candidate>) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::with_capacity(candidates.len());
    let mut seen: HashMap<String, usize> = HashMap::with_capacity(candidates.len());

    for candidate in candidates {
        if let Some(&idx) = seen.get(&candidate.value) {
            let better = candidate.priority > out[idx].priority
                || (candidate.priority == out[idx].priority
                    && out[idx].description.is_none()
                    && candidate.description.is_some());

            if better {
                out[idx] = candidate;
            }
        } else {
            seen.insert(candidate.value.clone(), out.len());
            out.push(candidate);
        }
    }

    out
}

fn compare_scored(a: &(u8, u16, Candidate), b: &(u8, u16, Candidate)) -> Ordering {
    b.0.cmp(&a.0)
        .then_with(|| b.1.cmp(&a.1))
        .then_with(|| b.2.priority.cmp(&a.2.priority))
        .then_with(|| a.2.display.len().cmp(&b.2.display.len()))
        .then_with(|| a.2.display.cmp(&b.2.display))
}

fn prefix_tier(display: &str, query: &str, ignore_case: bool) -> u8 {
    if display == query {
        return 3;
    }

    if display.starts_with(query) {
        return 2;
    }

    if !ignore_case {
        return 0;
    }

    if display.is_ascii() && query.is_ascii() {
        if display.eq_ignore_ascii_case(query) {
            return 3;
        }

        if display
            .get(..query.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(query))
        {
            return 2;
        }

        return 0;
    }

    let lower_display = display.to_lowercase();
    let lower_query = query.to_lowercase();

    if lower_display == lower_query {
        3
    } else if lower_display.starts_with(&lower_query) {
        2
    } else {
        0
    }
}

fn utf32_graphemes<'a>(text: &'a str, buf: &'a mut Vec<char>) -> Utf32Str<'a> {
    if text.is_ascii() {
        return Utf32Str::Ascii(text.as_bytes());
    }

    buf.clear();
    buf.extend(graphemes(text));
    Utf32Str::Unicode(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::completion::CandidateKind;

    fn cand(name: &str, kind: CandidateKind, priority: u8) -> Candidate {
        Candidate {
            value: String::from(name),
            display: String::from(name),
            description: None,
            kind,
            append_space: true,
            priority,
        }
    }

    #[test]
    fn ranks_exact_prefix_fuzzy_and_priority_with_match_indices() {
        let mut ranker = Ranker::new();
        let items = vec![
            cand("cargo-doc", CandidateKind::Command, 70),
            cand("cdrom", CandidateKind::Command, 70),
            cand("gcd", CandidateKind::Command, 70),
            cand("cd", CandidateKind::Builtin, 90),
            cand("git", CandidateKind::Command, 70),
        ];

        let ranked = ranker.rank("cd", items, DEFAULT_LIMIT);
        let names: Vec<&str> = ranked
            .iter()
            .map(|r| r.candidate.display.as_str())
            .collect();
        assert_eq!(names, vec!["cd", "cdrom", "cargo-doc", "gcd"]);
        assert_eq!(ranked[0].match_indices, vec![0, 1]);
        assert_eq!(ranked[2].match_indices, vec![0, 6]);
        assert_eq!(ranked[3].match_indices, vec![1, 2]);

        let tie_items = vec![
            cand("stage.txt", CandidateKind::File, 50),
            cand("status", CandidateKind::Subcommand, 85),
        ];
        let tied = ranker.rank("st", tie_items, DEFAULT_LIMIT);
        assert_eq!(tied[0].candidate.display, "status");
        assert_eq!(tied[1].candidate.display, "stage.txt");
    }

    #[test]
    fn uses_smart_case_unicode_dedup_and_caps_results() {
        let mut ranker = Ranker::new();

        let case_items = vec![
            cand("HOME", CandidateKind::Variable, 85),
            cand("home_dir", CandidateKind::Variable, 85),
        ];
        let lower = ranker.rank("ho", case_items.clone(), DEFAULT_LIMIT);
        assert_eq!(lower.len(), 2);

        let upper = ranker.rank("HO", case_items, DEFAULT_LIMIT);
        assert_eq!(upper.len(), 1);
        assert_eq!(upper[0].candidate.display, "HOME");

        let unicode = ranker.rank(
            "cafe",
            vec![cand("café.txt", CandidateKind::File, 50)],
            DEFAULT_LIMIT,
        );
        assert_eq!(unicode.len(), 1);
        assert_eq!(unicode[0].match_indices, vec![0, 1, 2, 3]);

        let decomposed = ranker.rank(
            "cafe.t",
            vec![cand("cafe\u{0301}.txt", CandidateKind::File, 50)],
            DEFAULT_LIMIT,
        );
        assert_eq!(decomposed.len(), 1);
        assert_eq!(decomposed[0].match_indices, vec![0, 1, 2, 3, 4, 5]);

        let decomposed_exact = ranker.rank(
            "cafe\u{0301}.t",
            vec![cand("cafe\u{0301}.txt", CandidateKind::File, 50)],
            DEFAULT_LIMIT,
        );
        assert_eq!(decomposed_exact.len(), 1);
        assert_eq!(decomposed_exact[0].match_indices, vec![0, 1, 2, 3, 4, 5]);

        let emoji = ranker.rank(
            "ok",
            vec![cand("👍🏽_ok.txt", CandidateKind::File, 50)],
            DEFAULT_LIMIT,
        );
        assert_eq!(emoji.len(), 1);
        assert_eq!(emoji[0].match_indices, vec![2, 3]);

        let dupes = vec![
            cand("status", CandidateKind::File, 50),
            cand("status", CandidateKind::Subcommand, 85),
            cand("stash", CandidateKind::Subcommand, 85),
        ];
        let empty_q = ranker.rank("", dupes, 1);
        assert_eq!(empty_q.len(), 1);
        assert_eq!(empty_q[0].candidate.display, "stash");
        assert_eq!(empty_q[0].candidate.kind, CandidateKind::Subcommand);
        assert!(empty_q[0].match_indices.is_empty());
    }
}
