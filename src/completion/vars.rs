use crate::completion::{
    Candidate, CandidateKind, CompletionContext, CompletionEnv, CompletionKind, CompletionProvider,
    QuoteState,
};

const VAR_PRIORITY: u8 = 85;

pub struct VarProvider;

impl CompletionProvider for VarProvider {
    fn provide(&self, ctx: &CompletionContext, env: &CompletionEnv<'_>) -> Vec<Candidate> {
        match &ctx.kind {
            CompletionKind::Variable {
                braced,
                has_closing_brace,
            } => {
                let close = *braced && !*has_closing_brace;

                env.snapshot
                    .var_names
                    .iter()
                    .map(|name| {
                        let value = if close {
                            format!("{name}}}")
                        } else {
                            name.clone()
                        };

                        Candidate {
                            value,
                            display: name.clone(),
                            description: None,
                            kind: CandidateKind::Variable,
                            append_space: false,
                            priority: VAR_PRIORITY,
                        }
                    })
                    .collect()
            }
            CompletionKind::Argument {
                command,
                args_before,
            } if is_var_name_arg(command, args_before) => {
                let append_space = ctx.quote == QuoteState::None;

                env.snapshot
                    .var_names
                    .iter()
                    .filter(|name| name.as_str() != "status")
                    .map(|name| Candidate {
                        value: name.clone(),
                        display: name.clone(),
                        description: None,
                        kind: CandidateKind::Variable,
                        append_space,
                        priority: VAR_PRIORITY,
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }
}

pub(crate) fn is_var_name_arg(command: &str, args_before: &[String]) -> bool {
    match command {
        "unset" => true,
        "export" => args_before.is_empty(),
        "set" => set_expects_var_name(args_before),
        _ => false,
    }
}

fn set_expects_var_name(args_before: &[String]) -> bool {
    for (idx, arg) in args_before.iter().enumerate() {
        if arg == "--" {
            return idx + 1 == args_before.len();
        }

        if !arg.starts_with('-') {
            return false;
        }
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::completion::context::analyze;
    use crate::shell::ShellSnapshot;

    fn run(line: &str, cursor: usize, vars: &[&str]) -> Vec<Candidate> {
        let ctx = analyze(line, cursor).expect("context");
        let snap = ShellSnapshot {
            var_names: vars.iter().map(|s| String::from(*s)).collect(),
            ..ShellSnapshot::default()
        };
        let env = CompletionEnv {
            snapshot: &snap,
            path_commands: &[],
        };

        VarProvider.provide(&ctx, &env)
    }

    #[test]
    fn completes_unbraced_and_braced_variable_expansions() {
        let items = run("echo $HO", 8, &["HOME", "PATH", "status"]);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].value, "HOME");
        assert_eq!(items[0].display, "HOME");
        assert!(!items[0].append_space);
        assert_eq!(items[2].value, "status");

        let braced = run("echo ${HO", 9, &["HOME"]);
        assert_eq!(braced[0].value, "HOME}");
        assert_eq!(braced[0].display, "HOME");

        let already_closed = run("echo ${HO}", 9, &["HOME"]);
        assert_eq!(already_closed[0].value, "HOME");
        assert_eq!(already_closed[0].display, "HOME");
    }

    #[test]
    fn completes_writable_var_names_for_set_export_and_unset() {
        let set_arg0 = run("set HO", 6, &["HOME", "status"]);
        assert_eq!(set_arg0.len(), 1);
        assert_eq!(set_arg0[0].value, "HOME");
        assert!(set_arg0[0].append_space);

        assert!(run("set HOME val", 12, &["HOME", "status"]).is_empty());

        let set_flagged = run("set -gx HO", 10, &["HOME", "status"]);
        assert_eq!(set_flagged.len(), 1);
        assert_eq!(set_flagged[0].value, "HOME");
        assert!(run("set -g HOME val", 15, &["HOME", "status"]).is_empty());

        let unset_second = run("unset HOME PA", 13, &["HOME", "PATH", "status"]);
        let names: Vec<&str> = unset_second.iter().map(|c| c.value.as_str()).collect();
        assert_eq!(names, vec!["HOME", "PATH"]);

        assert!(run("echo hi", 7, &["HOME"]).is_empty());
    }
}
