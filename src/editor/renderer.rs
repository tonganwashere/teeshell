use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::editor::buffer::Buffer;
use crate::platform::terminal::TextStyle;

const TAB_SPACES: &str = "    ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: TextStyle,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub spans: Vec<Span>,
}

impl Row {
    fn push(&mut self, text: &str, style: TextStyle) {
        if text.is_empty() {
            return;
        }

        if let Some(last) = self.spans.last_mut()
            && last.style == style
        {
            last.text.push_str(text);
            return;
        }

        self.spans.push(Span {
            text: String::from(text),
            style,
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub rows: Vec<Row>,
    pub cursor_row: usize,
    pub cursor_col: usize,
}

pub fn build_frame(prompt: &str, continuation: &str, buf: &Buffer, width: u16) -> Frame {
    let mut layout = Layout::new(width);
    layout.push_text(prompt, TextStyle::Bold);

    let selection = buf.selection();
    let mut cursor_pos = None;

    for (idx, g) in buf.text().grapheme_indices(true) {
        if g == "\n" {
            if idx == buf.cursor() {
                cursor_pos = Some(layout.clamped_pos());
            }

            layout.newline();
            layout.push_text(continuation, TextStyle::Dim);
            continue;
        }

        let (piece, piece_width) = display_piece(g);

        if layout.needs_wrap(piece_width) {
            layout.newline();
        }

        if idx == buf.cursor() {
            cursor_pos = Some(layout.clamped_pos());
        }

        let style = if is_selected(selection, idx) {
            TextStyle::Reverse
        } else {
            TextStyle::Plain
        };

        layout.push_piece(piece, piece_width, style);
    }

    let (cursor_row, cursor_col) = match cursor_pos {
        Some(pos) => pos,
        None => {
            if layout.col >= layout.width {
                layout.newline();
            }

            (layout.row(), layout.col)
        }
    };

    Frame {
        rows: layout.rows,
        cursor_row,
        cursor_col,
    }
}

struct Layout {
    rows: Vec<Row>,
    col: usize,
    width: usize,
}

impl Layout {
    fn new(width: u16) -> Layout {
        Layout {
            rows: vec![Row::default()],
            col: 0,
            width: usize::from(width.max(1)),
        }
    }

    fn row(&self) -> usize {
        self.rows.len() - 1
    }

    fn clamped_pos(&self) -> (usize, usize) {
        (self.row(), self.col.min(self.width - 1))
    }

    fn needs_wrap(&self, piece_width: usize) -> bool {
        self.col >= self.width || (self.col > 0 && self.col + piece_width > self.width)
    }

    fn newline(&mut self) {
        self.rows.push(Row::default());
        self.col = 0;
    }

    fn push_piece(&mut self, piece: &str, piece_width: usize, style: TextStyle) {
        if let Some(row) = self.rows.last_mut() {
            row.push(piece, style);
        }

        self.col += piece_width;
    }

    fn push_text(&mut self, text: &str, style: TextStyle) {
        for g in text.graphemes(true) {
            if g == "\n" {
                self.newline();
                continue;
            }

            let (piece, piece_width) = display_piece(g);

            if self.needs_wrap(piece_width) {
                self.newline();
            }

            self.push_piece(piece, piece_width, style);
        }
    }
}

fn display_piece(grapheme: &str) -> (&str, usize) {
    if grapheme == "\t" {
        return (TAB_SPACES, TAB_SPACES.len());
    }

    if grapheme.chars().all(char::is_control) {
        return ("", 0);
    }

    (grapheme, grapheme.width())
}

fn is_selected(selection: Option<(usize, usize)>, idx: usize) -> bool {
    match selection {
        Some((start, end)) => idx >= start && idx < end,
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::buffer::Motion;

    fn row_text(row: &Row) -> String {
        let mut out = String::new();

        for span in &row.spans {
            out.push_str(&span.text);
        }

        out
    }

    #[test]
    fn builds_single_line_and_selection_spans() {
        let mut buf = Buffer::from_text("echo hi");
        assert!(buf.select(Motion::WordLeft));

        let frame = build_frame("teesh> ", "... ", &buf, 80);
        assert_eq!(frame.rows.len(), 1);
        assert_eq!(frame.cursor_row, 0);
        assert_eq!(frame.cursor_col, 12);
        assert_eq!(
            frame.rows[0].spans,
            vec![
                Span {
                    text: String::from("teesh> "),
                    style: TextStyle::Bold,
                },
                Span {
                    text: String::from("echo "),
                    style: TextStyle::Plain,
                },
                Span {
                    text: String::from("hi"),
                    style: TextStyle::Reverse,
                },
            ]
        );
    }

    #[test]
    fn wraps_wide_unicode_tabs_and_exact_edge_cursor() {
        let mut buf = Buffer::from_text("ab中");
        assert!(buf.move_left());

        let frame = build_frame("> ", ".. ", &buf, 5);
        assert_eq!(frame.rows.len(), 2);
        assert_eq!(row_text(&frame.rows[0]), "> ab");
        assert_eq!(row_text(&frame.rows[1]), "中");
        assert_eq!((frame.cursor_row, frame.cursor_col), (1, 0));

        let edge = Buffer::from_text("abc");
        let frame = build_frame("> ", ".. ", &edge, 5);
        assert_eq!(frame.rows.len(), 2);
        assert_eq!(row_text(&frame.rows[0]), "> abc");
        assert_eq!(row_text(&frame.rows[1]), "");
        assert_eq!((frame.cursor_row, frame.cursor_col), (1, 0));

        let tabbed = Buffer::from_text("e\u{0301}\tx");
        let frame = build_frame("> ", ".. ", &tabbed, 80);
        assert_eq!(row_text(&frame.rows[0]), "> e\u{0301}    x");
        assert_eq!((frame.cursor_row, frame.cursor_col), (0, 8));
    }

    #[test]
    fn lays_out_multiline_without_phantom_blank_rows() {
        let mut buf = Buffer::from_text("abc\nd");
        assert!(buf.move_left());
        assert!(buf.move_left());

        let frame = build_frame("> ", ".. ", &buf, 5);
        assert_eq!(frame.rows.len(), 2);
        assert_eq!(row_text(&frame.rows[0]), "> abc");
        assert_eq!(row_text(&frame.rows[1]), ".. d");
        assert_eq!((frame.cursor_row, frame.cursor_col), (0, 4));
    }

    #[test]
    fn handles_zero_and_tiny_terminal_width() {
        let buf = Buffer::from_text("中a");
        let frame = build_frame(">", ".", &buf, 0);
        assert_eq!(frame.rows.len(), 4);
        assert_eq!((frame.cursor_row, frame.cursor_col), (3, 0));
    }
}
