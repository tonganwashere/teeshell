pub mod pipeline;
pub mod redirection;

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};

#[derive(Debug, PartialEq, Eq)]
pub enum ExecError {
    NotFound(String),
    Spawn(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IoMode {
    Inherit,
    Null,
}

impl IoMode {
    pub fn to_stdio(self) -> Stdio {
        match self {
            IoMode::Inherit => Stdio::inherit(),
            IoMode::Null => Stdio::null(),
        }
    }
}

pub struct CommandIo {
    pub stdin: Stdio,
    pub stdout: Stdio,
    pub stderr: Stdio,
}

impl CommandIo {
    pub fn from_mode(mode: IoMode) -> CommandIo {
        CommandIo {
            stdin: mode.to_stdio(),
            stdout: mode.to_stdio(),
            stderr: mode.to_stdio(),
        }
    }

    pub fn inherit() -> CommandIo {
        CommandIo::from_mode(IoMode::Inherit)
    }

    pub fn null() -> CommandIo {
        CommandIo::from_mode(IoMode::Null)
    }
}

pub fn spawn_command(
    program: &str,
    args: &[String],
    cwd: &Path,
    env: &HashMap<String, String>,
    io: CommandIo,
) -> Result<Child, ExecError> {
    if program.is_empty() {
        return Err(ExecError::NotFound(String::new()));
    }

    let spawned = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .envs(env)
        .stdin(io.stdin)
        .stdout(io.stdout)
        .stderr(io.stderr)
        .spawn();

    match spawned {
        Ok(child) => Ok(child),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            Err(ExecError::NotFound(String::from(program)))
        }
        Err(err) => Err(ExecError::Spawn(err.to_string())),
    }
}

pub fn run_command(
    program: &str,
    args: &[String],
    cwd: &Path,
    env: &HashMap<String, String>,
    io: CommandIo,
) -> Result<i32, ExecError> {
    let mut child = spawn_command(program, args, cwd, env, io)?;

    match child.wait() {
        Ok(status) => Ok(exit_code(status)),
        Err(err) => Err(ExecError::Spawn(err.to_string())),
    }
}

pub fn exit_code(status: ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;

        if let Some(sig) = status.signal() {
            return 128 + sig;
        }
    }

    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::variables::Vars;

    #[test]
    fn runs_external_command_and_returns_exit_code() {
        let env = Vars::from_env().exported_env();
        let cwd = std::env::temp_dir();

        let ok = run_command(
            "cargo",
            &[String::from("--version")],
            &cwd,
            &env,
            CommandIo::null(),
        );
        assert_eq!(ok, Ok(0));

        let fail = run_command(
            "cargo",
            &[String::from("--not-a-real-flag-xyz")],
            &cwd,
            &env,
            CommandIo::null(),
        );

        match fail {
            Ok(code) => assert_ne!(code, 0),
            Err(err) => panic!("expected non-zero exit code, got {err:?}"),
        }
    }

    #[test]
    fn reports_missing_or_empty_program() {
        let env = Vars::from_env().exported_env();
        let cwd = std::env::temp_dir();

        assert_eq!(
            run_command(
                "definitely_not_a_real_program_xyz",
                &[],
                &cwd,
                &env,
                CommandIo::null(),
            ),
            Err(ExecError::NotFound(String::from(
                "definitely_not_a_real_program_xyz"
            )))
        );
        assert_eq!(
            run_command("", &[], &cwd, &env, CommandIo::null()),
            Err(ExecError::NotFound(String::new()))
        );
    }
}
