use std::fs::{self, DirEntry};
use std::path::{Path, PathBuf, is_separator};

use crate::completion::commands::has_path_separator;
use crate::completion::vars::is_var_name_arg;
use crate::completion::{
    Candidate, CandidateKind, CompletionContext, CompletionEnv, CompletionKind, CompletionProvider,
    QuoteState,
};
use crate::platform::ExecutableMatcher;

const EXEC_FILE_PRIORITY: u8 = 75;
const DIR_PRIORITY: u8 = 60;
const FILE_PRIORITY: u8 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathFilter {
    All,
    DirsOnly,
    ExecutablesAndDirs,
}

pub struct PathProvider;

impl CompletionProvider for PathProvider {
    fn provide(&self, ctx: &CompletionContext, env: &CompletionEnv<'_>) -> Vec<Candidate> {
        let Some(filter) = select_filter(ctx) else {
            return Vec::new();
        };

        if ctx.quote == QuoteState::None
            && ctx.prefix == "~"
            && let Some(home) = env.snapshot.home.as_deref()
        {
            let expanded = format!("{}/", home.trim_end_matches(is_separator));

            return vec![Candidate {
                value: escape_for_quote(&expanded, QuoteState::None),
                display: String::from("~/"),
                description: None,
                kind: CandidateKind::Directory,
                append_space: false,
                priority: DIR_PRIORITY,
            }];
        }

        let Some(parts) = split_path_prefix(
            &ctx.prefix,
            &env.snapshot.cwd,
            env.snapshot.home.as_deref(),
            ctx.quote,
        ) else {
            return Vec::new();
        };

        let Ok(entries) = fs::read_dir(&parts.search_dir) else {
            return Vec::new();
        };

        let show_hidden = parts.name_prefix.starts_with('.');
        let exec_matcher = (filter == PathFilter::ExecutablesAndDirs).then(ExecutableMatcher::new);
        let mut out = Vec::new();

        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };

            if !show_hidden && name.starts_with('.') {
                continue;
            }

            let is_dir = entry_is_dir(&entry);

            let (kind, priority) = if is_dir {
                (CandidateKind::Directory, DIR_PRIORITY)
            } else {
                match filter {
                    PathFilter::DirsOnly => continue,
                    PathFilter::ExecutablesAndDirs => {
                        let is_exec = exec_matcher
                            .as_ref()
                            .is_some_and(|m| m.is_executable(&entry.path()));

                        if !is_exec {
                            continue;
                        }

                        (CandidateKind::Command, EXEC_FILE_PRIORITY)
                    }
                    PathFilter::All => (CandidateKind::File, FILE_PRIORITY),
                }
            };

            let mut display = format!("{}{name}", parts.display_prefix);
            let mut raw_value = format!("{}{name}", parts.value_prefix);

            if is_dir {
                display.push('/');
                raw_value.push('/');
            }

            let value = escape_for_quote(&raw_value, ctx.quote);
            let append_space = !is_dir && ctx.quote == QuoteState::None;

            out.push(Candidate {
                value,
                display,
                description: None,
                kind,
                append_space,
                priority,
            });
        }

        out
    }
}

fn select_filter(ctx: &CompletionContext) -> Option<PathFilter> {
    match &ctx.kind {
        CompletionKind::Variable { .. } => None,
        CompletionKind::RedirectPath => Some(PathFilter::All),
        CompletionKind::Command => {
            has_path_separator(&ctx.prefix).then_some(PathFilter::ExecutablesAndDirs)
        }
        CompletionKind::Argument {
            command,
            args_before,
        } => {
            if is_var_name_arg(command, args_before) {
                return None;
            }

            if ctx.prefix.starts_with('-') && !has_path_separator(&ctx.prefix) {
                return None;
            }

            if command == "cd" {
                Some(PathFilter::DirsOnly)
            } else {
                Some(PathFilter::All)
            }
        }
    }
}

struct PathParts<'a> {
    display_prefix: &'a str,
    value_prefix: String,
    search_dir: PathBuf,
    name_prefix: &'a str,
}

