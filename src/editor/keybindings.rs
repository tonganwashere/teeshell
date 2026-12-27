use crate::editor::buffer::Motion;
use crate::platform::terminal::{InputEvent, KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EditorState {
    pub has_selection: bool,
    pub buffer_empty: bool,
    pub in_search: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    InsertChar(char),
    InsertNewline,
    Paste(String),
    Backspace,
    Delete,
    DeleteWordLeft,
    DeleteWordRight,
    Move(Motion),
    Select(Motion),
    Undo,
    Redo,
    Copy,
    Cut,
    PasteClipboard,
    SubmitOrNewline,
    CancelLine,
    Exit,
    ClearScreen,
    Escape,
    StartSearch,
    SearchNext,
    SearchAccept,
    SearchCancel,
    Resize { cols: u16, rows: u16 },
    Noop,
}

pub fn resolve(event: InputEvent, state: EditorState) -> Action {
    match event {
        InputEvent::Resize { cols, rows } => Action::Resize { cols, rows },
        InputEvent::Paste(text) => Action::Paste(text),
        InputEvent::Key(key) if state.in_search => resolve_search_key(key),
        InputEvent::Key(key) => resolve_normal_key(key, state),
    }
}

fn resolve_search_key(key: KeyEvent) -> Action {
    let m = key.modifiers;

    match key.code {
        KeyCode::Esc => Action::SearchCancel,
        KeyCode::Enter => Action::SearchAccept,
        KeyCode::Backspace => Action::Backspace,
        KeyCode::Char(ch) if m.ctrl && !m.alt => match ch.to_ascii_lowercase() {
            'r' => Action::SearchNext,
            'c' => Action::SearchCancel,
            _ => Action::Noop,
        },
        KeyCode::Char(ch) if !m.ctrl && !m.alt && !ch.is_control() => Action::InsertChar(ch),
        _ => Action::Noop,
    }
}

fn resolve_normal_key(key: KeyEvent, state: EditorState) -> Action {
    let m = key.modifiers;

    match key.code {
        KeyCode::Enter if m.alt && !m.ctrl => Action::InsertNewline,
        KeyCode::Enter if !m.ctrl && !m.alt => Action::SubmitOrNewline,
        KeyCode::Esc => Action::Escape,
        KeyCode::Backspace if m.ctrl || m.alt => Action::DeleteWordLeft,
        KeyCode::Backspace => Action::Backspace,
        KeyCode::Delete if m.ctrl || m.alt => Action::DeleteWordRight,
        KeyCode::Delete => Action::Delete,
        KeyCode::Left => motion_action(
            if m.ctrl || m.alt {
                Motion::WordLeft
            } else {
                Motion::Left
            },
            m.shift,
        ),
        KeyCode::Right => motion_action(
            if m.ctrl || m.alt {
                Motion::WordRight
            } else {
                Motion::Right
            },
            m.shift,
        ),
        KeyCode::Up if !m.ctrl && !m.alt => motion_action(Motion::Up, m.shift),
        KeyCode::Down if !m.ctrl && !m.alt => motion_action(Motion::Down, m.shift),
        KeyCode::Home if !m.ctrl && !m.alt => motion_action(Motion::LineStart, m.shift),
        KeyCode::End if !m.ctrl && !m.alt => motion_action(Motion::LineEnd, m.shift),
        KeyCode::Char(ch) => resolve_char_key(ch, m, state),
        _ => Action::Noop,
    }
}

fn resolve_char_key(ch: char, m: KeyModifiers, state: EditorState) -> Action {
    if m.ctrl && !m.alt {
        return match ch.to_ascii_lowercase() {
            'a' if !m.shift => Action::Move(Motion::LineStart),
            'e' if !m.shift => Action::Move(Motion::LineEnd),
            'c' => {
                if state.has_selection {
                    Action::Copy
                } else {
                    Action::CancelLine
                }
            }
            'x' => Action::Cut,
            'v' => Action::PasteClipboard,
            'd' => {
                if state.buffer_empty {
                    Action::Exit
                } else {
                    Action::Delete
                }
            }
            'w' => Action::DeleteWordLeft,
            'z' if m.shift => Action::Redo,
            'z' => Action::Undo,
            'y' => Action::Redo,
            'l' => Action::ClearScreen,
            'r' => Action::StartSearch,
            _ => Action::Noop,
        };
    }

    if m.alt && !m.ctrl {
        return match ch.to_ascii_lowercase() {
            'd' => Action::DeleteWordRight,
            _ => Action::Noop,
        };
    }

    if !m.ctrl && !m.alt && !ch.is_control() {
        return Action::InsertChar(ch);
    }

    Action::Noop
}

fn motion_action(motion: Motion, select: bool) -> Action {
    if select {
        Action::Select(motion)
    } else {
        Action::Move(motion)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> InputEvent {
        InputEvent::Key(KeyEvent { code, modifiers })
    }

    fn ctrl() -> KeyModifiers {
        KeyModifiers {
            ctrl: true,
            ..KeyModifiers::NONE
        }
    }

    fn alt() -> KeyModifiers {
        KeyModifiers {
            alt: true,
            ..KeyModifiers::NONE
        }
    }

    fn shift() -> KeyModifiers {
        KeyModifiers {
            shift: true,
            ..KeyModifiers::NONE
        }
    }

    #[test]
    fn maps_typing_paste_and_editing_keys() {
        let state = EditorState::default();

        assert_eq!(
            resolve(key(KeyCode::Char('a'), KeyModifiers::NONE), state),
            Action::InsertChar('a')
        );
        assert_eq!(
            resolve(key(KeyCode::Char('A'), shift()), state),
            Action::InsertChar('A')
        );
        assert_eq!(
            resolve(key(KeyCode::Char('\0'), KeyModifiers::NONE), state),
            Action::Noop
        );
        assert_eq!(
            resolve(key(KeyCode::Enter, KeyModifiers::NONE), state),
            Action::SubmitOrNewline
        );
        assert_eq!(
            resolve(key(KeyCode::Enter, alt()), state),
            Action::InsertNewline
        );
        assert_eq!(
            resolve(key(KeyCode::Backspace, KeyModifiers::NONE), state),
            Action::Backspace
        );
        assert_eq!(
            resolve(key(KeyCode::Backspace, ctrl()), state),
            Action::DeleteWordLeft
        );
        assert_eq!(
            resolve(key(KeyCode::Backspace, alt()), state),
            Action::DeleteWordLeft
        );
        assert_eq!(
            resolve(key(KeyCode::Char('w'), ctrl()), state),
            Action::DeleteWordLeft
        );
        assert_eq!(
            resolve(key(KeyCode::Delete, ctrl()), state),
            Action::DeleteWordRight
        );
        assert_eq!(
            resolve(key(KeyCode::Char('d'), alt()), state),
            Action::DeleteWordRight
        );
        assert_eq!(
            resolve(InputEvent::Paste(String::from("hi")), state),
            Action::Paste(String::from("hi"))
        );
        assert_eq!(
            resolve(InputEvent::Resize { cols: 80, rows: 24 }, state),
            Action::Resize { cols: 80, rows: 24 }
        );
    }

    #[test]
    fn maps_motion_and_selection_keys() {
        let state = EditorState::default();
        let ctrl_shift = KeyModifiers {
            ctrl: true,
            shift: true,
            alt: false,
        };

        assert_eq!(
            resolve(key(KeyCode::Left, KeyModifiers::NONE), state),
            Action::Move(Motion::Left)
        );
        assert_eq!(
            resolve(key(KeyCode::Left, ctrl()), state),
            Action::Move(Motion::WordLeft)
        );
        assert_eq!(
            resolve(key(KeyCode::Right, alt()), state),
            Action::Move(Motion::WordRight)
        );
        assert_eq!(
            resolve(key(KeyCode::Right, ctrl_shift), state),
            Action::Select(Motion::WordRight)
        );
        assert_eq!(
            resolve(key(KeyCode::Home, shift()), state),
            Action::Select(Motion::LineStart)
        );
        assert_eq!(
            resolve(key(KeyCode::Char('a'), ctrl()), state),
            Action::Move(Motion::LineStart)
        );
        assert_eq!(
            resolve(key(KeyCode::Char('e'), ctrl()), state),
            Action::Move(Motion::LineEnd)
        );
        assert_eq!(
            resolve(key(KeyCode::Up, shift()), state),
            Action::Select(Motion::Up)
        );
    }

    #[test]
    fn maps_stateful_and_clipboard_keys() {
        let empty = EditorState {
            has_selection: false,
            buffer_empty: true,
            in_search: false,
        };
        let selected = EditorState {
            has_selection: true,
            buffer_empty: false,
            in_search: false,
        };
        let ctrl_shift = KeyModifiers {
            ctrl: true,
            shift: true,
            alt: false,
        };

        assert_eq!(
            resolve(key(KeyCode::Char('c'), ctrl()), empty),
            Action::CancelLine
        );
        assert_eq!(
            resolve(key(KeyCode::Char('c'), ctrl()), selected),
            Action::Copy
        );
        assert_eq!(
            resolve(key(KeyCode::Char('d'), ctrl()), empty),
            Action::Exit
        );
        assert_eq!(
            resolve(key(KeyCode::Char('d'), ctrl()), selected),
            Action::Delete
        );
        assert_eq!(
            resolve(key(KeyCode::Char('x'), ctrl()), selected),
            Action::Cut
        );
        assert_eq!(
            resolve(key(KeyCode::Char('v'), ctrl()), empty),
            Action::PasteClipboard
        );
        assert_eq!(
            resolve(key(KeyCode::Char('z'), ctrl()), empty),
            Action::Undo
        );
        assert_eq!(
            resolve(key(KeyCode::Char('y'), ctrl()), empty),
            Action::Redo
        );
        assert_eq!(
            resolve(key(KeyCode::Char('Z'), ctrl_shift), empty),
            Action::Redo
        );
        assert_eq!(
            resolve(key(KeyCode::Char('l'), ctrl()), empty),
            Action::ClearScreen
        );
        assert_eq!(
            resolve(key(KeyCode::Char('r'), ctrl()), empty),
            Action::StartSearch
        );
        assert_eq!(
            resolve(key(KeyCode::Esc, KeyModifiers::NONE), selected),
            Action::Escape
        );
    }

    #[test]
    fn maps_search_mode_keys() {
        let search = EditorState {
            in_search: true,
            ..EditorState::default()
        };

        assert_eq!(
            resolve(key(KeyCode::Char('r'), ctrl()), search),
            Action::SearchNext
        );
        assert_eq!(
            resolve(key(KeyCode::Enter, KeyModifiers::NONE), search),
            Action::SearchAccept
        );
        assert_eq!(
            resolve(key(KeyCode::Esc, KeyModifiers::NONE), search),
            Action::SearchCancel
        );
        assert_eq!(
            resolve(key(KeyCode::Char('c'), ctrl()), search),
            Action::SearchCancel
        );
        assert_eq!(
            resolve(key(KeyCode::Char('g'), KeyModifiers::NONE), search),
            Action::InsertChar('g')
        );
        assert_eq!(
            resolve(key(KeyCode::Backspace, KeyModifiers::NONE), search),
            Action::Backspace
        );
        assert_eq!(
            resolve(
                InputEvent::Resize {
                    cols: 100,
                    rows: 30
                },
                search
            ),
            Action::Resize {
                cols: 100,
                rows: 30
            }
        );
    }
}
