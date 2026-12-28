use std::env;
use std::io;
use std::panic;

use crate::config::{self, Config};
use crate::editor::{Editor, ReadOutcome};
use crate::history::file::FileHistoryStore;
use crate::history::{History, HistoryStore};
use crate::parser::lexer::LexErrorKind;
use crate::parser::{ParseError, ParseErrorKind, parse};
use crate::platform;
use crate::platform::terminal::{CrosstermTerminal, TerminalGuard};
use crate::shell::evaluator::Shell;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CliArgs {
    pub safe_mode: bool,
    pub command: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum RunMode {
    Command(String),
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
    let (mut history, mut store) = init_history(&config, args.safe_mode, &mode);

    run_init_script(args.safe_mode, &mut shell);

    match mode {
        RunMode::Command(cmd) => match run_line(&mut shell, &cmd) {
            Some(code) => code,
            None => shell.vars().status(),
        },
        RunMode::NonInteractive => run_non_interactive(&mut shell),
        RunMode::Interactive => run_interactive(&mut shell, &config, &mut history, store.as_mut()),
    }
}

pub fn parse_args(args: &[String]) -> Result<CliArgs, String> {
    let mut out = CliArgs::default();
    let mut idx = 0;

    while idx < args.len() {
        match args[idx].as_str() {
            "--no-config" => {
                out.safe_mode = true;
                idx += 1;
            }
            "-c" => {
                let Some(cmd) = args.get(idx + 1) else {
                    return Err(String::from("-c requires a command"));
                };

                out.command = Some(cmd.clone());
                idx += 2;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    Ok(out)
}

fn select_mode(args: &CliArgs, interactive_tty: bool) -> RunMode {
    if let Some(cmd) = &args.command {
        return RunMode::Command(cmd.clone());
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

fn init_history(
    config: &Config,
    safe_mode: bool,
    mode: &RunMode,
) -> (History, Option<FileHistoryStore>) {
    let filter = config.history.privacy_filter();

    if safe_mode || !config.history.enabled || *mode != RunMode::Interactive {
        return (History::new(filter), None);
    }

    let Some(path) = platform::history_file_path() else {
        return (History::new(filter), None);
    };

    let store = FileHistoryStore::new(path);

    match History::load_from(&store, filter.clone()) {
        Ok(history) => (history, Some(store)),
        Err(err) => {
            eprintln!("teesh: could not load history: {err}");
            (History::new(filter), Some(store))
        }
    }
}

fn run_init_script(_safe_mode: bool, _shell: &mut Shell) {}

fn run_non_interactive(shell: &mut Shell) -> i32 {
    loop {
        let mut line = String::new();

        match io::stdin().read_line(&mut line) {
            Ok(0) => return shell.vars().status(),
            Ok(_) => {}
            Err(err) => {
                eprintln!("teesh: could not read input: {err}");
                return 1;
            }
        }

        if let Some(code) = run_line(shell, &line) {
            return code;
        }
    }
}

fn run_interactive(
    shell: &mut Shell,
    config: &Config,
    history: &mut History,
    mut store: Option<&mut FileHistoryStore>,
) -> i32 {
    let mut editor = Editor::new();
    let mut term = CrosstermTerminal;

    loop {
        let outcome = {
            // drop raw-mode guard before running external commands
            let _guard = match TerminalGuard::enter() {
                Ok(guard) => guard,
                Err(err) => {
                    eprintln!("teesh: could not enable terminal raw mode: {err}");
                    return 1;
                }
            };

            match editor.read_line(&mut term, &config.prompt.text, history) {
                Ok(outcome) => outcome,
                Err(err) => {
                    eprintln!("teesh: could not read input: {err}");
                    return 1;
                }
            }
        };

        match outcome {
            ReadOutcome::Eof => return shell.vars().status(),
            ReadOutcome::Canceled => shell.set_status(130),
            ReadOutcome::Line(line) => {
                if config.history.enabled {
                    let store_ref = store.as_deref_mut().map(|s| s as &mut dyn HistoryStore);

                    if let Err(err) = history.record(&line, store_ref) {
                        eprintln!("teesh: could not save history: {err}");
                    }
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
    let prefix = line.get(..err.pos).unwrap_or(line);
    let line_num = prefix.matches('\n').count() + 1;
    let last_line = match prefix.rfind('\n') {
        Some(idx) => &prefix[idx + 1..],
        None => prefix,
    };
    let col = last_line.chars().count() + 1;

    let location = if line_num == 1 {
        format!("column {col}")
    } else {
        format!("line {line_num}, column {col}")
    };

    let detail = match &err.kind {
        ParseErrorKind::UnexpectedToken => "unexpected token",
        ParseErrorKind::UnexpectedEnd => "unexpected end of input",
        ParseErrorKind::MissingRedirectTarget => "missing redirection target",
        ParseErrorKind::Lex(LexErrorKind::TrailingBackslash) => "trailing backslash",
        ParseErrorKind::Lex(LexErrorKind::UnterminatedSingleQuote) => "unterminated single quote",
        ParseErrorKind::Lex(LexErrorKind::UnterminatedDoubleQuote) => "unterminated double quote",
        ParseErrorKind::Lex(LexErrorKind::UnterminatedVariable) => "unterminated variable",
        ParseErrorKind::Lex(LexErrorKind::InvalidVariable) => "invalid variable name",
        ParseErrorKind::Lex(LexErrorKind::UnterminatedSubst) => "unterminated command substitution",
        ParseErrorKind::Lex(LexErrorKind::NestingTooDeep) => {
            "command substitution nested too deeply"
        }
        ParseErrorKind::Lex(LexErrorKind::InvalidRedirect) => "invalid redirection",
    };

    format!("teesh: syntax error at {location}: {detail}")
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

        assert!(parse_args(&strs(&["-c"])).is_err());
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
