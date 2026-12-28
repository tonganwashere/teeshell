pub mod buffer;
pub mod keybindings;
pub mod reedline_adapter;
pub mod renderer;

use std::io;

use crate::editor::buffer::{Buffer, Motion};
use crate::editor::keybindings::{Action, EditorState, resolve};
use crate::editor::renderer::{Frame, Renderer, build_frame, build_search_frame};
use crate::history::History;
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

struct SearchState {
    query: Buffer,
    saved_text: String,
    skip: usize,
}

impl Editor {
    pub fn new() -> Editor {
        Editor::default()
    }

    pub fn read_line(
        &mut self,
        term: &mut dyn Terminal,
        prompt: &str,
        history: &mut History,
    ) -> io::Result<ReadOutcome> {
        let mut buf = Buffer::new();
        let mut renderer = Renderer::new();
        let mut search: Option<SearchState> = None;
        let (mut cols, _) = term.size()?;

        history.reset_nav();
        renderer.render(term, current_frame(prompt, &buf, &search, history, cols))?;

        loop {
            let event = term.read_event()?;
            let state = EditorState {
                has_selection: buf.selection().is_some(),
                buffer_empty: buf.is_empty(),
                in_search: search.is_some(),
            };

            let action = resolve(event, state);

            if let Some(active) = search.as_mut() {
                match action {
                    Action::InsertChar(ch) => {
                        active.query.insert_char(ch);
                        active.skip = 0;
                    }
                    Action::Paste(text) => {
                        active.query.insert_str(&text.replace('\n', " "));
                        active.skip = 0;
                    }
                    Action::Backspace => {
                        active.query.backspace();
                        active.skip = 0;
                    }
                    Action::SearchNext => {
                        if history
                            .search_back(active.query.text(), active.skip + 1)
                            .is_some()
                        {
                            active.skip += 1;
                        } else {
                            active.skip = 0;
                        }
                    }
                    Action::SearchAccept => {
                        let accepted = history
                            .search_back(active.query.text(), active.skip)
                            .map(String::from);

                        match accepted {
                            Some(cmd) => buf.set_text(&cmd),
                            None => buf.set_text(&active.saved_text),
                        }

                        search = None;
                    }
                    Action::SearchCancel => {
                        buf.set_text(&active.saved_text);
                        search = None;
                    }
                    Action::Resize { cols: new_cols, .. } => {
                        cols = new_cols;
                        renderer.invalidate();
                    }
                    _ => {}
                }

                renderer.render(term, current_frame(prompt, &buf, &search, history, cols))?;
                continue;
            }

            match action {
                Action::InsertChar(ch) => {
                    history.reset_nav();
                    buf.insert_char(ch);
                }
                Action::InsertNewline => {
                    history.reset_nav();
                    buf.insert_char('\n');
                }
                Action::Paste(text) => {
                    history.reset_nav();
                    buf.insert_str(&text);
                }
                Action::Backspace => {
                    history.reset_nav();
                    buf.backspace();
                }
                Action::Delete => {
                    history.reset_nav();
                    buf.delete();
                }
                Action::DeleteWordLeft => {
                    history.reset_nav();
                    buf.delete_word_left();
                }
                Action::DeleteWordRight => {
                    history.reset_nav();
                    buf.delete_word_right();
                }
                Action::Move(motion) => apply_move(&mut buf, motion, history),
                Action::Select(motion) => {
                    buf.select(motion);
                }
                Action::Undo => {
                    history.reset_nav();
                    buf.undo();
                }
                Action::Redo => {
                    history.reset_nav();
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
                        history.reset_nav();
                        self.clipboard = cut;
                    }
                }
                Action::PasteClipboard => {
                    if !self.clipboard.is_empty() {
                        history.reset_nav();
                        buf.insert_str(&self.clipboard);
                    }
                }
                Action::Escape => {
                    buf.clear_selection();
                }
                Action::ClearScreen => renderer.clear_screen(term)?,
                Action::Resize { cols: new_cols, .. } => {
                    cols = new_cols;
                    renderer.invalidate();
                }
                Action::StartSearch => {
                    history.reset_nav();
                    search = Some(SearchState {
                        query: Buffer::new(),
                        saved_text: String::from(buf.text()),
                        skip: 0,
                    });
                }
                Action::SubmitOrNewline => {
                    if parser::is_incomplete(buf.text()) {
                        history.reset_nav();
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
                Action::SearchNext | Action::SearchAccept | Action::SearchCancel | Action::Noop => {
                }
            }

            renderer.render(term, current_frame(prompt, &buf, &search, history, cols))?;
        }
    }
}

fn current_frame(
    prompt: &str,
    buf: &Buffer,
    search: &Option<SearchState>,
    history: &History,
    cols: u16,
) -> Frame {
    if let Some(active) = search {
        let matched = history.search_back(active.query.text(), active.skip);
        return build_search_frame(&active.query, matched, cols);
    }

    build_frame(prompt, CONTINUATION_PROMPT, buf, cols)
}

fn apply_move(buf: &mut Buffer, motion: Motion, history: &mut History) {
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
            if !buf.move_up()
                && let Some(entry) = history.older(buf.text())
            {
                buf.set_text(entry);
            }
        }
        Motion::Down => {
            if !buf.move_down()
                && let Some(entry) = history.newer()
            {
                buf.set_text(entry);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::history::{HistoryEntry, PrivacyFilter};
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

    fn seeded_history(cmds: &[&str]) -> History {
        let entries = cmds
            .iter()
            .enumerate()
            .map(|(i, cmd)| HistoryEntry {
                timestamp: i as u64 + 1,
                command: String::from(*cmd),
            })
            .collect();

        History::from_entries(entries, PrivacyFilter::default())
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
        let mut history = History::default();

        let out = editor
            .read_line(&mut term, "teesh> ", &mut history)
            .expect("read line");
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
        let mut history = History::default();
        assert_eq!(
            editor
                .read_line(&mut term, "teesh> ", &mut history)
                .expect("cancel"),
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
            editor
                .read_line(&mut term2, "teesh> ", &mut history)
                .expect("paste"),
            ReadOutcome::Line(String::from("hi!"))
        );
    }

    #[test]
    fn handles_eof_clear_screen_delete_and_resize() {
        let mut eof_term = ScriptedTerminal::new(vec![ctrl('d')]);
        let mut editor = Editor::new();
        let mut history = History::default();
        assert_eq!(
            editor
                .read_line(&mut eof_term, "teesh> ", &mut history)
                .expect("eof"),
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
            editor
                .read_line(&mut term, "teesh> ", &mut history)
                .expect("line"),
            ReadOutcome::Line(String::from("a"))
        );
        assert!(
            term.draws
                .iter()
                .any(|ops| ops.contains(&TermOp::ClearScreen))
        );
    }

    #[test]
    fn navigates_history_after_multiline_edges_and_restores_draft() {
        let alt_enter = key(
            KeyCode::Enter,
            KeyModifiers {
                alt: true,
                ..KeyModifiers::NONE
            },
        );
        let up = || key(KeyCode::Up, KeyModifiers::NONE);
        let down = || key(KeyCode::Down, KeyModifiers::NONE);

        let mut events: Vec<InputEvent> = "line1".chars().map(plain).collect();
        events.push(alt_enter);
        events.extend("line2".chars().map(plain));
        events.extend([up(), up(), down(), key(KeyCode::Enter, KeyModifiers::NONE)]);

        let mut term = ScriptedTerminal::new(events);
        let mut editor = Editor::new();
        let mut history = seeded_history(&["git status", "cargo test"]);

        let out = editor
            .read_line(&mut term, "teesh> ", &mut history)
            .expect("draft restored");
        assert_eq!(out, ReadOutcome::Line(String::from("line1\nline2")));

        let recall = vec![up(), up(), key(KeyCode::Enter, KeyModifiers::NONE)];
        let mut term2 = ScriptedTerminal::new(recall);
        let out2 = editor
            .read_line(&mut term2, "teesh> ", &mut history)
            .expect("older history");
        assert_eq!(out2, ReadOutcome::Line(String::from("git status")));
    }

    #[test]
    fn searches_history_with_ctrl_r_cycles_accepts_and_cancels() {
        let enter = || key(KeyCode::Enter, KeyModifiers::NONE);
        let esc = || key(KeyCode::Esc, KeyModifiers::NONE);

        let mut history = seeded_history(&["git status", "cargo test", "git diff"]);
        let mut editor = Editor::new();

        let events = vec![
            ctrl('r'),
            plain('g'),
            plain('i'),
            plain('t'),
            ctrl('r'),
            enter(),
            enter(),
        ];
        let mut term = ScriptedTerminal::new(events);
        let out = editor
            .read_line(&mut term, "teesh> ", &mut history)
            .expect("accept second match");
        assert_eq!(out, ReadOutcome::Line(String::from("git status")));

        let cancel_events = vec![
            plain('k'),
            plain('e'),
            plain('e'),
            plain('p'),
            ctrl('r'),
            plain('z'),
            esc(),
            enter(),
        ];
        let mut term2 = ScriptedTerminal::new(cancel_events);
        let out2 = editor
            .read_line(&mut term2, "teesh> ", &mut history)
            .expect("cancel restores draft");
        assert_eq!(out2, ReadOutcome::Line(String::from("keep")));
    }
}
