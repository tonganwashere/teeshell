use std::env;
use std::io::{self, Read};
use std::panic;
use std::path::Path;

use reedline::History;

use crate::config::{self, Config};
use crate::editor::{Editor, ReadOutcome};
use crate::history::{DEFAULT_CAPACITY, FilteredHistory};
use crate::parser::{ParseError, format_error, parse};
use crate::platform;
use crate::shell::evaluator::{MAX_SCRIPT_BYTES, Shell, read_script_file};

#[derive(Debug, Default, PartialEq, Eq)]
struct CliArgs {
    safe_mode: bool,
    command: Option<String>,
    script: Option<String>,
    script_args: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum RunMode {
    Command(String),
    Script { path: String, args: Vec<String> },
    Interactive,
    NonInteractive,
}

pub fn run() -> i32 {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let args = match parse_args(&raw_args) {
        Ok(args) => args,
        Err(msg) => {
            eprintln!("teesh: {msg}");
            return 2;
        }
    };

    let mode = select_mode(&args, platform::terminal::is_interactive());

    init_platform();

    let config = load_config(args.safe_mode);

    let mut shell = Shell::new();
    let history = if mode == RunMode::Interactive {
        match init_history(&config, args.safe_mode) {
            Ok(history) => Some(history),
            Err(err) => {
                eprintln!("teesh: could not initialize history: {err}");
                return 1;
            }
        }
    } else {
        None
    };

    match mode {
        RunMode::Command(cmd) => match run_line(&mut shell, &cmd) {
            Some(code) => code,
            None => shell.vars().status(),
        },
        RunMode::Script { path, args } => run_script_file(&mut shell, &path, &args),
        RunMode::NonInteractive => run_non_interactive(&mut shell),
        RunMode::Interactive => match history {
            Some(history) => run_interactive(&mut shell, &config, history),
            None => 1,
        },
    }
}

fn parse_args(args: &[String]) -> Result<CliArgs, String> {
    let mut out = CliArgs::default();
    let mut idx = 0;

    while idx < args.len() {
        match args[idx].as_str() {
            "--no-config" => {
                out.safe_mode = true;
                idx += 1;
            }
            "-c" => {
                if out.command.is_some() {
                    return Err(String::from("-c specified more than once"));
                }

                let Some(cmd) = args.get(idx + 1) else {
                    return Err(String::from("-c requires a command"));
                };

                out.command = Some(cmd.clone());
                idx += 2;
            }
            "--" => {
                if let Some(path) = args.get(idx + 1) {
                    if out.command.is_some() {
                        return Err(String::from("cannot combine -c with a script file"));
                    }

                    out.script = Some(path.clone());
                    out.script_args = args[idx + 2..].to_vec();
                }

                break;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown argument: {other}"));
            }
            path => {
                if out.command.is_some() {
                    return Err(String::from("cannot combine -c with a script file"));
                }

                out.script = Some(String::from(path));
                out.script_args = args[idx + 1..].to_vec();
                break;
            }
        }
    }

    Ok(out)
}

fn select_mode(args: &CliArgs, interactive_tty: bool) -> RunMode {
    if let Some(cmd) = &args.command {
        return RunMode::Command(cmd.clone());
    }

    if let Some(path) = &args.script {
        return RunMode::Script {
            path: path.clone(),
            args: args.script_args.clone(),
        };
    }

    if interactive_tty {
        RunMode::Interactive
    } else {
        RunMode::NonInteractive
    }
}

fn init_platform() {
    panic::set_hook(Box::new(|info| {
        platform::terminal::restore_terminal();
        eprintln!("teesh: internal error: {info}");
    }));

    platform::setup_signals();
}

fn load_config(safe_mode: bool) -> Config {
    if safe_mode {
        return Config::default();
    }

    let Some(path) = platform::config_file_path() else {
        return Config::default();
    };

    let outcome = config::load_file(&path);

    if let Some(warning) = outcome.warning {
        eprintln!("{warning}");
    }

    outcome.config
}

fn init_history(config: &Config, safe_mode: bool) -> io::Result<Box<dyn History>> {
    let filter = config.history.privacy_filter();

    if safe_mode || !config.history.enabled {
        return Ok(Box::new(FilteredHistory::in_memory(0, filter)?));
    }

    let Some(path) = platform::history_file_path() else {
        return Ok(Box::new(FilteredHistory::in_memory(
            DEFAULT_CAPACITY,
            filter,
        )?));
    };

    match FilteredHistory::with_file(path, DEFAULT_CAPACITY, filter.clone()) {
        Ok(history) => Ok(Box::new(history)),
        Err(err) => {
            eprintln!("teesh: could not load history: {err}");
            Ok(Box::new(FilteredHistory::in_memory(
                DEFAULT_CAPACITY,
                filter,
            )?))
        }
    }
}

fn run_script_file(shell: &mut Shell, path: &str, args: &[String]) -> i32 {
    if path.is_empty() {
        eprintln!("teesh: empty script path");
        return 1;
    }

    let content = match read_script_file(Path::new(path), path) {
        Ok(text) => text,
        Err(msg) => {
            eprintln!("teesh: {msg}");
            return 1;
        }
    };

    let program = match parse(&content) {
        Ok(program) => program,
        Err(err) => {
            eprintln!("teesh: {path}: {}", format_error(&content, &err));
            shell.set_status(2);
            return 2;
        }
    };

    shell.set_argv(args);
    let outcome = shell.eval_program(&program);

    if !outcome.stderr.is_empty() {
        eprint!("{}", outcome.stderr);
    }

    outcome.should_exit.unwrap_or(outcome.status)
}

fn run_non_interactive(shell: &mut Shell) -> i32 {
    let content = match read_stdin_script() {
        Ok(text) => text,
        Err(msg) => {
            eprintln!("teesh: {msg}");
            return 1;
        }
    };

    match run_line(shell, &content) {
        Some(code) => code,
        None => shell.vars().status(),
    }
}

fn read_stdin_script() -> Result<String, String> {
    let mut bytes = Vec::new();
    let limit = MAX_SCRIPT_BYTES + 1;

    io::stdin()
        .take(limit)
        .read_to_end(&mut bytes)
        .map_err(|err| format!("could not read input: {err}"))?;

    if bytes.len() as u64 > MAX_SCRIPT_BYTES {
        return Err(String::from("input too large"));
    }

    String::from_utf8(bytes).map_err(|_| String::from("input is not valid UTF-8"))
}

fn run_interactive(shell: &mut Shell, config: &Config, history: Box<dyn History>) -> i32 {
    let mut editor = Editor::new(history);

    loop {
        editor.update_state(shell.snapshot());

        let outcome = match editor.read_line(&config.prompt.text) {
            Ok(outcome) => outcome,
            Err(err) => {
                eprintln!("teesh: could not read input: {err}");
                return 1;
            }
        };

        match outcome {
            ReadOutcome::Eof => return shell.vars().status(),
            ReadOutcome::Canceled => shell.set_status(130),
            ReadOutcome::Line(line) => {
                if let Err(err) = editor.sync_history() {
                    eprintln!("teesh: could not save history: {err}");
                }

                if let Some(code) = run_line(shell, &line) {
                    return code;
                }
            }
        }
    }
}

fn run_line(shell: &mut Shell, line: &str) -> Option<i32> {
    let program = match parse(line) {
        Ok(program) => program,
        Err(err) => {
            eprintln!("{}", format_parse_error(line, &err));
            shell.set_status(2);
            return None;
        }
    };

    let outcome = shell.eval_program(&program);

    if !outcome.stderr.is_empty() {
        eprint!("{}", outcome.stderr);
    }

    outcome.should_exit
}

fn format_parse_error(line: &str, err: &ParseError) -> String {
    format!("teesh: {}", format_error(line, err))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::execution::IoMode;
    use crate::shell::variables::Vars;

    fn strs(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| String::from(*s)).collect()
    }

