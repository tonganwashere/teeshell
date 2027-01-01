use crate::completion::{
    Candidate, CandidateKind, CompletionContext, CompletionEnv, CompletionKind, CompletionProvider,
    QuoteState,
};

const SUBCOMMAND_PRIORITY: u8 = 85;
const FLAG_PRIORITY: u8 = 80;

struct FlagSpec {
    name: &'static str,
    description: &'static str,
}

struct SubcommandSpec {
    name: &'static str,
    description: &'static str,
    flags: &'static [FlagSpec],
}

struct CommandSpec {
    command: &'static str,
    flags: &'static [FlagSpec],
    subcommands: &'static [SubcommandSpec],
}

const fn flag(name: &'static str, description: &'static str) -> FlagSpec {
    FlagSpec { name, description }
}

const fn sub(
    name: &'static str,
    description: &'static str,
    flags: &'static [FlagSpec],
) -> SubcommandSpec {
    SubcommandSpec {
        name,
        description,
        flags,
    }
}

const SPECS: &[CommandSpec] = &[
    CommandSpec {
        command: "set",
        flags: &[
            flag("-l", "set variable in local scope"),
            flag("-g", "set variable in global scope"),
            flag("-x", "export variable to child processes"),
        ],
        subcommands: &[],
    },
    CommandSpec {
        command: "test",
        flags: &[
            flag("-e", "path exists"),
            flag("-f", "path is a regular file"),
            flag("-d", "path is a directory"),
            flag("-L", "path is a symbolic link"),
            flag("-s", "file is non-empty"),
            flag("-n", "string is non-empty"),
            flag("-z", "string is empty"),
        ],
        subcommands: &[],
    },
    CommandSpec {
        command: "teesh",
        flags: &[
            flag("-c", "run a command string and exit"),
            flag("--no-config", "start without loading config.toml"),
        ],
        subcommands: &[],
    },
    CommandSpec {
        command: "git",
        flags: &[
            flag("-C", "run as if started in another directory"),
            flag("--help", "show git help"),
            flag("--version", "show git version"),
        ],
        subcommands: &[
            sub(
                "status",
                "show working tree status",
                &[
                    flag("-s", "short format output"),
                    flag("--short", "short format output"),
                    flag("--branch", "show branch info"),
                ],
            ),
            sub(
                "add",
                "stage file contents to the index",
                &[
                    flag("-A", "stage all changes"),
                    flag("--all", "stage all changes"),
                    flag("-p", "interactively stage hunks"),
                    flag("--patch", "interactively stage hunks"),
                ],
            ),
            sub(
                "commit",
                "record changes to the repository",
                &[
                    flag("-m", "commit message"),
                    flag("--amend", "amend the previous commit"),
                    flag("--no-edit", "keep the existing commit message"),
                    flag("-a", "stage modified and deleted files"),
                ],
            ),
            sub(
                "diff",
                "show changes between commits or working tree",
                &[
                    flag("--staged", "show staged changes"),
                    flag("--cached", "show staged changes"),
                    flag("--stat", "show diffstat summary"),
                    flag("--name-only", "show only changed file names"),
                ],
            ),
            sub(
                "log",
                "show commit logs",
                &[
                    flag("--oneline", "one commit per line"),
                    flag("--graph", "draw commit graph"),
                    flag("--stat", "show changed files per commit"),
                    flag("-n", "limit number of commits"),
                ],
            ),
            sub(
                "branch",
                "list, create, or delete branches",
                &[
                    flag("-a", "list local and remote branches"),
                    flag("-d", "delete a merged branch"),
                    flag("-D", "force-delete a branch"),
                    flag("-m", "rename a branch"),
                ],
            ),
            sub(
                "switch",
                "switch branches",
                &[
                    flag("-c", "create and switch to a new branch"),
                    flag("--create", "create and switch to a new branch"),
                ],
            ),
            sub(
                "checkout",
                "switch branches or restore files",
                &[flag("-b", "create and check out a new branch")],
            ),
            sub(
                "restore",
                "restore working tree files",
                &[flag("--staged", "unstage files from the index")],
            ),
            sub(
                "pull",
                "fetch and integrate remote changes",
                &[
                    flag("--rebase", "rebase current branch on top"),
                    flag("--ff-only", "refuse non-fast-forward merges"),
                ],
            ),
            sub(
                "push",
                "update remote refs",
                &[
                    flag("-u", "set upstream tracking branch"),
                    flag("--set-upstream", "set upstream tracking branch"),
                    flag("--force-with-lease", "force push safely"),
                    flag("--tags", "push all tags"),
                ],
            ),
            sub(
                "fetch",
                "download objects and refs from a remote",
                &[
                    flag("--all", "fetch all remotes"),
                    flag("--prune", "remove deleted remote branches"),
                ],
            ),
            sub(
                "stash",
                "stash changes in a dirty working directory",
                &[flag("-u", "include untracked files")],
            ),
            sub(
                "reset",
                "reset current HEAD to a state",
                &[
                    flag("--soft", "keep index and working tree"),
                    flag("--mixed", "reset index, keep working tree"),
                    flag("--hard", "discard index and working tree changes"),
                ],
            ),
            sub(
                "rebase",
                "reapply commits on top of another base",
                &[
                    flag("-i", "interactive rebase"),
                    flag("--continue", "continue after resolving conflicts"),
                    flag("--abort", "abort rebase and restore original branch"),
                ],
            ),
            sub(
                "merge",
                "join development histories",
                &[flag("--abort", "abort merge")],
            ),
            sub(
                "clone",
                "clone a repository",
                &[flag("--depth", "create a shallow clone")],
            ),
            sub("init", "create an empty Git repository", &[]),
        ],
    },
    CommandSpec {
        command: "cargo",
        flags: &[
            flag("--help", "show cargo help"),
            flag("--version", "show cargo version"),
        ],
        subcommands: &[
            sub(
                "build",
                "compile the current package",
                &[
                    flag("--release", "build with optimizations"),
                    flag("--all-targets", "build all targets"),
                    flag("--workspace", "build all workspace members"),
                ],
            ),
            sub(
                "check",
                "analyze the package for errors",
                &[
                    flag("--all-targets", "check all targets"),
                    flag("--workspace", "check all workspace members"),
                ],
            ),
            sub(
                "test",
                "execute unit and integration tests",
                &[
                    flag("--lib", "test only the library target"),
                    flag("--test", "test a specific integration test"),
                    flag("--release", "test in release mode"),
                    flag("--workspace", "test all workspace members"),
                ],
            ),
            sub(
                "run",
                "run a binary or example",
                &[
                    flag("--release", "run with optimizations"),
                    flag("--bin", "name of the bin target to run"),
                    flag("--example", "name of the example target to run"),
                ],
            ),
            sub(
                "fmt",
                "format Rust code with rustfmt",
                &[flag("--check", "fail if formatting differs")],
            ),
            sub(
                "clippy",
                "lint Rust code with clippy",
                &[
                    flag("--all-targets", "lint all targets"),
                    flag("--fix", "apply automatic suggestions"),
                ],
            ),
            sub(
                "doc",
                "build package documentation",
                &[
                    flag("--open", "open docs in browser"),
                    flag("--no-deps", "skip dependency docs"),
                ],
            ),
            sub(
                "add",
                "add dependencies to Cargo.toml",
                &[flag("--dev", "add as dev-dependency")],
            ),
            sub("clean", "remove the target directory", &[]),
            sub("update", "update dependencies in Cargo.lock", &[]),
            sub("info", "display package information", &[]),
            sub(
                "search",
                "search crates.io",
                &[flag("--limit", "limit number of results")],
            ),
        ],
    },
];

