use std::collections::VecDeque;

use unicode_segmentation::UnicodeSegmentation;

const MAX_UNDO: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    text: String,
    cursor: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    LineStart,
    LineEnd,
    WordLeft,
    WordRight,
    Up,
    Down,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Buffer {
    text: String,
    cursor: usize,
    anchor: Option<usize>,
    undo_stack: VecDeque<Snapshot>,
    redo_stack: VecDeque<Snapshot>,
}

impl Buffer {
    pub fn new() -> Buffer {
        Buffer::default()
    }

    pub fn from_text(text: &str) -> Buffer {
        Buffer {
            text: String::from(text),
            cursor: text.len(),
            anchor: None,
            undo_stack: VecDeque::new(),
            redo_stack: VecDeque::new(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;

        if anchor == self.cursor {
            return None;
        }

        Some((anchor.min(self.cursor), anchor.max(self.cursor)))
    }

    pub fn selected_text(&self) -> Option<&str> {
        let (start, end) = self.selection()?;
        Some(&self.text[start..end])
    }

    pub fn clear_selection(&mut self) -> bool {
        self.anchor.take().is_some()
    }

    pub fn delete_selection(&mut self) -> bool {
        if self.selection().is_none() {
            return false;
        }

        self.push_undo();
        self.remove_selection()
    }

    pub fn cut_selection(&mut self) -> Option<String> {
        let text = String::from(self.selected_text()?);
        self.delete_selection();
        Some(text)
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.anchor = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    pub fn set_text(&mut self, text: &str) {
        self.text.clear();
        self.text.push_str(text);
        self.cursor = self.text.len();
        self.anchor = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop_back() else {
            return false;
        };

        self.redo_stack.push_back(self.snapshot());
        self.restore(prev);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop_back() else {
            return false;
        };

        self.undo_stack.push_back(self.snapshot());
        self.restore(next);
        true
    }

    pub fn insert_char(&mut self, ch: char) {
        self.push_undo();
        self.remove_selection();
        self.text.insert(self.cursor, ch);
        self.cursor += ch.len_utf8();
    }

    pub fn insert_str(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }

        self.push_undo();
        self.remove_selection();
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    pub fn backspace(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }

        if self.cursor == 0 {
            return false;
        }

        self.push_undo();
        let prev = prev_grapheme(&self.text, self.cursor);
        self.text.drain(prev..self.cursor);
        self.cursor = prev;
        true
    }

    pub fn delete(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }

        if self.cursor == self.text.len() {
            return false;
        }

        self.push_undo();
        let next = next_grapheme(&self.text, self.cursor);
        self.text.drain(self.cursor..next);
        true
    }

    pub fn move_left(&mut self) -> bool {
        if let Some((start, _)) = self.selection() {
            self.cursor = start;
            self.anchor = None;
            return true;
        }

        self.move_to(Motion::Left)
    }

    pub fn move_right(&mut self) -> bool {
        if let Some((_, end)) = self.selection() {
            self.cursor = end;
            self.anchor = None;
            return true;
        }

        self.move_to(Motion::Right)
    }

    pub fn move_line_start(&mut self) {
        self.move_to(Motion::LineStart);
    }

    pub fn move_line_end(&mut self) {
        self.move_to(Motion::LineEnd);
    }

    pub fn move_word_left(&mut self) -> bool {
        self.move_to(Motion::WordLeft)
    }

    pub fn move_word_right(&mut self) -> bool {
        self.move_to(Motion::WordRight)
    }

    pub fn delete_word_left(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }

        if self.cursor == 0 {
            return false;
        }

        self.push_undo();
        let prev = prev_word(&self.text, self.cursor);
        self.text.drain(prev..self.cursor);
        self.cursor = prev;
        true
    }

    pub fn delete_word_right(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }

        if self.cursor == self.text.len() {
            return false;
        }

