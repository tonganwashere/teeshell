use std::io::{self, IsTerminal};

use crossterm::cursor::Show;
use crossterm::event::DisableBracketedPaste;
use crossterm::execute;
use crossterm::terminal::disable_raw_mode;

pub fn is_interactive() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

pub fn restore_terminal() {
    if !is_interactive() {
        return;
    }

    let _ = execute!(io::stdout(), DisableBracketedPaste, Show);
    let _ = disable_raw_mode();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_terminal_is_safe_when_not_a_tty() {
        let _ = is_interactive();
        restore_terminal();
    }
}
