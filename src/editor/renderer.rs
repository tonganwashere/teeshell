use std::io;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::editor::buffer::Buffer;
use crate::platform::terminal::{TermOp, Terminal, TextStyle};

const TAB_SPACES: &str = "    ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: TextStyle,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub spans: Vec<Span>,
    pub width: usize,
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
    pub width: usize,
    pub cursor_row: usize,
    pub cursor_col: usize,
}

#[derive(Debug, Default)]
pub struct Renderer {
    prev_frame: Option<Frame>,
    cursor_row: usize,
    allocated_rows: usize,
}

impl Renderer {
    pub fn new() -> Renderer {
        Renderer::default()
    }

    pub fn invalidate(&mut self) {
        self.prev_frame = None;
    }

    pub fn clear_screen(&mut self, term: &mut dyn Terminal) -> io::Result<()> {
        term.draw(&[TermOp::ClearScreen])?;
        self.prev_frame = None;
        self.cursor_row = 0;
        self.allocated_rows = 0;
        Ok(())
    }

    pub fn finish(&mut self, term: &mut dyn Terminal) -> io::Result<()> {
        let last_row = self
            .prev_frame
            .as_ref()
            .map_or(0, |f| f.rows.len().saturating_sub(1));

        let mut ops = Vec::new();

        if last_row > self.cursor_row {
            ops.push(TermOp::MoveToColumn(0));
            ops.push(TermOp::MoveDown(to_u16(last_row - self.cursor_row)));
        }

        ops.push(TermOp::Newline);
        term.draw(&ops)?;

        self.prev_frame = None;
        self.cursor_row = 0;
        self.allocated_rows = 0;
        Ok(())
    }

    pub fn render(&mut self, term: &mut dyn Terminal, frame: Frame) -> io::Result<()> {
        if self.prev_frame.as_ref() == Some(&frame) {
            return Ok(());
        }

        let mut ops = Vec::new();
        let mut cur_row = self.cursor_row;
        let mut allocated = self.allocated_rows.max(1);
        let prev_rows = self.prev_frame.as_ref().map(|f| f.rows.as_slice());

        for (idx, row) in frame.rows.iter().enumerate() {
            let unchanged = prev_rows.and_then(|rows| rows.get(idx)) == Some(row);

            if unchanged {
                continue;
            }

            move_to_row(&mut ops, &mut cur_row, &mut allocated, idx);
            push_col0(&mut ops);

            for span in &row.spans {
                ops.push(TermOp::Write {
                    text: span.text.clone(),
                    style: span.style,
                });
            }

            if row.width < frame.width {
                ops.push(TermOp::ClearUntilNewLine);
            } else {
                // clear pending-wrap state on full-width rows
                ops.push(TermOp::MoveToColumn(0));
            }
        }

        let old_count = prev_rows.map_or(allocated, |rows| rows.len());

        if old_count > frame.rows.len() {
            move_to_row(&mut ops, &mut cur_row, &mut allocated, frame.rows.len());
            push_col0(&mut ops);
            ops.push(TermOp::ClearFromCursorDown);
        }

        move_to_row(&mut ops, &mut cur_row, &mut allocated, frame.cursor_row);
        ops.push(TermOp::MoveToColumn(to_u16(frame.cursor_col)));

        term.draw(&ops)?;
        self.cursor_row = frame.cursor_row;
        self.allocated_rows = allocated;
        self.prev_frame = Some(frame);
        Ok(())
    }
}

fn move_to_row(ops: &mut Vec<TermOp>, cur_row: &mut usize, allocated: &mut usize, target: usize) {
    if target < *cur_row {
        push_col0(ops);
        ops.push(TermOp::MoveUp(to_u16(*cur_row - target)));
        *cur_row = target;
        return;
    }

    if target == *cur_row {
        return;
    }

    let existing = target.min(*allocated - 1);

    if existing > *cur_row {
        push_col0(ops);
        ops.push(TermOp::MoveDown(to_u16(existing - *cur_row)));
        *cur_row = existing;
    }

    while *cur_row < target {
        ops.push(TermOp::Newline);
        *cur_row += 1;
        *allocated += 1;
    }
}

fn push_col0(ops: &mut Vec<TermOp>) {
    if !matches!(ops.last(), Some(TermOp::MoveToColumn(0) | TermOp::Newline)) {
        ops.push(TermOp::MoveToColumn(0));
    }
}

fn to_u16(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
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
        width: layout.width,
        cursor_row,
        cursor_col,
    }
}

