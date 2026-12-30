use std::path::is_separator;

use crate::completion::{
    Candidate, CandidateKind, CompletionContext, CompletionEnv, CompletionKind, CompletionProvider,
};
use crate::shell::builtins::{BUILTIN_NAMES, builtin_description, is_builtin};

const BUILTIN_PRIORITY: u8 = 90;
const COMMAND_PRIORITY: u8 = 70;

pub struct CommandProvider;

impl CompletionProvider for CommandProvider {
    fn provide(&self, ctx: &CompletionContext, env: &CompletionEnv<'_>) -> Vec<Candidate> {
        if ctx.kind != CompletionKind::Command || has_path_separator(&ctx.prefix) {
            return Vec::new();
        }

        let mut out = Vec::with_capacity(BUILTIN_NAMES.len() + env.path_commands.len());

        for &name in BUILTIN_NAMES {
            out.push(Candidate {
                value: String::from(name),
                display: String::from(name),
                description: builtin_description(name).map(String::from),
                kind: CandidateKind::Builtin,
                append_space: true,
                priority: BUILTIN_PRIORITY,
            });
        }

        for cmd in env.path_commands {
            if is_builtin(cmd) {
                continue;
            }

            out.push(Candidate {
                value: cmd.clone(),
                display: cmd.clone(),
                description: None,
                kind: CandidateKind::Command,
                append_space: true,
                priority: COMMAND_PRIORITY,
            });
        }

        out
    }
}

pub(crate) fn has_path_separator(text: &str) -> bool {
    text.chars().any(is_separator)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::completion::context::analyze;
    use crate::shell::ShellSnapshot;

    fn run(line: &str, path_commands: &[&str]) -> Vec<Candidate> {
        let ctx = analyze(line, line.len()).expect("context");
        let cmds: Vec<String> = path_commands.iter().map(|s| String::from(*s)).collect();
        let snap = ShellSnapshot::default();
        let env = CompletionEnv {
            snapshot: &snap,
            path_commands: &cmds,
        };

        CommandProvider.provide(&ctx, &env)
    }

    #[test]
    fn provides_builtins_and_deduplicated_path_commands() {
        let items = run("ca", &["cargo", "cd", "git"]);
        let builtins: Vec<&Candidate> = items
            .iter()
            .filter(|c| c.kind == CandidateKind::Builtin)
            .collect();
        let externals: Vec<&str> = items
            .iter()
            .filter(|c| c.kind == CandidateKind::Command)
            .map(|c| c.value.as_str())
            .collect();

        assert_eq!(builtins.len(), BUILTIN_NAMES.len());

        for item in builtins {
            assert!(
                item.description.is_some(),
                "missing desc for {}",
                item.value
            );
            assert!(item.append_space);
            assert_eq!(item.priority, BUILTIN_PRIORITY);
        }

        assert_eq!(externals, vec!["cargo", "git"]);
    }

    #[test]
    fn skips_path_prefixed_commands_and_non_command_positions() {
        assert!(run("./tool", &["cargo", "git"]).is_empty());
        assert!(run("/usr/bin/ca", &["cargo", "git"]).is_empty());
        assert!(run("git st", &["cargo", "git"]).is_empty());
        assert!(run("echo > out", &["cargo", "git"]).is_empty());
        assert!(run("echo $PA", &["cargo", "git"]).is_empty());

        let only_builtins = run("ls | ", &[]);
        assert_eq!(only_builtins.len(), BUILTIN_NAMES.len());
    }
}
