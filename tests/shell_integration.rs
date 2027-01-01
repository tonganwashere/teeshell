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
    run_teesh_with(cwd, &["--no-config"], &[], Some(script))
}

fn run_teesh_with(
    cwd: &Path,
    args: &[&str],
    envs: &[(&str, &Path)],
    script: Option<&str>,
) -> RunResult {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_teesh"));
    cmd.current_dir(cwd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    for (key, val) in envs {
        cmd.env(key, val);
    }

    let mut child = cmd.spawn().expect("spawn teesh");

    if let Some(text) = script
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin.write_all(text.as_bytes()).expect("write script");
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

#[test]
fn runs_one_off_command_and_rejects_bad_cli_args() {
    let dir = TempDir::new("cli_args");

    let ok = run_teesh_with(
        &dir.0,
        &["--no-config", "-c", "set n 5; exit $n"],
        &[],
        None,
    );
    assert_eq!(ok.status, 5, "stderr: {}", ok.stderr);
    assert!(!ok.stdout.contains("teesh> "));

    let missing_arg = run_teesh_with(&dir.0, &["-c"], &[], None);
    assert_eq!(missing_arg.status, 2);
    assert!(missing_arg.stderr.contains("-c requires a command"));

    let unknown = run_teesh_with(&dir.0, &["--bogus"], &[], None);
    assert_eq!(unknown.status, 2);
    assert!(unknown.stderr.contains("unknown argument"));
}

#[test]
fn warns_on_broken_config_and_skips_it_in_safe_mode() {
    let dir = TempDir::new("broken_cfg");
    let cfg_dir = dir.0.join("teeshell");
    fs::create_dir_all(&cfg_dir).expect("create config dir");
    fs::write(cfg_dir.join("config.toml"), "[prompt]\nbad_key = 1\n").expect("write config");

    #[cfg(unix)]
    let cfg_env = "XDG_CONFIG_HOME";
    #[cfg(windows)]
    let cfg_env = "APPDATA";

    let warned = run_teesh_with(
        &dir.0,
        &["-c", "cargo --version"],
        &[(cfg_env, dir.0.as_path())],
        None,
    );
    assert_eq!(warned.status, 0, "stderr: {}", warned.stderr);
    assert!(warned.stdout.starts_with("cargo "));
    assert!(
        warned.stderr.contains("invalid config"),
        "stderr: {}",
        warned.stderr
    );

    let safe = run_teesh_with(
        &dir.0,
        &["--no-config", "-c", "cargo --version"],
        &[(cfg_env, dir.0.as_path())],
        None,
    );
    assert_eq!(safe.status, 0, "stderr: {}", safe.stderr);
    assert!(safe.stdout.starts_with("cargo "));
    assert!(safe.stderr.is_empty(), "stderr: {}", safe.stderr);
}

#[test]
fn runs_script_file_with_shebang_argv_and_multiline_blocks() {
    let dir = TempDir::new("script_file");
    let script_path = dir.0.join("demo.teesh");

    #[cfg(unix)]
    let print_cmd = "echo";
    #[cfg(windows)]
    let print_cmd = "cmd /c echo";

    let script = format!(
        "#!/usr/bin/env teesh\n\
         function shout\n\
           {print_cmd} fn:$argv[1]\n\
         end\n\
         if test $argv[1] = --first\n\
           shout $argv[-1]\n\
         end\n\
         for item in $argv\n\
           {print_cmd} arg:$item\n\
         end\n"
    );
    fs::write(&script_path, script).expect("write script");

    let res = run_teesh_with(
        &dir.0,
        &["--no-config", "demo.teesh", "--first", "second"],
        &[],
        None,
    );
    assert_eq!(res.status, 0, "stderr: {}", res.stderr);
    assert!(res.stdout.contains("fn:second"), "stdout: {}", res.stdout);
    assert!(res.stdout.contains("arg:--first"), "stdout: {}", res.stdout);
    assert!(res.stdout.contains("arg:second"), "stdout: {}", res.stdout);

    let broken_path = dir.0.join("broken.teesh");
    fs::write(&broken_path, format!("{print_cmd} never\nif true\n")).expect("write broken");

    let broken = run_teesh_with(&dir.0, &["--no-config", "broken.teesh"], &[], None);
    assert_eq!(broken.status, 2);
    assert!(broken.stdout.is_empty(), "stdout: {}", broken.stdout);
    assert!(
        broken.stderr.contains("broken.teesh") && broken.stderr.contains("line 2"),
        "stderr: {}",
        broken.stderr
    );

    let missing = run_teesh_with(&dir.0, &["--no-config", "missing.teesh"], &[], None);
    assert_eq!(missing.status, 1);
    assert!(missing.stderr.contains("missing.teesh"));

    let piped = run_teesh(
        &dir.0,
        &format!(
            "for word in alpha beta\n\
               {print_cmd} piped:$word\n\
             end\n"
        ),
    );
    assert_eq!(piped.status, 0, "stderr: {}", piped.stderr);
    assert!(
        piped.stdout.contains("piped:alpha") && piped.stdout.contains("piped:beta"),
        "stdout: {}",
        piped.stdout
    );
}