pub fn build_search_frame(query: &Buffer, matched: Option<&str>, width: u16) -> Frame {
    let mut frame = build_frame("(search)> ", "... ", query, width);
    let mut preview = Layout::new(width);

    match matched {
        Some(cmd) => {
            let one_line = cmd.replace('\n', " ↵ ");
            preview.push_text("  ", TextStyle::Dim);
            preview.push_text(&one_line, TextStyle::Plain);
        }
        None => preview.push_text("  (no match)", TextStyle::Dim),
    }

    frame.rows.extend(preview.rows);
    frame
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
            row.width += piece_width;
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

    struct FakeTerminal {
        draws: Vec<Vec<TermOp>>,
    }

    impl FakeTerminal {
        fn new() -> FakeTerminal {
            FakeTerminal { draws: Vec::new() }
        }
    }

    impl Terminal for FakeTerminal {
        fn size(&self) -> io::Result<(u16, u16)> {
            Ok((80, 24))
        }

        fn read_event(&mut self) -> io::Result<crate::platform::terminal::InputEvent> {
            Err(io::Error::new(io::ErrorKind::UnexpectedEof, "no events"))
        }

        fn draw(&mut self, ops: &[TermOp]) -> io::Result<()> {
            self.draws.push(ops.to_vec());
            Ok(())
        }
    }

    #[test]
    fn diffs_only_changed_rows_and_skips_identical_frames() {
        let mut term = FakeTerminal::new();
        let mut renderer = Renderer::new();
        let mut buf = Buffer::from_text("a\nb");

        let frame = build_frame("> ", ".. ", &buf, 80);
        renderer.render(&mut term, frame.clone()).expect("draw 1");
        assert_eq!(term.draws.len(), 1);
        assert!(term.draws[0].contains(&TermOp::Newline));

        renderer.render(&mut term, frame).expect("identical draw");
        assert_eq!(term.draws.len(), 1);

        assert!(buf.move_left());
        renderer
            .render(&mut term, build_frame("> ", ".. ", &buf, 80))
            .expect("cursor only");
        assert_eq!(term.draws.len(), 2);
        assert!(
            !term.draws[1]
                .iter()
                .any(|op| matches!(op, TermOp::Write { .. }))
        );
        assert_eq!(term.draws[1], vec![TermOp::MoveToColumn(3)]);

        buf.insert_char('x');
        renderer
            .render(&mut term, build_frame("> ", ".. ", &buf, 80))
            .expect("row 1 only");
        assert_eq!(term.draws.len(), 3);
        let written: Vec<&str> = term.draws[2]
            .iter()
            .filter_map(|op| match op {
                TermOp::Write { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(written, vec![".. ", "xb"]);
    }

    #[test]
    fn clears_extra_rows_on_shrink_and_finishes_below_multiline() {
        let mut term = FakeTerminal::new();
        let mut renderer = Renderer::new();
        let mut buf = Buffer::from_text("a\nb\nc");

        renderer
            .render(&mut term, build_frame("> ", ".. ", &buf, 80))
            .expect("draw 3 rows");

        buf.set_text("a");
        renderer
            .render(&mut term, build_frame("> ", ".. ", &buf, 80))
            .expect("shrink to 1 row");
        assert!(term.draws[1].contains(&TermOp::ClearFromCursorDown));

        buf.set_text("a\nb\nc");
        assert!(buf.move_up());
        assert!(buf.move_up());
        renderer
            .render(&mut term, build_frame("> ", ".. ", &buf, 80))
            .expect("draw 3 rows cursor top");

        renderer.finish(&mut term).expect("finish");
        assert_eq!(
            term.draws.last(),
            Some(&vec![
                TermOp::MoveToColumn(0),
                TermOp::MoveDown(2),
                TermOp::Newline,
            ])
        );
    }

    #[test]
    fn skips_clear_eol_on_full_width_and_supports_invalidate_and_clear() {
        let mut term = FakeTerminal::new();
        let mut renderer = Renderer::new();
        let buf = Buffer::from_text("abc");

        renderer
            .render(&mut term, build_frame("> ", ".. ", &buf, 5))
            .expect("full width draw");

        let before_newline = term.draws[0]
            .iter()
            .take_while(|op| **op != TermOp::Newline)
            .collect::<Vec<_>>();
        assert!(!before_newline.contains(&&TermOp::ClearUntilNewLine));

        renderer.invalidate();
        renderer
            .render(&mut term, build_frame("> ", ".. ", &buf, 5))
            .expect("redraw after invalidate");
        assert_eq!(term.draws.len(), 2);

        renderer.clear_screen(&mut term).expect("clear screen");
        assert_eq!(term.draws.last(), Some(&vec![TermOp::ClearScreen]));
    }

    #[test]
    fn builds_search_frame_with_match_and_no_match_preview() {
        let query = Buffer::from_text("git");

        let matched = build_search_frame(&query, Some("git status\ngit diff"), 80);
        assert_eq!(matched.rows.len(), 2);
        assert_eq!(row_text(&matched.rows[0]), "(search)> git");
        assert_eq!(row_text(&matched.rows[1]), "  git status ↵ git diff");
        assert_eq!((matched.cursor_row, matched.cursor_col), (0, 13));

        let empty = build_search_frame(&query, None, 80);
        assert_eq!(row_text(&empty.rows[1]), "  (no match)");
    }
}
