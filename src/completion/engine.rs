use std::time::{Duration, Instant};

use crate::completion::commands::{CommandProvider, has_path_separator};
use crate::completion::context;
use crate::completion::paths::PathProvider;
use crate::completion::rank::{DEFAULT_LIMIT, RankedCandidate, Ranker};
use crate::completion::specs::SpecProvider;
use crate::completion::vars::VarProvider;
use crate::completion::{CompletionEnv, CompletionKind, CompletionProvider, TextSpan};
use crate::platform;
use crate::shell::ShellSnapshot;

const PATH_CACHE_TTL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionOutput {
    pub span: TextSpan,
    pub items: Vec<RankedCandidate>,
}

#[derive(Default)]
struct PathCache {
    path_var: Option<String>,
    commands: Vec<String>,
    loaded_at: Option<Instant>,
}

impl PathCache {
    fn commands_for(&mut self, path_var: Option<&str>) -> &[String] {
        let stale = self
            .loaded_at
            .is_none_or(|loaded| loaded.elapsed() >= PATH_CACHE_TTL);

        if stale || self.path_var.as_deref() != path_var {
            self.path_var = path_var.map(String::from);
            self.commands = platform::list_path_executables(path_var);
            self.loaded_at = Some(Instant::now());
        }

        &self.commands
    }
}

pub struct CompletionEngine {
    providers: Vec<Box<dyn CompletionProvider>>,
    ranker: Ranker,
    path_cache: PathCache,
}

impl Default for CompletionEngine {
    fn default() -> CompletionEngine {
        CompletionEngine::new()
    }
}

impl CompletionEngine {
    pub fn new() -> CompletionEngine {
        CompletionEngine::with_providers(vec![
            Box::new(CommandProvider),
            Box::new(PathProvider),
            Box::new(VarProvider),
            Box::new(SpecProvider),
        ])
    }

    pub fn with_providers(providers: Vec<Box<dyn CompletionProvider>>) -> CompletionEngine {
        CompletionEngine {
            providers,
            ranker: Ranker::new(),
            path_cache: PathCache::default(),
        }
    }

    pub fn complete(
        &mut self,
        line: &str,
        cursor: usize,
        snapshot: &ShellSnapshot,
    ) -> Option<CompletionOutput> {
        let ctx = context::analyze(line, cursor)?;

        let path_commands: &[String] =
            if ctx.kind == CompletionKind::Command && !has_path_separator(&ctx.prefix) {
                self.path_cache.commands_for(snapshot.path.as_deref())
            } else {
                &[]
            };

        let env = CompletionEnv {
            snapshot,
            path_commands,
        };
        let mut raw = Vec::new();

        for provider in &self.providers {
            raw.extend(provider.provide(&ctx, &env));
        }

        let items = self.ranker.rank(&ctx.prefix, raw, DEFAULT_LIMIT);

        Some(CompletionOutput {
            span: ctx.span,
            items,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::completion::{Candidate, CandidateKind, CompletionContext};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let path =
                std::env::temp_dir().join(format!("teesh_engine_{}_{name}", std::process::id()));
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

    fn create_exec(dir: &Path, name: &str) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let file = dir.join(name);
            fs::write(&file, "#!/bin/sh\n").expect("write exec");
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).expect("chmod");
        }

        #[cfg(windows)]
        {
            let file = dir.join(format!("{name}.cmd"));
            fs::write(&file, "@echo off\r\n").expect("write exec");
        }
    }

