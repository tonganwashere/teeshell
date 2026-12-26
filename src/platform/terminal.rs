use std::io::{self, IsTerminal};
use std::sync::atomic::{AtomicBool, Ordering};

use crossterm::cursor::Show;
use crossterm::event::{DisableBracketedPaste, EnableBracketedPaste};
use crossterm::execute;
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};

static TERMINAL_ACTIVE: AtomicBool = AtomicBool::new(false);

pub struct TerminalGuard(());

impl TerminalGuard {
    pub fn enter() -> io::Result<TerminalGuard> {
        if TERMINAL_ACTIVE.swap(true, Ordering::SeqCst) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "terminal raw mode already active",
            ));
        }

        if let Err(err) = enable_raw_mode() {
            TERMINAL_ACTIVE.store(false, Ordering::SeqCst);
            return Err(err);
        }

        if let Err(err) = execute!(io::stdout(), EnableBracketedPaste) {
            restore_terminal();
            return Err(err);
        }

        Ok(TerminalGuard(()))
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

pub fn is_interactive() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

pub fn restore_terminal() {
    restore_with(&TERMINAL_ACTIVE, || {
        let _ = execute!(io::stdout(), DisableBracketedPaste, Show);
        let _ = disable_raw_mode();
    });
}

fn restore_with(active: &AtomicBool, cleanup: impl FnOnce()) -> bool {
    if active.swap(false, Ordering::SeqCst) {
        cleanup();
        return true;
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_runs_cleanup_at_most_once() {
        let active = AtomicBool::new(false);
        let mut runs = 0;

        assert!(!restore_with(&active, || runs += 1));
        assert_eq!(runs, 0);

        active.store(true, Ordering::SeqCst);

        assert!(restore_with(&active, || runs += 1));
        assert_eq!(runs, 1);

        assert!(!restore_with(&active, || runs += 1));
        assert_eq!(runs, 1);
    }

    #[test]
    fn restore_terminal_is_safe_when_inactive() {
        let _ = is_interactive();
        restore_terminal();
    }
}
