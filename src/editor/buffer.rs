use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Buffer {
    text: String,
    cursor: usize,
}

impl Buffer {
    pub fn new() -> Buffer {
        Buffer::default()
    }

    pub fn from_text(text: &str) -> Buffer {
        Buffer {
            text: String::from(text),
            cursor: text.len(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }

    pub fn set_text(&mut self, text: &str) {
        self.text.clear();
        self.text.push_str(text);
        self.cursor = self.text.len();
    }

    pub fn insert_char(&mut self, ch: char) {
        self.text.insert(self.cursor, ch);
        self.cursor += ch.len_utf8();
    }

    pub fn insert_str(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }

        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    pub fn backspace(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }

        let prev = prev_grapheme(&self.text, self.cursor);
        self.text.drain(prev..self.cursor);
        self.cursor = prev;
        true
    }

    pub fn delete(&mut self) -> bool {
        if self.cursor == self.text.len() {
            return false;
        }

        let next = next_grapheme(&self.text, self.cursor);
        self.text.drain(self.cursor..next);
        true
    }

    pub fn move_left(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }

        self.cursor = prev_grapheme(&self.text, self.cursor);
        true
    }

    pub fn move_right(&mut self) -> bool {
        if self.cursor == self.text.len() {
            return false;
        }

        self.cursor = next_grapheme(&self.text, self.cursor);
        true
    }

    pub fn move_line_start(&mut self) {
        self.cursor = line_start(&self.text, self.cursor);
    }

    pub fn move_line_end(&mut self) {
        self.cursor = line_end(&self.text, self.cursor);
    }

    pub fn move_word_left(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }

        self.cursor = prev_word(&self.text, self.cursor);
        true
    }

    pub fn move_word_right(&mut self) -> bool {
        if self.cursor == self.text.len() {
            return false;
        }

        self.cursor = next_word(&self.text, self.cursor);
        true
    }

    pub fn delete_word_left(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }

        let prev = prev_word(&self.text, self.cursor);
        self.text.drain(prev..self.cursor);
        self.cursor = prev;
        true
    }

    pub fn delete_word_right(&mut self) -> bool {
        if self.cursor == self.text.len() {
            return false;
        }

        let next = next_word(&self.text, self.cursor);
        self.text.drain(self.cursor..next);
        true
    }

    pub fn move_up(&mut self) -> bool {
        let cur_start = line_start(&self.text, self.cursor);

        if cur_start == 0 {
            return false;
        }

        let col = self.text[cur_start..self.cursor].graphemes(true).count();
        let prev_end = cur_start - 1;
        let prev_start = line_start(&self.text, prev_end);
        self.cursor = nth_grapheme(&self.text, prev_start, prev_end, col);
        true
    }

    pub fn move_down(&mut self) -> bool {
        let cur_end = line_end(&self.text, self.cursor);

        if cur_end == self.text.len() {
            return false;
        }

        let cur_start = line_start(&self.text, self.cursor);
        let col = self.text[cur_start..self.cursor].graphemes(true).count();
        let next_start = cur_end + 1;
        let next_end = line_end(&self.text, next_start);
        self.cursor = nth_grapheme(&self.text, next_start, next_end, col);
        true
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
}