    #[test]
    fn completes_commands_paths_variables_and_specs_end_to_end() {
        let dir = TempDir::new("e2e");
        let bin1 = dir.0.join("bin1");
        let bin2 = dir.0.join("bin2");
        let sub = dir.0.join("projects");
        fs::create_dir_all(&bin1).expect("mkdir bin1");
        fs::create_dir_all(&bin2).expect("mkdir bin2");
        fs::create_dir_all(&sub).expect("mkdir sub");
        fs::write(dir.0.join("readme.md"), "hi").expect("write file");
        create_exec(&bin1, "alpha_cli");
        create_exec(&bin2, "beta_cli");

        let mut snap = ShellSnapshot {
            cwd: dir.0.clone(),
            path: Some(bin1.to_string_lossy().into_owned()),
            var_names: vec![String::from("HOME"), String::from("status")],
            ..ShellSnapshot::default()
        };

        let mut engine = CompletionEngine::new();

        let cmd = engine.complete("alp", 3, &snap).expect("cmd");
        assert_eq!(cmd.span, TextSpan::new(0, 3));
        assert_eq!(cmd.items[0].candidate.value, "alpha_cli");

        snap.path = Some(bin2.to_string_lossy().into_owned());
        let cmd2 = engine.complete("bet", 3, &snap).expect("cmd2");
        assert_eq!(cmd2.items[0].candidate.value, "beta_cli");

        let cd_out = engine.complete("cd pr", 5, &snap).expect("cd");
        assert_eq!(cd_out.items.len(), 1);
        assert_eq!(cd_out.items[0].candidate.value, "projects/");

        let var_out = engine.complete("echo ${HO", 9, &snap).expect("var");
        assert_eq!(var_out.span, TextSpan::new(7, 9));
        assert_eq!(var_out.items[0].candidate.value, "HOME}");

        let spec_out = engine.complete("git commit --am", 15, &snap).expect("spec");
        assert_eq!(spec_out.items[0].candidate.value, "--amend");
        assert!(spec_out.items[0].candidate.description.is_some());

        assert_eq!(engine.complete("echo hi # note", 14, &snap), None);
    }

    #[test]
    fn supports_custom_providers_via_trait() {
        struct StaticProvider;

        impl CompletionProvider for StaticProvider {
            fn provide(
                &self,
                _ctx: &CompletionContext,
                _env: &CompletionEnv<'_>,
            ) -> Vec<Candidate> {
                vec![Candidate {
                    value: String::from("custom_item"),
                    display: String::from("custom_item"),
                    description: Some(String::from("from fake provider")),
                    kind: CandidateKind::Command,
                    append_space: true,
                    priority: 50,
                }]
            }
        }

        let mut engine = CompletionEngine::with_providers(vec![Box::new(StaticProvider)]);
        let out = engine
            .complete("cst", 3, &ShellSnapshot::default())
            .expect("custom");

        assert_eq!(out.items.len(), 1);
        assert_eq!(out.items[0].candidate.value, "custom_item");
        assert_eq!(out.items[0].match_indices, vec![0, 2, 3]);
    }

    #[test]
    fn caps_large_directory_and_finds_fuzzy_match() {
        let dir = TempDir::new("large_dir");

        for i in 0..250 {
            let name = format!("entry_{i:04}.txt");
            fs::write(dir.0.join(name), "").expect("write entry");
        }

        fs::write(dir.0.join("special_target_file.txt"), "").expect("write target");

        let snap = ShellSnapshot {
            cwd: dir.0.clone(),
            ..ShellSnapshot::default()
        };
        let mut engine = CompletionEngine::new();

        let capped = engine.complete("cat ", 4, &snap).expect("capped");
        assert_eq!(capped.items.len(), DEFAULT_LIMIT);

        let fuzzy = engine.complete("cat stf", 7, &snap).expect("fuzzy");
        assert_eq!(fuzzy.items[0].candidate.value, "special_target_file.txt");
    }

    #[test]
    #[ignore]
    fn completes_ten_thousand_entries_within_budget() {
        let dir = TempDir::new("bench_10k");

        for i in 0..10_000 {
            let name = format!("file_{i:05}.txt");
            fs::write(dir.0.join(name), "").expect("write entry");
        }

        let snap = ShellSnapshot {
            cwd: dir.0.clone(),
            ..ShellSnapshot::default()
        };
        let mut engine = CompletionEngine::new();

        for _ in 0..5 {
            let _ = engine.complete("cat f999", 8, &snap);
        }

        let mut samples_us = Vec::with_capacity(30);

        for _ in 0..30 {
            let start = Instant::now();
            let out = engine.complete("cat f999", 8, &snap).expect("bench");
            samples_us.push(start.elapsed().as_micros());
            assert!(!out.items.is_empty());
        }

        samples_us.sort_unstable();
        let p50 = samples_us[samples_us.len() / 2];
        let p95 = samples_us[(samples_us.len() * 95) / 100];
        let p99 = samples_us[(samples_us.len() * 99) / 100];
        eprintln!(
            "10k completion latency: p50={:.2}ms p95={:.2}ms p99={:.2}ms",
            p50 as f64 / 1000.0,
            p95 as f64 / 1000.0,
            p99 as f64 / 1000.0,
        );
        assert!(p95 < 50_000, "p95 exceeded 50ms budget: {p95}us");
    }
}
