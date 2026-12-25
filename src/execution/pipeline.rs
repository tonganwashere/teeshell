use std::collections::HashMap;
use std::io::{self, PipeWriter, Read};
use std::path::Path;
use std::process::{Child, Stdio};

use crate::execution::redirection::{RedirectError, ResolvedRedirect, apply_redirections};
use crate::execution::{ExecError, IoMode, exit_code, spawn_command};

pub struct PipelineStage {
    pub program: String,
    pub args: Vec<String>,
    pub redirects: Vec<ResolvedRedirect>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PipelineError {
    Redirect(RedirectError),
    Exec(ExecError),
}

pub fn run_pipeline(
    stages: &[PipelineStage],
    cwd: &Path,
    env: &HashMap<String, String>,
    mode: IoMode,
) -> Result<i32, PipelineError> {
    if stages.is_empty() {
        return Ok(0);
    }

    let children = spawn_pipeline(stages, cwd, env, mode, None)?;
    wait_all(children)
}

pub fn capture_pipeline(
    stages: &[PipelineStage],
    cwd: &Path,
    env: &HashMap<String, String>,
    mode: IoMode,
) -> Result<(i32, String), PipelineError> {
    if stages.is_empty() {
        return Ok((0, String::new()));
    }

    let (mut reader, writer) = match io::pipe() {
        Ok(pair) => pair,
        Err(err) => return Err(PipelineError::Exec(ExecError::Spawn(err.to_string()))),
    };

    let children = spawn_pipeline(stages, cwd, env, mode, Some(writer))?;

    // drain pipe before wait
    let mut bytes = Vec::new();
    let read_result = reader.read_to_end(&mut bytes);
    let status = wait_all(children)?;

    match read_result {
        Ok(_) => Ok((status, String::from_utf8_lossy(&bytes).into_owned())),
        Err(err) => Err(PipelineError::Exec(ExecError::Spawn(err.to_string()))),
    }
}

fn spawn_pipeline(
    stages: &[PipelineStage],
    cwd: &Path,
    env: &HashMap<String, String>,
    mode: IoMode,
    mut final_stdout: Option<PipeWriter>,
) -> Result<Vec<Child>, PipelineError> {
    let mut children = Vec::new();

    let mut prev_stdin = Some(if final_stdout.is_some() {
        Stdio::null()
    } else {
        mode.to_stdio()
    });

    let last_index = stages.len() - 1;

    for (index, stage) in stages.iter().enumerate() {
        let stdin = prev_stdin.take().unwrap_or_else(Stdio::null);

        let stdout_pipe = if index < last_index {
            match io::pipe() {
                Ok((reader, writer)) => {
                    prev_stdin = Some(Stdio::from(reader));
                    Some(writer)
                }
                Err(err) => {
                    reap_children(children);
                    return Err(PipelineError::Exec(ExecError::Spawn(err.to_string())));
                }
            }
        } else {
            final_stdout.take()
        };

        let stage_io = match apply_redirections(stdin, mode, stdout_pipe, &stage.redirects, cwd) {
            Ok(io) => io,
            Err(err) => {
                reap_children(children);
                return Err(PipelineError::Redirect(err));
            }
        };

        match spawn_command(&stage.program, &stage.args, cwd, env, stage_io) {
            Ok(child) => children.push(child),
            Err(err) => {
                reap_children(children);
                return Err(PipelineError::Exec(err));
            }
        }
    }

    Ok(children)
}

fn wait_all(children: Vec<Child>) -> Result<i32, PipelineError> {
    let mut last_status = 0;
    let mut first_err = None;

    for mut child in children {
        match child.wait() {
            Ok(status) => last_status = exit_code(status),
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err.to_string());
                }
            }
        }
    }

    if let Some(msg) = first_err {
        return Err(PipelineError::Exec(ExecError::Spawn(msg)));
    }

    Ok(last_status)
}

fn reap_children(mut children: Vec<Child>) {
    for child in &mut children {
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::lexer::RedirectKind;
    use crate::shell::variables::Vars;

    fn stage(program: &str, args: &[&str]) -> PipelineStage {
        let mut owned_args = Vec::new();

        for arg in args {
            owned_args.push(String::from(*arg));
        }

        PipelineStage {
            program: String::from(program),
            args: owned_args,
            redirects: Vec::new(),
        }
    }

    #[test]
    fn captures_single_and_multi_stage_pipeline() {
        let env = Vars::from_env().exported_env();
        let cwd = std::env::temp_dir();

        assert_eq!(run_pipeline(&[], &cwd, &env, IoMode::Null), Ok(0));
        assert_eq!(
            capture_pipeline(&[], &cwd, &env, IoMode::Null),
            Ok((0, String::new()))
        );

        let (status, out) =
            capture_pipeline(&[stage("cargo", &["--version"])], &cwd, &env, IoMode::Null)
                .expect("run");
        assert_eq!(status, 0);
        assert!(out.starts_with("cargo "));

        #[cfg(unix)]
        let second = stage("cat", &[]);
        #[cfg(windows)]
        let second = stage("findstr", &["cargo"]);

        let (status, piped) = capture_pipeline(
            &[stage("cargo", &["--version"]), second],
            &cwd,
            &env,
            IoMode::Null,
        )
        .expect("pipeline");
        assert_eq!(status, 0);
        assert!(piped.contains("cargo "));
    }

    #[test]
    fn captures_stderr_into_pipe_with_err_to_out() {
        let env = Vars::from_env().exported_env();
        let cwd = std::env::temp_dir();

        let mut bad = stage("cargo", &["--not-a-real-flag-xyz"]);
        bad.redirects.push(ResolvedRedirect {
            kind: RedirectKind::ErrToOut,
            target: None,
        });

        let (status, out) = capture_pipeline(&[bad], &cwd, &env, IoMode::Null).expect("capture");
        assert_ne!(status, 0);
        assert!(!out.is_empty());
    }

    #[test]
    fn cleans_up_when_later_stage_fails() {
        let env = Vars::from_env().exported_env();
        let cwd = std::env::temp_dir();

        let err = run_pipeline(
            &[
                stage("cargo", &["--version"]),
                stage("definitely_missing_stage_xyz", &[]),
            ],
            &cwd,
            &env,
            IoMode::Null,
        );
        assert_eq!(
            err,
            Err(PipelineError::Exec(ExecError::NotFound(String::from(
                "definitely_missing_stage_xyz"
            ))))
        );

        let mut bad_redir = stage("cargo", &["--version"]);
        bad_redir.redirects.push(ResolvedRedirect {
            kind: RedirectKind::In,
            target: Some(String::from("definitely_missing_file_xyz")),
        });

        let err = run_pipeline(
            &[stage("cargo", &["--version"]), bad_redir],
            &cwd,
            &env,
            IoMode::Null,
        );
        assert!(matches!(err, Err(PipelineError::Redirect(_))));
    }
}