fn split_path_prefix<'a>(
    prefix: &'a str,
    cwd: &Path,
    home: Option<&str>,
    quote: QuoteState,
) -> Option<PathParts<'a>> {
    let (display_prefix, name_prefix) = match prefix.rfind(is_separator) {
        Some(idx) => {
            let split = idx + 1;
            (&prefix[..split], &prefix[split..])
        }
        None => ("", prefix),
    };

    let (search_dir, value_prefix) = if display_prefix.is_empty() {
        (cwd.to_path_buf(), String::new())
    } else if quote == QuoteState::None
        && let Some(rest) = display_prefix
            .strip_prefix('~')
            .and_then(|after| after.strip_prefix(is_separator))
    {
        let home = home?;
        let base = home.trim_end_matches(is_separator);
        let rest = rest.trim_start_matches(is_separator);
        let search_dir = if rest.is_empty() {
            PathBuf::from(home)
        } else {
            PathBuf::from(home).join(rest)
        };
        (search_dir, format!("{base}/{rest}"))
    } else {
        (cwd.join(display_prefix), String::from(display_prefix))
    };

    Some(PathParts {
        display_prefix,
        value_prefix,
        search_dir,
        name_prefix,
    })
}

fn entry_is_dir(entry: &DirEntry) -> bool {
    let Ok(ft) = entry.file_type() else {
        return false;
    };

    if ft.is_dir() {
        return true;
    }

    if ft.is_symlink() {
        return fs::metadata(entry.path()).is_ok_and(|meta| meta.is_dir());
    }

    false
}

fn escape_for_quote(text: &str, quote: QuoteState) -> String {
    let mut out = String::with_capacity(text.len());

    match quote {
        QuoteState::None => {
            for ch in text.chars() {
                if needs_unquoted_escape(ch) {
                    out.push('\\');
                }

                out.push(ch);
            }
        }
        QuoteState::Single => {
            for ch in text.chars() {
                if ch == '\'' || ch == '\\' {
                    out.push('\\');
                }

                out.push(ch);
            }
        }
        QuoteState::Double => {
            for ch in text.chars() {
                if matches!(ch, '"' | '$' | '\\') {
                    out.push('\\');
                }

                out.push(ch);
            }
        }
    }

    out
}