pub struct SpecProvider;

impl CompletionProvider for SpecProvider {
    fn provide(&self, ctx: &CompletionContext, _env: &CompletionEnv<'_>) -> Vec<Candidate> {
        let CompletionKind::Argument {
            command,
            args_before,
        } = &ctx.kind
        else {
            return Vec::new();
        };

        let Some(spec) = SPECS.iter().find(|s| s.command == command) else {
            return Vec::new();
        };

        let append_space = ctx.quote == QuoteState::None;
        let active_sub = args_before.iter().find(|arg| !arg.starts_with('-'));

        match active_sub {
            None if ctx.prefix.starts_with('-') => flag_candidates(spec.flags, append_space),
            None => spec
                .subcommands
                .iter()
                .map(|sub| Candidate {
                    value: String::from(sub.name),
                    display: String::from(sub.name),
                    description: Some(String::from(sub.description)),
                    kind: CandidateKind::Subcommand,
                    append_space,
                    priority: SUBCOMMAND_PRIORITY,
                })
                .collect(),
            Some(sub_name) if ctx.prefix.starts_with('-') => spec
                .subcommands
                .iter()
                .find(|s| s.name == sub_name)
                .map(|sub| flag_candidates(sub.flags, append_space))
                .unwrap_or_default(),
            Some(_) => Vec::new(),
        }
    }
}

fn flag_candidates(flags: &[FlagSpec], append_space: bool) -> Vec<Candidate> {
    flags
        .iter()
        .map(|f| Candidate {
            value: String::from(f.name),
            display: String::from(f.name),
            description: Some(String::from(f.description)),
            kind: CandidateKind::Flag,
            append_space,
            priority: FLAG_PRIORITY,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::completion::context::analyze;
    use crate::shell::ShellSnapshot;

    fn run(line: &str) -> Vec<Candidate> {
        let ctx = analyze(line, line.len()).expect("context");
        let snap = ShellSnapshot::default();
        let env = CompletionEnv {
            snapshot: &snap,
            path_commands: &[],
        };

        SpecProvider.provide(&ctx, &env)
    }

    #[test]
    fn completes_subcommands_and_flags_with_descriptions() {
        let git_subs = run("git co");
        assert!(git_subs.iter().any(|c| {
            c.value == "commit" && c.kind == CandidateKind::Subcommand && c.description.is_some()
        }));

        let git_top_flags = run("git --");
        assert!(git_top_flags.iter().any(|c| c.value == "--version"));

        let commit_flags = run("git commit --am");
        assert!(commit_flags.iter().any(|c| {
            c.value == "--amend" && c.kind == CandidateKind::Flag && c.description.is_some()
        }));

        let cargo_flags = run("cargo test --");
        assert!(cargo_flags.iter().any(|c| c.value == "--lib"));

        let teesh_flags = run("teesh --");
        assert!(teesh_flags.iter().any(|c| c.value == "--no-config"));

        let set_flags = run("set -");
        assert!(set_flags.iter().any(|c| c.value == "-g"));

        let test_flags = run("test -");
        assert!(test_flags.iter().any(|c| c.value == "-f"));
    }

    #[test]
    fn skips_non_flag_args_after_subcommand_and_unknown_commands() {
        assert!(run("git commit file").is_empty());
        assert!(run("cargo unknown --").is_empty());
        assert!(run("unknown_tool --").is_empty());
        assert!(run("git").is_empty());
    }
}
