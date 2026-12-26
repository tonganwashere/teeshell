use std::io::{self, Write};
use std::panic;
use std::process;

#[cfg(unix)]
use std::ffi::c_int;

#[cfg(unix)]
use nix::sys::signal::{SaFlags, SigAction, SigHandler, SigSet, Signal, sigaction};

use teeshell::parser::lexer::LexErrorKind;
use teeshell::parser::{ParseError, ParseErrorKind, parse};
use teeshell::shell::evaluator::Shell;

#[cfg(unix)]
extern "C" fn handle_sigint(_: c_int) {}

#[cfg(unix)]
fn setup_signals() {
    let action = SigAction::new(
        SigHandler::Handler(handle_sigint),
        SaFlags::empty(),
        SigSet::empty(),
    );

    // caught handler resets to SIG_DFL in children on exec
    unsafe {
        let _ = sigaction(Signal::SIGINT, &action);
    }
}

#[cfg(not(unix))]
fn setup_signals() {}

fn main() {
    panic::set_hook(Box::new(|info| {
        eprintln!("teesh: internal error: {info}");
    }));

    setup_signals();

    let mut shell = Shell::new();

    loop {
        print!("teesh> ");

        if let Err(error) = io::stdout().flush() {
            eprintln!("could not show prompt: {error}");
            process::exit(1);
        }

        let mut line = String::new();

        match io::stdin().read_line(&mut line) {
            Ok(0) => {
                println!();
                process::exit(shell.vars().status());
            }
            Ok(_) => {}
            Err(error) => {
                eprintln!("could not read input: {error}");
                process::exit(1);
            }
        }

        if let Some(code) = run_line(&mut shell, &line) {
            process::exit(code);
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
    let col = match line.get(..err.pos) {
        Some(prefix) => prefix.chars().count() + 1,
        None => err.pos + 1,
    };

    let detail = match &err.kind {
        ParseErrorKind::UnexpectedToken => "unexpected token",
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

    format!("teesh: syntax error at column {col}: {detail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_parse_errors_with_utf8_column() {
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
    }
}