fn needs_unquoted_escape(ch: char) -> bool {
    matches!(
        ch,
        ' ' | '\t'
            | '\n'
            | '\r'
            | '\\'
            | '\''
            | '"'
            | '$'
            | '|'
            | '&'
            | ';'
            | '<'
            | '>'
            | '#'
            | '('
            | ')'
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::completion::context::analyze;
    use crate::shell::ShellSnapshot;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let path =
                std::env::temp_dir().join(format!("teesh_paths_{}_{name}", std::process::id()));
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

    fn create_exec(dir: &Path, name: &str) -> String {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let file = dir.join(name);
            fs::write(&file, "#!/bin/sh\n").expect("write exec");
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).expect("chmod");
            String::from(name)
        }

        #[cfg(windows)]
        {
            let full = format!("{name}.cmd");
            let file = dir.join(&full);
            fs::write(&file, "@echo off\r\n").expect("write exec");
            full
        }
    }

    fn run(line: &str, cwd: &Path, home: Option<&Path>) -> Vec<Candidate> {
        let ctx = analyze(line, line.len()).expect("context");
        let snap = ShellSnapshot {
            cwd: cwd.to_path_buf(),
            path: None,
            home: home.map(|p| p.to_string_lossy().into_owned()),
            var_names: Vec::new(),
        };
        let env = CompletionEnv {
            snapshot: &snap,
            path_commands: &[],
        };

        let mut items = PathProvider.provide(&ctx, &env);
        items.sort_by(|a, b| a.display.cmp(&b.display));
        items
    }

    #[test]
    fn completes_files_dirs_hidden_and_cd_dirs_only() {
        let dir = TempDir::new("basic");
        fs::create_dir_all(dir.0.join("src")).expect("mkdir src");
        fs::create_dir_all(dir.0.join(".git")).expect("mkdir .git");
        fs::write(dir.0.join("notes.txt"), "hi").expect("write file");
        fs::write(dir.0.join(".env"), "x=1").expect("write hidden");

        let all = run("cat ", &dir.0, None);
        let names: Vec<&str> = all.iter().map(|c| c.display.as_str()).collect();
        assert_eq!(names, vec!["notes.txt", "src/"]);
        assert!(all[0].append_space);
        assert!(!all[1].append_space);

        let hidden = run("cat .", &dir.0, None);
        let hidden_names: Vec<&str> = hidden.iter().map(|c| c.display.as_str()).collect();
        assert_eq!(hidden_names, vec![".env", ".git/", "notes.txt", "src/"]);

        let cd_items = run("cd ", &dir.0, None);
        let cd_names: Vec<&str> = cd_items.iter().map(|c| c.display.as_str()).collect();
        assert_eq!(cd_names, vec!["src/"]);
        assert_eq!(cd_items[0].kind, CandidateKind::Directory);

        let redir = run("echo hi > ", &dir.0, None);
        let redir_names: Vec<&str> = redir.iter().map(|c| c.display.as_str()).collect();
        assert_eq!(redir_names, vec!["notes.txt", "src/"]);
    }

    #[test]
    fn completes_path_prefixed_executables_tilde_and_skips_flags_and_var_names() {
        let dir = TempDir::new("exec_tilde");
        let work = dir.0.join("work");
        let home = dir.0.join("home");
        fs::create_dir_all(home.join("docs")).expect("mkdir docs");
        fs::create_dir_all(work.join("sub")).expect("mkdir sub");
        fs::write(work.join("plain.txt"), "hi").expect("write plain");
        let exec_name = create_exec(&work, "run_me");

        let execs = run("./", &work, Some(&home));
        let exec_displays: Vec<String> = execs.iter().map(|c| c.display.clone()).collect();
        assert_eq!(
            exec_displays,
            vec![format!("./{exec_name}"), String::from("./sub/")]
        );

        let tilde_root = run("cd ~", &work, Some(&home));
        assert_eq!(tilde_root.len(), 1);
        assert_eq!(tilde_root[0].display, "~/");
        assert_eq!(
            tilde_root[0].value,
            escape_for_quote(&format!("{}/", home.display()), QuoteState::None)
        );

        let tilde_sub = run("cd ~/", &work, Some(&home));
        assert_eq!(tilde_sub.len(), 1);
        assert_eq!(tilde_sub[0].display, "~/docs/");
        assert_eq!(
            tilde_sub[0].value,
            escape_for_quote(&format!("{}/docs/", home.display()), QuoteState::None)
        );

        let tilde_double = run("cd ~//", &work, Some(&home));
        assert_eq!(tilde_double.len(), 1);
        assert_eq!(tilde_double[0].display, "~//docs/");
        assert_eq!(
            tilde_double[0].value,
            escape_for_quote(&format!("{}/docs/", home.display()), QuoteState::None)
        );

        #[cfg(unix)]
        {
            fs::create_dir_all(work.join(r"~\").join("lit")).expect("mkdir literal tilde");
            let literal = run(r"cd ~\\/", &work, Some(&home));
            assert_eq!(literal.len(), 1);
            assert_eq!(literal[0].display, r"~\/lit/");
        }

        assert!(run("git --am", &work, Some(&home)).is_empty());
        assert!(run("set PA", &work, Some(&home)).is_empty());
        assert!(run("echo $HO", &work, Some(&home)).is_empty());
        assert!(run("ca", &work, Some(&home)).is_empty());
    }

    #[test]
    fn escapes_special_characters_per_quote_state() {
        let dir = TempDir::new("escape");
        fs::write(dir.0.join("my file.txt"), "hi").expect("write space file");

        let unquoted = run("cat my", &dir.0, None);
        assert_eq!(unquoted[0].display, "my file.txt");
        assert_eq!(unquoted[0].value, r"my\ file.txt");
        assert!(unquoted[0].append_space);

        let double_quoted = run(r#"cat "my"#, &dir.0, None);
        assert_eq!(double_quoted[0].display, "my file.txt");
        assert_eq!(double_quoted[0].value, "my file.txt");
        assert!(!double_quoted[0].append_space);

        assert_eq!(
            escape_for_quote(r#"a b'c"d$e\f|g#h(i)"#, QuoteState::None),
            r#"a\ b\'c\"d\$e\\f\|g\#h\(i\)"#
        );
        assert_eq!(
            escape_for_quote(r#"a b'c"d$e\f"#, QuoteState::Single),
            r#"a b\'c"d$e\\f"#
        );
        assert_eq!(
            escape_for_quote(r#"a b'c"d$e\f"#, QuoteState::Double),
            r#"a b'c\"d\$e\\f"#
        );
    }
}
