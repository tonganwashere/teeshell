use std::fs::{File, OpenOptions};
use std::io::{self, PipeWriter};
use std::path::Path;
use std::process::Stdio;

use crate::execution::{CommandIo, IoMode};
use crate::parser::lexer::RedirectKind;

#[derive(Debug, PartialEq, Eq)]
pub struct ResolvedRedirect {
    pub kind: RedirectKind,
    pub target: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RedirectError {
    pub path: String,
    pub message: String,
}

enum StdoutTarget {
    Default(IoMode),
    File(File),
    Pipe(PipeWriter),
}

pub fn apply_redirections(
    stdin: Stdio,
    mode: IoMode,
    stdout_pipe: Option<PipeWriter>,
    redirects: &[ResolvedRedirect],
    cwd: &Path,
) -> Result<CommandIo, RedirectError> {
    let (stdout, mut stdout_target) = match stdout_pipe {
        Some(pipe) => {
            let dup = clone_pipe(&pipe, "pipe")?;
            (Stdio::from(pipe), StdoutTarget::Pipe(dup))
        }
        None => (mode.to_stdio(), StdoutTarget::Default(mode)),
    };

    let mut io = CommandIo {
        stdin,
        stdout,
        stderr: mode.to_stdio(),
    };

    for redir in redirects {
        match redir.kind {
            RedirectKind::ErrToOut => {
                io.stderr = dup_stdout(&stdout_target)?;
            }
            RedirectKind::In => {
                let target = require_target(redir)?;
                let file = open_file(&cwd.join(target), target, false, false)?;
                io.stdin = Stdio::from(file);
            }
            RedirectKind::Out | RedirectKind::Append => {
                let target = require_target(redir)?;
                let append = redir.kind == RedirectKind::Append;
                let file = open_file(&cwd.join(target), target, true, append)?;
                let dup = clone_file(&file, target)?;
                io.stdout = Stdio::from(file);
                stdout_target = StdoutTarget::File(dup);
            }
            RedirectKind::Err | RedirectKind::ErrAppend => {
                let target = require_target(redir)?;
                let append = redir.kind == RedirectKind::ErrAppend;
                let file = open_file(&cwd.join(target), target, true, append)?;
                io.stderr = Stdio::from(file);
            }
            RedirectKind::All | RedirectKind::AllAppend => {
                let target = require_target(redir)?;
                let append = redir.kind == RedirectKind::AllAppend;
                let file = open_file(&cwd.join(target), target, true, append)?;
                let err_dup = clone_file(&file, target)?;
                let out_dup = clone_file(&file, target)?;
                io.stdout = Stdio::from(file);
                io.stderr = Stdio::from(err_dup);
                stdout_target = StdoutTarget::File(out_dup);
            }
        }
    }

    Ok(io)
}

fn require_target(redir: &ResolvedRedirect) -> Result<&str, RedirectError> {
    match &redir.target {
        Some(path) if !path.is_empty() => Ok(path),
        _ => Err(RedirectError {
            path: String::new(),
            message: String::from("missing redirect path"),
        }),
    }
}

fn dup_stdout(target: &StdoutTarget) -> Result<Stdio, RedirectError> {
    match target {
        StdoutTarget::Default(IoMode::Inherit) => dup_inherited_stdout(),
        StdoutTarget::Default(IoMode::Null) => Ok(Stdio::null()),
        StdoutTarget::File(file) => Ok(Stdio::from(clone_file(file, "2>&1")?)),
        StdoutTarget::Pipe(pipe) => Ok(Stdio::from(clone_pipe(pipe, "2>&1")?)),
    }
}

#[cfg(unix)]
fn dup_inherited_stdout() -> Result<Stdio, RedirectError> {
    use std::os::fd::AsFd;

    let fd = io::stdout()
        .as_fd()
        .try_clone_to_owned()
        .map_err(|err| redirect_err("2>&1", err))?;

    Ok(Stdio::from(fd))
}

#[cfg(windows)]
fn dup_inherited_stdout() -> Result<Stdio, RedirectError> {
    use std::os::windows::io::AsHandle;

    let handle = io::stdout()
        .as_handle()
        .try_clone_to_owned()
        .map_err(|err| redirect_err("2>&1", err))?;

    Ok(Stdio::from(handle))
}

fn open_file(path: &Path, label: &str, write: bool, append: bool) -> Result<File, RedirectError> {
    let result = if !write {
        File::open(path)
    } else if append {
        OpenOptions::new().create(true).append(true).open(path)
    } else {
        File::create(path)
    };

    result.map_err(|err| redirect_err(label, err))
}

fn clone_file(file: &File, label: &str) -> Result<File, RedirectError> {
    file.try_clone().map_err(|err| redirect_err(label, err))
}

fn clone_pipe(pipe: &PipeWriter, label: &str) -> Result<PipeWriter, RedirectError> {
    pipe.try_clone().map_err(|err| redirect_err(label, err))
}

fn redirect_err(label: &str, err: io::Error) -> RedirectError {
    RedirectError {
        path: String::from(label),
        message: err.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::execution::run_command;
    use crate::shell::variables::Vars;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let path =
                std::env::temp_dir().join(format!("teesh_redir_{}_{name}", std::process::id()));
            fs::create_dir_all(&path).expect("create temp dir");
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn redir(kind: RedirectKind, target: &str) -> ResolvedRedirect {
        ResolvedRedirect {
            kind,
            target: Some(String::from(target)),
        }
    }

    fn err_to_out() -> ResolvedRedirect {
        ResolvedRedirect {
            kind: RedirectKind::ErrToOut,
            target: None,
        }
    }

    fn apply_null(redirects: &[ResolvedRedirect], cwd: &Path) -> Result<CommandIo, RedirectError> {
        apply_redirections(Stdio::null(), IoMode::Null, None, redirects, cwd)
    }

    #[test]
    fn redirects_stdout_and_append() {
        let dir = TempDir::new("stdout");
        let env = Vars::from_env().exported_env();

        let io = apply_null(&[redir(RedirectKind::Out, "out.txt")], &dir.0).expect("open out");
        assert_eq!(
            run_command("cargo", &[String::from("--version")], &dir.0, &env, io),
            Ok(0)
        );

        let io = apply_null(&[redir(RedirectKind::Append, "out.txt")], &dir.0).expect("append out");
        assert_eq!(
            run_command("cargo", &[String::from("--version")], &dir.0, &env, io),
            Ok(0)
        );

        let text = fs::read_to_string(dir.0.join("out.txt")).expect("read out.txt");
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains("cargo "));
    }

    #[test]
    fn redirects_stdin_from_file() {
        let dir = TempDir::new("stdin");
        let env = Vars::from_env().exported_env();
        fs::write(dir.0.join("in.txt"), "hello from file\n").expect("write in.txt");

        let io = apply_null(
            &[
                redir(RedirectKind::In, "in.txt"),
                redir(RedirectKind::Out, "out.txt"),
            ],
            &dir.0,
        )
        .expect("open in/out");

        #[cfg(unix)]
        let status = run_command("cat", &[], &dir.0, &env, io);
        #[cfg(windows)]
        let status = run_command("findstr", &[String::from("hello")], &dir.0, &env, io);

        assert_eq!(status, Ok(0));
        let text = fs::read_to_string(dir.0.join("out.txt")).expect("read out.txt");
        assert!(text.contains("hello from file"));
    }

    #[test]
    fn redirects_stderr_and_all_streams() {
        let dir = TempDir::new("stderr_all");
        let env = Vars::from_env().exported_env();
        let bad_flag = [String::from("--not-a-real-flag-xyz")];

        let io = apply_null(&[redir(RedirectKind::Err, "err.txt")], &dir.0).expect("open err");
        let _ = run_command("cargo", &bad_flag, &dir.0, &env, io);
        let first_len = fs::read_to_string(dir.0.join("err.txt"))
            .expect("read err.txt")
            .len();
        assert!(first_len > 0);

        let io =
            apply_null(&[redir(RedirectKind::ErrAppend, "err.txt")], &dir.0).expect("append err");
        let _ = run_command("cargo", &bad_flag, &dir.0, &env, io);
        let second_len = fs::read_to_string(dir.0.join("err.txt"))
            .expect("read err.txt")
            .len();
        assert!(second_len > first_len);

        let io = apply_null(&[redir(RedirectKind::All, "all.txt")], &dir.0).expect("open all");
        assert_eq!(
            run_command("cargo", &[String::from("--version")], &dir.0, &env, io),
            Ok(0)
        );
        let after_out = fs::read_to_string(dir.0.join("all.txt")).expect("read all.txt");
        assert!(after_out.contains("cargo "));

        let io =
            apply_null(&[redir(RedirectKind::AllAppend, "all.txt")], &dir.0).expect("append all");
        let _ = run_command("cargo", &bad_flag, &dir.0, &env, io);
        let after_err = fs::read_to_string(dir.0.join("all.txt")).expect("read all.txt");
        assert!(after_err.len() > after_out.len());
    }

    #[test]
    fn redirects_err_to_out_in_file_null_and_inherit_modes() {
        let dir = TempDir::new("err_to_out");
        let env = Vars::from_env().exported_env();
        let bad_flag = [String::from("--not-a-real-flag-xyz")];

        let io = apply_null(
            &[redir(RedirectKind::Out, "combined.txt"), err_to_out()],
            &dir.0,
        )
        .expect("open combined");
        let _ = run_command("cargo", &bad_flag, &dir.0, &env, io);
        let combined = fs::read_to_string(dir.0.join("combined.txt")).expect("read combined.txt");
        assert!(!combined.is_empty());

        let io = apply_null(
            &[redir(RedirectKind::Err, "ignored.txt"), err_to_out()],
            &dir.0,
        )
        .expect("reset stderr to null");
        let _ = run_command("cargo", &bad_flag, &dir.0, &env, io);
        let ignored = fs::read_to_string(dir.0.join("ignored.txt")).expect("read ignored.txt");
        assert!(ignored.is_empty());

        assert!(
            apply_redirections(
                Stdio::null(),
                IoMode::Inherit,
                None,
                &[err_to_out()],
                &dir.0
            )
            .is_ok()
        );
    }

    #[test]
    fn errors_on_missing_input_file_or_empty_path() {
        let dir = std::env::temp_dir();

        assert!(
            apply_null(
                &[redir(RedirectKind::In, "definitely_missing_file_xyz")],
                &dir
            )
            .is_err()
        );
        assert!(apply_null(&[redir(RedirectKind::Out, "")], &dir).is_err());
        assert!(
            apply_null(
                &[ResolvedRedirect {
                    kind: RedirectKind::Out,
                    target: None,
                }],
                &dir,
            )
            .is_err()
        );
    }
}