        self.push_undo();
        let next = next_word(&self.text, self.cursor);
        self.text.drain(self.cursor..next);
        true
    }

    pub fn move_up(&mut self) -> bool {
        self.anchor = None;
        self.move_if_possible(Motion::Up)
    }

    pub fn move_down(&mut self) -> bool {
        self.anchor = None;
        self.move_if_possible(Motion::Down)
    }

    pub fn select(&mut self, motion: Motion) -> bool {
        let before = self.cursor;
        let Some(target) = self.motion_target(motion) else {
            return false;
        };

        if self.anchor.is_none() {
            self.anchor = Some(before);
        }

        self.cursor = target;

        if self.anchor == Some(self.cursor) {
            self.anchor = None;
        }

        true
    }

    fn move_to(&mut self, motion: Motion) -> bool {
        let cleared = self.clear_selection();
        let moved = self.move_if_possible(motion);
        cleared || moved
    }

    fn move_if_possible(&mut self, motion: Motion) -> bool {
        let Some(target) = self.motion_target(motion) else {
            return false;
        };

        self.cursor = target;
        true
    }

    fn motion_target(&self, motion: Motion) -> Option<usize> {
        let target = match motion {
            Motion::Left if self.cursor > 0 => prev_grapheme(&self.text, self.cursor),
            Motion::Right if self.cursor < self.text.len() => {
                next_grapheme(&self.text, self.cursor)
            }
            Motion::LineStart => line_start(&self.text, self.cursor),
            Motion::LineEnd => line_end(&self.text, self.cursor),
            Motion::WordLeft if self.cursor > 0 => prev_word(&self.text, self.cursor),
            Motion::WordRight if self.cursor < self.text.len() => {
                next_word(&self.text, self.cursor)
            }
            Motion::Up => line_above(&self.text, self.cursor)?,
            Motion::Down => line_below(&self.text, self.cursor)?,
            _ => return None,
        };

        if target == self.cursor {
            return None;
        }

        Some(target)
    }

    fn remove_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection() else {
            self.anchor = None;
            return false;
        };

        self.text.drain(start..end);
        self.cursor = start;
        self.anchor = None;
        true
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            cursor: self.cursor,
        }
    }

    fn push_undo(&mut self) {
        if self.undo_stack.len() == MAX_UNDO {
            self.undo_stack.pop_front();
        }

        self.undo_stack.push_back(self.snapshot());
        self.redo_stack.clear();
    }

    fn restore(&mut self, snap: Snapshot) {
        self.text = snap.text;
        self.cursor = snap.cursor;
        self.anchor = None;
    }
}

#[derive(PartialEq, Eq)]
enum CharClass {
    Whitespace,
    Word,
    Punct,
}

