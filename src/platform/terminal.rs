use std::io::{self, IsTerminal};
use std::sync::atomic::{AtomicBool, Ordering};

use crossterm::cursor::Show;
use crossterm::event::{self as ct_event, DisableBracketedPaste, EnableBracketedPaste};
use crossterm::execute;
use crossterm::terminal::{self as ct_terminal, disable_raw_mode, enable_raw_mode};

static TERMINAL_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputEvent {
    Key(KeyEvent),
    Paste(String),
    Resize { cols: u16, rows: u16 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCode {
    Char(char),
    Enter,
    Tab,
    Backspace,
    Delete,
    Esc,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyModifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl KeyModifiers {
    pub const NONE: KeyModifiers = KeyModifiers {
        shift: false,
        ctrl: false,
        alt: false,
    };
}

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

pub fn terminal_size() -> io::Result<(u16, u16)> {
    ct_terminal::size()
}

pub fn read_event() -> io::Result<InputEvent> {
    loop {
        if let Some(event) = map_event(ct_event::read()?) {
            return Ok(event);
        }
    }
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

fn map_event(event: ct_event::Event) -> Option<InputEvent> {
    match event {
        ct_event::Event::Key(key) => map_key_event(key).map(InputEvent::Key),
        ct_event::Event::Paste(text) => Some(InputEvent::Paste(normalize_paste(text))),
        ct_event::Event::Resize(cols, rows) => Some(InputEvent::Resize { cols, rows }),
        _ => None,
    }
}

fn map_key_event(key: ct_event::KeyEvent) -> Option<KeyEvent> {
    if !matches!(
        key.kind,
        ct_event::KeyEventKind::Press | ct_event::KeyEventKind::Repeat
    ) {
        return None;
    }

    let mut modifiers = KeyModifiers {
        shift: key.modifiers.contains(ct_event::KeyModifiers::SHIFT),
        ctrl: key.modifiers.contains(ct_event::KeyModifiers::CONTROL),
        alt: key.modifiers.contains(ct_event::KeyModifiers::ALT),
    };

    let code = match key.code {
        ct_event::KeyCode::Char(ch) => KeyCode::Char(ch),
        ct_event::KeyCode::Enter => KeyCode::Enter,
        ct_event::KeyCode::Tab => KeyCode::Tab,
        ct_event::KeyCode::BackTab => {
            modifiers.shift = true;
            KeyCode::Tab
        }
        ct_event::KeyCode::Backspace => KeyCode::Backspace,
        ct_event::KeyCode::Delete => KeyCode::Delete,
        ct_event::KeyCode::Esc => KeyCode::Esc,
        ct_event::KeyCode::Left => KeyCode::Left,
        ct_event::KeyCode::Right => KeyCode::Right,
        ct_event::KeyCode::Up => KeyCode::Up,
        ct_event::KeyCode::Down => KeyCode::Down,
        ct_event::KeyCode::Home => KeyCode::Home,
        ct_event::KeyCode::End => KeyCode::End,
        ct_event::KeyCode::PageUp => KeyCode::PageUp,
        ct_event::KeyCode::PageDown => KeyCode::PageDown,
        _ => return None,
    };

    Some(KeyEvent { code, modifiers })
}

fn normalize_paste(text: String) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ct_key(
        code: ct_event::KeyCode,
        modifiers: ct_event::KeyModifiers,
        kind: ct_event::KeyEventKind,
    ) -> ct_event::Event {
        let mut ev = ct_event::KeyEvent::new(code, modifiers);
        ev.kind = kind;
        ct_event::Event::Key(ev)
    }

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

    #[test]
    fn maps_press_and_repeat_keys_and_ignores_release() {
        let ctrl_c = ct_key(
            ct_event::KeyCode::Char('c'),
            ct_event::KeyModifiers::CONTROL,
            ct_event::KeyEventKind::Press,
        );
        assert_eq!(
            map_event(ctrl_c),
            Some(InputEvent::Key(KeyEvent {
                code: KeyCode::Char('c'),
                modifiers: KeyModifiers {
                    ctrl: true,
                    ..KeyModifiers::NONE
                },
            }))
        );

        let held_left = ct_key(
            ct_event::KeyCode::Left,
            ct_event::KeyModifiers::NONE,
            ct_event::KeyEventKind::Repeat,
        );
        assert_eq!(
            map_event(held_left),
            Some(InputEvent::Key(KeyEvent {
                code: KeyCode::Left,
                modifiers: KeyModifiers::NONE,
            }))
        );

        let release = ct_key(
            ct_event::KeyCode::Char('a'),
            ct_event::KeyModifiers::NONE,
            ct_event::KeyEventKind::Release,
        );
        assert_eq!(map_event(release), None);
    }

    #[test]
    fn normalizes_backtab_paste_and_resize() {
        let backtab = ct_key(
            ct_event::KeyCode::BackTab,
            ct_event::KeyModifiers::NONE,
            ct_event::KeyEventKind::Press,
        );
        assert_eq!(
            map_event(backtab),
            Some(InputEvent::Key(KeyEvent {
                code: KeyCode::Tab,
                modifiers: KeyModifiers {
                    shift: true,
                    ..KeyModifiers::NONE
                },
            }))
        );

        let paste = ct_event::Event::Paste(String::from("a\r\nb\rc"));
        assert_eq!(
            map_event(paste),
            Some(InputEvent::Paste(String::from("a\nb\nc")))
        );

        let resize = ct_event::Event::Resize(120, 40);
        assert_eq!(
            map_event(resize),
            Some(InputEvent::Resize {
                cols: 120,
                rows: 40
            })
        );

        assert_eq!(map_event(ct_event::Event::FocusGained), None);
    }
}
