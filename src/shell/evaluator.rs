use std::env;
use std::path::{Path, PathBuf};

use crate::execution::pipeline::{PipelineError, PipelineStage, run_pipeline};
use crate::execution::redirection::ResolvedRedirect;
use crate::execution::{ExecError, IoMode};
use crate::parser::ast::{Chain, ChainOp, Command, Pipeline, Program, Redirect};
use crate::shell::builtins::{is_builtin, run_builtin};
use crate::shell::expand::{ExpandError, expand_word};
use crate::shell::variables::{Value, Vars};

#[derive(Debug, PartialEq, Eq)]
pub struct EvalOutcome {
    pub status: i32,
    pub should_exit: Option<i32>,
    pub stderr: String,
}

pub struct Shell {
    vars: Vars,
    cwd: PathBuf,
    io_mode: IoMode,
}

impl Default for Shell {
    fn default() -> Shell {
        Shell::new()
    }
}

impl Shell {
    pub fn new() -> Shell {
        let mut vars = Vars::from_env();
        let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let _ = vars.export("PWD", Some(Value::Text(cwd.to_string_lossy().into_owned())));

        Shell {
            vars,
            cwd,
            io_mode: IoMode::Inherit,
        }
    }

    pub fn with_state(vars: Vars, cwd: PathBuf, io_mode: IoMode) -> Shell {
        Shell { vars, cwd, io_mode }
    }

