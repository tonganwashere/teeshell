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
}
