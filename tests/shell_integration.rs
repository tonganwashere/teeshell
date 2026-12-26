use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let path = std::env::temp_dir().join(format!("teesh_int_{}_{name}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct RunResult {
    status: i32,
    stdout: String,
    stderr: String,
}

fn run_teesh(cwd: &Path, script: &str) -> RunResult {
    let mut child = Command::new(env!("CARGO_BIN_EXE_teesh"))
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn teesh");

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(script.as_bytes()).expect("write script");
    }

    let output = child.wait_with_output().expect("wait for teesh");

    RunResult {
        status: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

#[test]
fn runs_variables_quotes_and_command_substitution() {
    let dir = TempDir::new("vars_subst");

    #[cfg(unix)]
    let script = "set name 'Hor Tongan'\nset flag $(printf '%s\\n' --version)\necho \"Hello, $name!\"\ncargo $flag\n";
    #[cfg(windows)]
    let script =
        "set name Tongan\nset flag $(cmd /c echo --version)\ncmd /c echo $name\ncargo $flag\n";

    let res = run_teesh(&dir.0, script);
    assert_eq!(res.status, 0, "stderr: {}", res.stderr);
    assert!(res.stdout.contains("Tongan"), "stdout: {}", res.stdout);
    assert!(res.stdout.contains("cargo "), "stdout: {}", res.stdout);
}

#[test]
fn runs_cd_pipelines_redirections_and_chains() {
    let dir = TempDir::new("pipe_redir");
    let sub = dir.0.join("sub");
    fs::create_dir_all(&sub).expect("create sub");

    #[cfg(unix)]
    let pipe_line = "cargo --version | cat > piped.txt";
    #[cfg(windows)]
    let pipe_line = "cargo --version | findstr cargo > piped.txt";

    let script = format!(
        "cd sub\n{pipe_line}\ncargo --not-a-real-flag-xyz 2> err.txt || cargo --version > recovered.txt\n"
    );

    let res = run_teesh(&dir.0, &script);
    assert_eq!(res.status, 0, "stderr: {}", res.stderr);

    let piped = fs::read_to_string(sub.join("piped.txt")).expect("read piped.txt");
    assert!(piped.contains("cargo "));

    let err = fs::read_to_string(sub.join("err.txt")).expect("read err.txt");
    assert!(!err.is_empty());

    let recovered = fs::read_to_string(sub.join("recovered.txt")).expect("read recovered.txt");
    assert!(recovered.starts_with("cargo "));
}

#[test]
fn propagates_exit_codes_and_error_statuses() {
    let dir = TempDir::new("exit_status");

    let exit_res = run_teesh(&dir.0, "exit 7\n");
    assert_eq!(exit_res.status, 7);

    let syntax_res = run_teesh(&dir.0, "echo 'unclosed\nexit $status\n");
    assert_eq!(syntax_res.status, 2);
    assert!(
        syntax_res.stderr.contains("syntax error at column 6"),
        "stderr: {}",
        syntax_res.stderr
    );

    let missing_res = run_teesh(&dir.0, "definitely_missing_xyz\nexit $status\n");
    assert_eq!(missing_res.status, 127);
    assert!(
        missing_res.stderr.contains("command not found"),
        "stderr: {}",
        missing_res.stderr
    );
}
