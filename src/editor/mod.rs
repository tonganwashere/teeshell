pub mod buffer;
pub mod keybindings;
pub mod renderer;

use std::io;

use crate::editor::buffer::{Buffer, Motion};
use crate::editor::keybindings::{Action, EditorState, resolve};
use crate::editor::renderer::{Renderer, build_frame};
use crate::parser;
use crate::platform::terminal::Terminal;

const CONTINUATION_PROMPT: &str = "... ";

#[derive(Debug, PartialEq, Eq)]
pub enum ReadOutcome {
    Line(String),
    Canceled,
    Eof,
}

#[derive(Debug, Default)]
pub struct Editor {
    clipboard: String,
}

impl Editor {
    pub fn new() -> Editor {
        Editor::default()
    }

    pub fn read_line(&mut self, term: &mut dyn Terminal, prompt: &str) -> io::Result<ReadOutcome> {
        let mut buf = Buffer::new();
        let mut renderer = Renderer::new();
        let (mut cols, _) = term.size()?;

        renderer.render(term, build_frame(prompt, CONTINUATION_PROMPT, &buf, cols))?;

        loop {
            let event = term.read_event()?;
            let state = EditorState {
                has_selection: buf.selection().is_some(),
                buffer_empty: buf.is_empty(),
                in_search: false,
            };

            match resolve(event, state) {
                Action::InsertChar(ch) => buf.insert_char(ch),
                Action::InsertNewline => buf.insert_char('\n'),
                Action::Paste(text) => buf.insert_str(&text),
                Action::Backspace => {
                    buf.backspace();
                }
                Action::Delete => {
                    buf.delete();
                }
                Action::DeleteWordLeft => {
                    buf.delete_word_left();
                }
                Action::DeleteWordRight => {
                    buf.delete_word_right();
                }
                Action::Move(motion) => apply_move(&mut buf, motion),
                Action::Select(motion) => {
                    buf.select(motion);
                }
                Action::Undo => {
                    buf.undo();
                }
                Action::Redo => {
                    buf.redo();
                }
                Action::Copy => {
                    if let Some(selected) = buf.selected_text() {
                        self.clipboard = String::from(selected);
                        buf.clear_selection();
                    }
                }
                Action::Cut => {
                    if let Some(cut) = buf.cut_selection() {
                        self.clipboard = cut;
                    }
                }
                Action::PasteClipboard => buf.insert_str(&self.clipboard),
                Action::Escape => {
                    buf.clear_selection();
                }
                Action::ClearScreen => renderer.clear_screen(term)?,
                Action::Resize { cols: new_cols, .. } => {
                    cols = new_cols;
                    renderer.invalidate();
                }
                Action::SubmitOrNewline => {
                    if parser::is_incomplete(buf.text()) {
                        buf.insert_char('\n');
                    } else {
                        if buf.clear_selection() {
                            renderer.render(
                                term,
                                build_frame(prompt, CONTINUATION_PROMPT, &buf, cols),
                            )?;
                        }

                        renderer.finish(term)?;
                        return Ok(ReadOutcome::Line(String::from(buf.text())));
                    }
                }
                Action::CancelLine => {
                    renderer.finish(term)?;
                    return Ok(ReadOutcome::Canceled);
                }
                Action::Exit => {
                    renderer.finish(term)?;
                    return Ok(ReadOutcome::Eof);
                }
                Action::StartSearch
                | Action::SearchNext
                | Action::SearchAccept
                | Action::SearchCancel
                | Action::Noop => {}
            }

            renderer.render(term, build_frame(prompt, CONTINUATION_PROMPT, &buf, cols))?;
        }
    }
}