    pub fn vars(&self) -> &Vars {
        &self.vars
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub fn eval_program(&mut self, program: &Program) -> EvalOutcome {
        let mut outcome = EvalOutcome {
            status: self.vars.status(),
            should_exit: None,
            stderr: String::new(),
        };

        for chain in &program.chains {
            self.eval_chain(chain, &mut outcome);

            if outcome.should_exit.is_some() {
                break;
            }
        }

        outcome
    }

    fn eval_chain(&mut self, chain: &Chain, outcome: &mut EvalOutcome) {
        self.eval_pipeline(&chain.first, outcome);

        for step in &chain.rest {
            if outcome.should_exit.is_some() {
                break;
            }

            let should_run = match step.op {
                ChainOp::And => outcome.status == 0,
                ChainOp::Or => outcome.status != 0,
            };

            if should_run {
                self.eval_pipeline(&step.pipeline, outcome);
            }
        }
    }

    fn eval_pipeline(&mut self, pipeline: &Pipeline, outcome: &mut EvalOutcome) {
        if pipeline.commands.len() == 1 {
            self.eval_single_command(&pipeline.commands[0], outcome);
            return;
        }

        let mut stages = Vec::new();

        for cmd in &pipeline.commands {
            let (words, redirects) = match self.expand_command(cmd) {
                Ok(pair) => pair,
                Err(msg) => {
                    self.record_error(outcome, 1, &msg);
                    return;
                }
            };

            let Some((program, args)) = words.split_first() else {
                self.record_error(outcome, 1, "teesh: empty command in pipeline\n");
                return;
            };

            stages.push(PipelineStage {
                program: program.clone(),
                args: args.to_vec(),
                redirects,
            });
        }

        let env = self.vars.exported_env();

        match run_pipeline(&stages, &self.cwd, &env, self.io_mode) {
            Ok(status) => self.record_status(outcome, status),
            Err(err) => self.record_pipeline_error(outcome, err),
        }
    }

    fn eval_single_command(&mut self, cmd: &Command, outcome: &mut EvalOutcome) {
        let (words, redirects) = match self.expand_command(cmd) {
            Ok(pair) => pair,
            Err(msg) => {
                self.record_error(outcome, 1, &msg);
                return;
            }
        };

        let Some((program, args)) = words.split_first() else {
            self.record_status(outcome, 0);
            return;
        };

        if is_builtin(program) {
            if !redirects.is_empty() {
                let msg =
                    format!("teesh: redirection on builtin '{program}' is not supported yet\n");
                self.record_error(outcome, 1, &msg);
                return;
            }

            if let Some(res) = run_builtin(program, args, &mut self.vars, &mut self.cwd) {
                outcome.stderr.push_str(&res.stderr);
                outcome.should_exit = res.should_exit;
                self.record_status(outcome, res.status);
            }

            return;
        }

        let stage = PipelineStage {
            program: program.clone(),
            args: args.to_vec(),
            redirects,
        };
        let env = self.vars.exported_env();

        match run_pipeline(&[stage], &self.cwd, &env, self.io_mode) {
            Ok(status) => self.record_status(outcome, status),
            Err(err) => self.record_pipeline_error(outcome, err),
        }
    }

    fn expand_command(
        &self,
        cmd: &Command,
    ) -> Result<(Vec<String>, Vec<ResolvedRedirect>), String> {
        let mut words = Vec::new();

        for word in &cmd.words {
            let expanded = expand_word(word, &self.vars).map_err(expand_error_msg)?;
            words.extend(expanded);
        }

        let redirects = self.expand_redirects(&cmd.redirects)?;
        Ok((words, redirects))
    }

    fn expand_redirects(&self, redirects: &[Redirect]) -> Result<Vec<ResolvedRedirect>, String> {
        let mut out = Vec::new();

        for redir in redirects {
            let target = match &redir.target {
                None => None,
                Some(word) => {
                    let mut items = expand_word(word, &self.vars).map_err(expand_error_msg)?;

                    if items.len() != 1 {
                        return Err(String::from(
                            "teesh: redirect target must expand to one path\n",
                        ));
                    }

                    Some(items.remove(0))
                }
            };

            out.push(ResolvedRedirect {
                kind: redir.kind,
                target,
            });
        }

        Ok(out)
    }

    fn record_status(&mut self, outcome: &mut EvalOutcome, status: i32) {
        outcome.status = status;
        self.vars.set_status(status);
    }

    fn record_error(&mut self, outcome: &mut EvalOutcome, status: i32, msg: &str) {
        outcome.stderr.push_str(msg);
        self.record_status(outcome, status);
    }

    fn record_pipeline_error(&mut self, outcome: &mut EvalOutcome, err: PipelineError) {
        match err {
            PipelineError::Redirect(err) => {
                let msg = if err.path.is_empty() {
                    format!("teesh: {}\n", err.message)
                } else {
                    format!("teesh: {}: {}\n", err.path, err.message)
                };

                self.record_error(outcome, 1, &msg);
            }
            PipelineError::Exec(ExecError::NotFound(name)) => {
                let msg = format!("teesh: {name}: command not found\n");
                self.record_error(outcome, 127, &msg);
            }
            PipelineError::Exec(ExecError::Spawn(reason)) => {
                let msg = format!("teesh: {reason}\n");
                self.record_error(outcome, 126, &msg);
            }
        }
    }
}

fn expand_error_msg(err: ExpandError) -> String {
    match err {
        ExpandError::CommandSubst(msg) => format!("teesh: {msg}\n"),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::parser::parse;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let path =
                std::env::temp_dir().join(format!("teesh_eval_{}_{name}", std::process::id()));
            fs::create_dir_all(&path).expect("create temp dir");
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn run(shell: &mut Shell, input: &str) -> EvalOutcome {
        let program = parse(input).expect("test input should parse");
        shell.eval_program(&program)
    }

    fn test_shell(cwd: PathBuf) -> Shell {
        Shell::with_state(Vars::from_env(), cwd, IoMode::Null)
    }

    #[test]
    fn evaluates_builtins_variables_and_exit() {
        let mut shell = Shell::with_state(Vars::new(), std::env::temp_dir(), IoMode::Null);

        let res = run(&mut shell, "set name Tongan; set pair a b; unset pair");
        assert_eq!(res.status, 0);
        assert_eq!(res.should_exit, None);
        assert_eq!(
            shell.vars().get("name"),
            Some(Value::Text(String::from("Tongan")))
        );
        assert_eq!(shell.vars().get("pair"), None);

        let exit = run(&mut shell, "exit 5; set after nope");
        assert_eq!(exit.status, 5);
        assert_eq!(exit.should_exit, Some(5));
        assert_eq!(shell.vars().get("after"), None);

        let empty = run(&mut shell, "  # comment only");
        assert_eq!(empty.status, 5);
        assert_eq!(empty.should_exit, None);
    }

    #[test]
    fn evaluates_and_or_chains_and_status() {
        let mut shell = test_shell(std::env::temp_dir());

        let res = run(
            &mut shell,
            "set ok 1 && set second $status || set fallback 1",
        );
        assert_eq!(res.status, 0);
        assert_eq!(
            shell.vars().get("second"),
            Some(Value::Text(String::from("0")))
        );
        assert_eq!(shell.vars().get("fallback"), None);

        let res = run(
            &mut shell,
            "definitely_missing_xyz && set nope 1 || set recovered $status",
        );
        assert_eq!(res.status, 0);
        assert_eq!(shell.vars().get("nope"), None);
        assert_eq!(
            shell.vars().get("recovered"),
            Some(Value::Text(String::from("127")))
        );
    }

    #[test]
    fn evaluates_external_commands_redirections_and_pipelines() {
        let dir = TempDir::new("exec");
        let mut shell = test_shell(dir.0.clone());

        let res = run(&mut shell, "cargo --version > out.txt");
        assert_eq!(res.status, 0);
        let text = fs::read_to_string(dir.0.join("out.txt")).expect("read out.txt");
        assert!(text.starts_with("cargo "));

        #[cfg(unix)]
        let pipe_cmd = "cargo --version | cat > piped.txt";
        #[cfg(windows)]
        let pipe_cmd = "cargo --version | findstr cargo > piped.txt";

        let res = run(&mut shell, pipe_cmd);
        assert_eq!(res.status, 0);
        let piped = fs::read_to_string(dir.0.join("piped.txt")).expect("read piped.txt");
        assert!(piped.contains("cargo "));

        let empty = run(&mut shell, "$missing_var");
        assert_eq!(empty.status, 0);
        assert!(empty.stderr.is_empty());
    }

    #[test]
    fn reports_missing_command_and_invalid_redirects() {
        let mut shell = test_shell(std::env::temp_dir());

        let missing = run(&mut shell, "definitely_missing_xyz");
        assert_eq!(missing.status, 127);
        assert!(missing.stderr.contains("command not found"));

        let bad_redir = run(&mut shell, "cargo --version > $missing");
        assert_eq!(bad_redir.status, 1);
        assert!(bad_redir.stderr.contains("redirect"));

        let builtin_redir = run(&mut shell, "set a 1 > out.txt");
        assert_eq!(builtin_redir.status, 1);
        assert!(builtin_redir.stderr.contains("builtin"));
        assert_eq!(shell.vars().get("a"), None);
    }
}