    #[test]
    fn parses_cli_args_and_selects_mode() {
        let empty = parse_args(&[]).expect("empty");
        assert_eq!(empty, CliArgs::default());
        assert_eq!(select_mode(&empty, true), RunMode::Interactive);
        assert_eq!(select_mode(&empty, false), RunMode::NonInteractive);

        let cmd = parse_args(&strs(&["--no-config", "-c", "echo hi"])).expect("flags");
        assert!(cmd.safe_mode);
        assert_eq!(cmd.command.as_deref(), Some("echo hi"));
        assert_eq!(
            select_mode(&cmd, true),
            RunMode::Command(String::from("echo hi"))
        );

        let script =
            parse_args(&strs(&["demo.teesh", "--flag", "-c", "val"])).expect("script args");
        assert!(!script.safe_mode);
        assert_eq!(
            select_mode(&script, true),
            RunMode::Script {
                path: String::from("demo.teesh"),
                args: strs(&["--flag", "-c", "val"]),
            }
        );

        let dashed = parse_args(&strs(&["--no-config", "--", "-odd.teesh", "hi"])).expect("dashed");
        assert!(dashed.safe_mode);
        assert_eq!(
            select_mode(&dashed, false),
            RunMode::Script {
                path: String::from("-odd.teesh"),
                args: strs(&["hi"]),
            }
        );

        assert!(parse_args(&strs(&["-c"])).is_err());
        assert!(parse_args(&strs(&["-c", "a", "-c", "b"])).is_err());
        assert!(parse_args(&strs(&["-c", "a", "demo.teesh"])).is_err());
        assert!(parse_args(&strs(&["--bogus"])).is_err());
    }

    #[test]
    fn formats_single_and_multiline_parse_errors() {
        let input = "café 'unclosed";
        let err = parse(input).expect_err("should fail");
        assert_eq!(
            format_parse_error(input, &err),
            "teesh: syntax error at column 6: unterminated single quote"
        );

        let missing = "echo hi >";
        let err = parse(missing).expect_err("should fail");
        assert_eq!(
            format_parse_error(missing, &err),
            "teesh: syntax error at column 9: missing redirection target"
        );

        let multi = "echo ok\necho ${1bad}";
        let err = parse(multi).expect_err("should fail");
        assert_eq!(
            format_parse_error(multi, &err),
            "teesh: syntax error at line 2, column 6: invalid variable name"
        );
    }

    #[test]
    fn runs_lines_and_tracks_exit_and_parse_status() {
        let mut shell = Shell::with_state(Vars::new(), PathBuf::from("."), IoMode::Null);

        assert_eq!(run_line(&mut shell, "set x 42"), None);
        assert_eq!(shell.vars().status(), 0);

        assert_eq!(run_line(&mut shell, "echo 'bad"), None);
        assert_eq!(shell.vars().status(), 2);

        assert_eq!(run_line(&mut shell, "exit 9"), Some(9));
    }
}