fn apply_move(buf: &mut Buffer, motion: Motion) {
    match motion {
        Motion::Left => {
            buf.move_left();
        }
        Motion::Right => {
            buf.move_right();
        }
        Motion::LineStart => buf.move_line_start(),
        Motion::LineEnd => buf.move_line_end(),
        Motion::WordLeft => {
            buf.move_word_left();
        }
        Motion::WordRight => {
            buf.move_word_right();
        }
        Motion::Up => {
            buf.move_up();
        }
        Motion::Down => {
            buf.move_down();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::platform::terminal::{InputEvent, KeyCode, KeyEvent, KeyModifiers, TermOp};

    struct ScriptedTerminal {
        events: VecDeque<InputEvent>,
        draws: Vec<Vec<TermOp>>,
        cols: u16,
    }

    impl ScriptedTerminal {
        fn new(events: Vec<InputEvent>) -> ScriptedTerminal {
            ScriptedTerminal {
                events: VecDeque::from(events),
                draws: Vec::new(),
                cols: 80,
            }
        }
    }

    impl Terminal for ScriptedTerminal {
        fn size(&self) -> io::Result<(u16, u16)> {
            Ok((self.cols, 24))
        }

        fn read_event(&mut self) -> io::Result<InputEvent> {
            self.events
                .pop_front()
                .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "no more events"))
        }

        fn draw(&mut self, ops: &[TermOp]) -> io::Result<()> {
            self.draws.push(ops.to_vec());
            Ok(())
        }
    }

    fn key(code: KeyCode, modifiers: KeyModifiers) -> InputEvent {
        InputEvent::Key(KeyEvent { code, modifiers })
    }

    fn plain(ch: char) -> InputEvent {
        key(KeyCode::Char(ch), KeyModifiers::NONE)
    }

    fn ctrl(ch: char) -> InputEvent {
        key(
            KeyCode::Char(ch),
            KeyModifiers {
                ctrl: true,
                ..KeyModifiers::NONE
            },
        )
    }

    #[test]
    fn edits_pastes_undoes_and_submits_multiline_line() {
        let mut events: Vec<InputEvent> = "echo 'hi".chars().map(plain).collect();
        events.extend([
            key(KeyCode::Enter, KeyModifiers::NONE),
            InputEvent::Paste(String::from("there'")),
            plain('!'),
            ctrl('z'),
            key(KeyCode::Enter, KeyModifiers::NONE),
        ]);

        let mut term = ScriptedTerminal::new(events);
        let mut editor = Editor::new();

        let out = editor.read_line(&mut term, "teesh> ").expect("read line");
        assert_eq!(out, ReadOutcome::Line(String::from("echo 'hi\nthere'")));
    }

    #[test]
    fn copies_cuts_pastes_and_persists_clipboard_across_prompts() {
        let ctrl_shift = KeyModifiers {
            ctrl: true,
            shift: true,
            alt: false,
        };

        let mut first: Vec<InputEvent> = "echo hi".chars().map(plain).collect();
        first.extend([key(KeyCode::Left, ctrl_shift), ctrl('c'), ctrl('c')]);

        let mut term = ScriptedTerminal::new(first);
        let mut editor = Editor::new();
        assert_eq!(
            editor.read_line(&mut term, "teesh> ").expect("cancel"),
            ReadOutcome::Canceled
        );

        let second = vec![
            ctrl('v'),
            plain('!'),
            key(KeyCode::Left, ctrl_shift),
            ctrl('x'),
            ctrl('v'),
            key(KeyCode::Enter, KeyModifiers::NONE),
        ];
        let mut term2 = ScriptedTerminal::new(second);
        assert_eq!(
            editor.read_line(&mut term2, "teesh> ").expect("paste"),
            ReadOutcome::Line(String::from("hi!"))
        );
    }

    #[test]
    fn handles_eof_clear_screen_delete_and_resize() {
        let mut eof_term = ScriptedTerminal::new(vec![ctrl('d')]);
        let mut editor = Editor::new();
        assert_eq!(
            editor.read_line(&mut eof_term, "teesh> ").expect("eof"),
            ReadOutcome::Eof
        );

        let events = vec![
            plain('a'),
            plain('b'),
            key(KeyCode::Left, KeyModifiers::NONE),
            ctrl('d'),
            ctrl('l'),
            InputEvent::Resize { cols: 40, rows: 10 },
            key(KeyCode::Enter, KeyModifiers::NONE),
        ];
        let mut term = ScriptedTerminal::new(events);
        assert_eq!(
            editor.read_line(&mut term, "teesh> ").expect("line"),
            ReadOutcome::Line(String::from("a"))
        );
        assert!(
            term.draws
                .iter()
                .any(|ops| ops.contains(&TermOp::ClearScreen))
        );
    }
}