fn classify(grapheme: &str) -> CharClass {
    if grapheme.chars().all(char::is_whitespace) {
        CharClass::Whitespace
    } else if grapheme.chars().any(|c| c.is_alphanumeric() || c == '_') {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

fn prev_word(text: &str, cursor: usize) -> usize {
    let mut iter = text[..cursor].grapheme_indices(true).rev().peekable();

    while let Some(&(_, g)) = iter.peek() {
        if classify(g) != CharClass::Whitespace {
            break;
        }

        iter.next();
    }

    let Some((mut start, first)) = iter.next() else {
        return 0;
    };

    let class = classify(first);

    for (idx, g) in iter {
        if classify(g) != class {
            break;
        }

        start = idx;
    }

    start
}

fn next_word(text: &str, cursor: usize) -> usize {
    let mut iter = text[cursor..].grapheme_indices(true).peekable();

    while let Some(&(_, g)) = iter.peek() {
        if classify(g) != CharClass::Whitespace {
            break;
        }

        iter.next();
    }

    let Some((first_rel, first)) = iter.next() else {
        return text.len();
    };

    let class = classify(first);
    let mut end = cursor + first_rel + first.len();

    for (rel, g) in iter {
        if classify(g) != class {
            break;
        }

        end = cursor + rel + g.len();
    }

    end
}

fn line_above(text: &str, cursor: usize) -> Option<usize> {
    let cur_start = line_start(text, cursor);

    if cur_start == 0 {
        return None;
    }

    let col = text[cur_start..cursor].graphemes(true).count();
    let prev_end = cur_start - 1;
    let prev_start = line_start(text, prev_end);
    Some(nth_grapheme(text, prev_start, prev_end, col))
}

fn line_below(text: &str, cursor: usize) -> Option<usize> {
    let cur_end = line_end(text, cursor);

    if cur_end == text.len() {
        return None;
    }

    let cur_start = line_start(text, cursor);
    let col = text[cur_start..cursor].graphemes(true).count();
    let next_start = cur_end + 1;
    let next_end = line_end(text, next_start);
    Some(nth_grapheme(text, next_start, next_end, col))
}

fn nth_grapheme(text: &str, start: usize, end: usize, col: usize) -> usize {
    text[start..end]
        .grapheme_indices(true)
        .nth(col)
        .map_or(end, |(rel, _)| start + rel)
}

fn prev_grapheme(text: &str, cursor: usize) -> usize {
    text[..cursor]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(idx, _)| idx)
}

fn next_grapheme(text: &str, cursor: usize) -> usize {
    text[cursor..]
        .grapheme_indices(true)
        .next()
        .map_or(text.len(), |(_, g)| cursor + g.len())
}

fn line_start(text: &str, cursor: usize) -> usize {
    text[..cursor].rfind('\n').map_or(0, |idx| idx + 1)
}

fn line_end(text: &str, cursor: usize) -> usize {
    text[cursor..]
        .find('\n')
        .map_or(text.len(), |rel| cursor + rel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserts_moves_and_deletes_ascii() {
        let mut buf = Buffer::new();
        assert!(buf.is_empty());
        assert!(!buf.backspace());
        assert!(!buf.delete());
        assert!(!buf.move_left());
        assert!(!buf.move_right());

        buf.insert_str("echo hi");
        assert_eq!(buf.text(), "echo hi");
        assert_eq!(buf.cursor(), 7);

        assert!(buf.move_left());
        assert!(buf.move_left());
        buf.insert_char('!');
        assert_eq!(buf.text(), "echo !hi");

        assert!(buf.backspace());
        assert_eq!(buf.text(), "echo hi");

        assert!(buf.delete());
        assert_eq!(buf.text(), "echo i");

        buf.clear();
        assert!(buf.is_empty());
        assert_eq!(buf.cursor(), 0);
    }

    #[test]
    fn steps_by_unicode_grapheme_clusters() {
        let combining = "e\u{0301}";
        let family = "👨\u{200d}👩\u{200d}👧";
        let mut buf = Buffer::from_text(&format!("a{combining}{family}z"));

        assert!(buf.move_left());
        assert_eq!(&buf.text()[buf.cursor()..], "z");

        assert!(buf.move_left());
        assert_eq!(&buf.text()[buf.cursor()..], format!("{family}z"));

        assert!(buf.delete());
        assert_eq!(buf.text(), format!("a{combining}z"));

        assert!(buf.backspace());
        assert_eq!(buf.text(), "az");
        assert_eq!(buf.cursor(), 1);

        assert!(buf.move_right());
        assert_eq!(buf.cursor(), 2);
        assert!(!buf.move_right());
    }

    #[test]
    fn moves_to_current_line_bounds_in_multiline_text() {
        let mut buf = Buffer::from_text("first\nsecond\nthird");

        buf.move_line_start();
        assert_eq!(&buf.text()[buf.cursor()..], "third");

        assert!(buf.move_left());
        assert_eq!(&buf.text()[buf.cursor()..], "\nthird");

        buf.move_line_start();
        assert_eq!(&buf.text()[buf.cursor()..], "second\nthird");

        buf.move_line_end();
        assert_eq!(&buf.text()[buf.cursor()..], "\nthird");

        buf.set_text("solo");
        buf.move_line_start();
        assert_eq!(buf.cursor(), 0);
        buf.move_line_end();
        assert_eq!(buf.cursor(), 4);
    }

    #[test]
    fn moves_and_deletes_by_word_boundaries() {
        let mut buf = Buffer::from_text("cd /usr/bin --flag");

        assert!(buf.move_word_left());
        assert_eq!(&buf.text()[buf.cursor()..], "flag");
        assert!(buf.move_word_left());
        assert_eq!(&buf.text()[buf.cursor()..], "--flag");
        assert!(buf.move_word_left());
        assert_eq!(&buf.text()[buf.cursor()..], "bin --flag");

        assert!(buf.delete_word_right());
        assert_eq!(buf.text(), "cd /usr/ --flag");

        assert!(buf.delete_word_left());
        assert_eq!(buf.text(), "cd /usr --flag");

        buf.move_line_start();
        assert!(buf.move_word_right());
        assert_eq!(&buf.text()[buf.cursor()..], " /usr --flag");
        assert!(buf.move_word_right());
        assert_eq!(&buf.text()[buf.cursor()..], "usr --flag");
    }

    #[test]
    fn moves_up_and_down_across_lines_and_reports_edges() {
        let mut single = Buffer::from_text("echo hi");
        assert!(!single.move_up());
        assert!(!single.move_down());

        let mut buf = Buffer::from_text("e\u{0301}long\nhi\nabcdef");

        assert!(!buf.move_down());
        assert!(buf.move_up());
        assert_eq!(&buf.text()[buf.cursor()..], "\nabcdef");

        assert!(buf.move_up());
        assert_eq!(&buf.text()[buf.cursor()..], "ong\nhi\nabcdef");
        assert!(!buf.move_up());

        assert!(buf.move_down());
        assert_eq!(&buf.text()[buf.cursor()..], "\nabcdef");

        assert!(buf.move_down());
        assert_eq!(&buf.text()[buf.cursor()..], "cdef");
    }

    #[test]
    fn selects_and_collapses_like_vscode() {
        let mut buf = Buffer::from_text("hello world");
        assert_eq!(buf.selection(), None);
        assert!(!buf.clear_selection());

        assert!(buf.select(Motion::WordLeft));
        assert_eq!(buf.selection(), Some((6, 11)));
        assert_eq!(buf.selected_text(), Some("world"));

        assert!(buf.select(Motion::WordRight));
        assert_eq!(buf.selection(), None);

        assert!(buf.select(Motion::WordLeft));
        assert!(buf.move_left());
        assert_eq!(buf.selection(), None);
        assert_eq!(buf.cursor(), 6);

        assert!(buf.select(Motion::LineEnd));
        assert!(buf.move_right());
        assert_eq!(buf.selection(), None);
        assert_eq!(buf.cursor(), 11);

        let mut multi = Buffer::from_text("abc\ndef");
        assert!(multi.select(Motion::Up));
        assert_eq!(multi.selected_text(), Some("\ndef"));
        assert!(multi.clear_selection());
        assert_eq!(multi.selection(), None);
    }

    #[test]
    fn edits_and_cuts_active_selection() {
        let mut buf = Buffer::from_text("echo hello world");

        assert!(buf.select(Motion::WordLeft));
        buf.insert_str("");
        assert_eq!(buf.selected_text(), Some("world"));

        buf.insert_str("teesh");
        assert_eq!(buf.text(), "echo hello teesh");
        assert_eq!(buf.selection(), None);

        assert!(buf.select(Motion::WordLeft));
        buf.insert_char('!');
        assert_eq!(buf.text(), "echo hello !");

        assert!(buf.select(Motion::LineStart));
        assert_eq!(buf.cut_selection(), Some(String::from("echo hello !")));
        assert_eq!(buf.text(), "");
        assert_eq!(buf.cut_selection(), None);

        buf.set_text("one two three");
        assert!(buf.select(Motion::WordLeft));
        assert!(buf.backspace());
        assert_eq!(buf.text(), "one two ");

        assert!(buf.select(Motion::WordLeft));
        assert!(buf.delete_word_right());
        assert_eq!(buf.text(), "one ");
    }

    #[test]
    fn undoes_and_redoes_edits_and_selection_replacements() {
        let mut buf = Buffer::new();
        assert!(!buf.undo());
        assert!(!buf.redo());

        buf.insert_str("echo hello");
        buf.insert_char('!');
        assert_eq!(buf.text(), "echo hello!");

        assert!(buf.undo());
        assert_eq!(buf.text(), "echo hello");
        assert_eq!(buf.cursor(), 10);

        assert!(buf.redo());
        assert_eq!(buf.text(), "echo hello!");
        assert_eq!(buf.cursor(), 11);

        assert!(buf.undo());
        assert!(buf.select(Motion::WordLeft));
        buf.insert_str("teesh");
        assert_eq!(buf.text(), "echo teesh");
        assert!(!buf.redo());

        assert!(buf.undo());
        assert_eq!(buf.text(), "echo hello");
        assert_eq!(buf.selection(), None);

        buf.set_text("fresh");
        assert!(!buf.undo());
        assert!(!buf.redo());
    }

    #[test]
    fn caps_undo_history_at_max_limit() {
        let mut buf = Buffer::new();

        for _ in 0..(MAX_UNDO + 5) {
            buf.insert_char('a');
        }

        let mut steps = 0;

        while buf.undo() {
            steps += 1;
        }

        assert_eq!(steps, MAX_UNDO);
        assert_eq!(buf.text().len(), 5);
    }
}
