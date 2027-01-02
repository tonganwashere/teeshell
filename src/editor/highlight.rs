use std::collections::HashMap;
use std::sync::Mutex;

use nu_ansi_term::{Color, Style};
use reedline::{Highlighter, StyledText};

use crate::parser::lexer::{LexError, LexErrorKind, RedirectKind, Token, TokenKind, lex_lossy};
use crate::platform;
use crate::shell::builtins::is_builtin;
use crate::shell::{SharedSnapshot, ShellSnapshot};

const MAX_CACHE_ENTRIES: usize = 256;

#[derive(Debug, Clone, Copy)]
struct HighlightPalette {
    keyword: Style,
    command_builtin: Style,
    command_valid: Style,
    command_invalid: Style,
    argument: Style,
    flag: Style,
    string: Style,
    variable: Style,
    operator: Style,
    redirect: Style,
    subst: Style,
    comment: Style,
    error: Style,
}

impl Default for HighlightPalette {
    fn default() -> HighlightPalette {
        HighlightPalette {
            keyword: Color::Blue.bold(),
            command_builtin: Color::Green.bold(),
            command_valid: Color::Green.normal(),
            command_invalid: Color::Red.normal(),
            argument: Style::new(),
            flag: Color::Cyan.normal(),
            string: Color::Yellow.normal(),
            variable: Color::Magenta.normal(),
            operator: Color::Cyan.bold(),
            redirect: Color::Cyan.bold(),
            subst: Color::Magenta.bold(),
            comment: Color::DarkGray.normal(),
            error: Color::Red.underline(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CmdPos {
    Command,
    ForVar,
    ForIn,
    Arg,
}

#[derive(Default)]
struct CommandCache {
    version: u64,
    entries: HashMap<String, bool>,
}

pub struct TeeHighlighter {
    state: SharedSnapshot,
    cache: Mutex<CommandCache>,
    palette: HighlightPalette,
}

impl TeeHighlighter {
    pub fn new(state: SharedSnapshot) -> TeeHighlighter {
        TeeHighlighter {
            state,
            cache: Mutex::new(CommandCache::default()),
            palette: HighlightPalette::default(),
        }
    }

    fn command_style(&self, name: &str, version: u64, snap: &ShellSnapshot) -> Style {
        if is_builtin(name) {
            return self.palette.command_builtin;
        }

        if snap.has_function(name) || snap.has_alias(name) {
            return self.palette.command_valid;
        }

        if self.is_valid_external(name, version, snap) {
            self.palette.command_valid
        } else {
            self.palette.command_invalid
        }
    }

    fn is_valid_external(&self, name: &str, version: u64, snap: &ShellSnapshot) -> bool {
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if cache.version != version {
            cache.version = version;
            cache.entries.clear();
        }

        if let Some(&found) = cache.entries.get(name) {
            return found;
        }

        let found = platform::find_executable(name, snap.path.as_deref(), &snap.cwd).is_some();

        if cache.entries.len() >= MAX_CACHE_ENTRIES {
            cache.entries.clear();
        }

        cache.entries.insert(String::from(name), found);
        found
    }

    fn tail_style(&self, error: Option<&LexError>) -> Style {
        match error.map(|err| &err.kind) {
            Some(LexErrorKind::UnterminatedSingleQuote | LexErrorKind::UnterminatedDoubleQuote) => {
                self.palette.string
            }
            Some(LexErrorKind::UnterminatedVariable) => self.palette.variable,
            Some(
                LexErrorKind::TrailingBackslash
                | LexErrorKind::InvalidVariable
                | LexErrorKind::InvalidRedirect
                | LexErrorKind::NestingTooDeep,
            ) => self.palette.error,
            Some(LexErrorKind::UnterminatedSubst) | None => self.palette.argument,
        }
    }
}

impl Highlighter for TeeHighlighter {
    fn highlight(&self, line: &str, _cursor: usize) -> StyledText {
        let lexed = lex_lossy(line);
        let mut styled = StyledText::new();
        let mut pos = 0;
        let mut cmd_pos = CmdPos::Command;
        let mut next_cmd_pos: Option<CmdPos> = None;
        let mut expect_redirect = false;
        let mut in_word = false;
        let mut subst_stack: Vec<(CmdPos, Option<CmdPos>, bool, bool)> = Vec::new();

        self.state.with_version(|version, snap| {
            for (idx, token) in lexed.tokens.iter().enumerate() {
                if token.start > pos {
                    push_span(&mut styled, Style::new(), &line[pos..token.start]);
                }

                let style = match &token.kind {
                    TokenKind::Space | TokenKind::Comment => {
                        finish_word(
                            &mut in_word,
                            &mut cmd_pos,
                            &mut next_cmd_pos,
                            &mut expect_redirect,
                        );

                        if token.kind == TokenKind::Comment {
                            self.palette.comment
                        } else {
                            Style::new()
                        }
                    }
                    TokenKind::Pipe
                    | TokenKind::And
                    | TokenKind::Or
                    | TokenKind::Semi
                    | TokenKind::Newline => {
                        cmd_pos = CmdPos::Command;
                        next_cmd_pos = None;
                        expect_redirect = false;
                        in_word = false;

                        if token.kind == TokenKind::Newline {
                            Style::new()
                        } else {
                            self.palette.operator
                        }
                    }
                    TokenKind::Redirect(kind) => {
                        finish_word(
                            &mut in_word,
                            &mut cmd_pos,
                            &mut next_cmd_pos,
                            &mut expect_redirect,
                        );

                        if *kind != RedirectKind::ErrToOut {
                            expect_redirect = true;
                        }

                        self.palette.redirect
                    }
                    TokenKind::SubstStart => {
                        in_word = true;
                        subst_stack.push((cmd_pos, next_cmd_pos, expect_redirect, in_word));
                        cmd_pos = CmdPos::Command;
                        next_cmd_pos = None;
                        expect_redirect = false;
                        in_word = false;
                        self.palette.subst
                    }
                    TokenKind::SubstEnd => {
                        if let Some((saved_pos, saved_next, redir, word)) = subst_stack.pop() {
                            cmd_pos = saved_pos;
                            next_cmd_pos = saved_next;
                            expect_redirect = redir;
                            in_word = word;
                        }

                        self.palette.subst
                    }
                    TokenKind::Word(name) => {
                        let standalone = !in_word
                            && !expect_redirect
                            && is_standalone_word(&lexed.tokens, idx, lexed.error.as_ref());
                        let unescaped = token.end - token.start == name.len();

                        let style = if standalone && cmd_pos == CmdPos::Command {
                            if unescaped {
                                match name.as_str() {
                                    "if" | "else" | "while" => {
                                        next_cmd_pos = Some(CmdPos::Command);
                                        self.palette.keyword
                                    }
                                    "for" => {
                                        next_cmd_pos = Some(CmdPos::ForVar);
                                        self.palette.keyword
                                    }
                                    "function" | "end" => {
                                        next_cmd_pos = Some(CmdPos::Arg);
                                        self.palette.keyword
                                    }
                                    "not" => {
                                        next_cmd_pos = Some(CmdPos::Command);
                                        self.palette.command_builtin
                                    }
                                    _ => {
                                        next_cmd_pos = Some(CmdPos::Arg);
                                        self.command_style(name, version, snap)
                                    }
                                }
                            } else {
                                next_cmd_pos = Some(CmdPos::Arg);
                                self.command_style(name, version, snap)
                            }
                        } else if standalone && cmd_pos == CmdPos::ForVar {
                            next_cmd_pos = Some(CmdPos::ForIn);
                            self.palette.argument
                        } else if standalone
                            && cmd_pos == CmdPos::ForIn
                            && unescaped
                            && name == "in"
                        {
                            next_cmd_pos = Some(CmdPos::Arg);
                            self.palette.keyword
                        } else if !in_word
                            && !expect_redirect
                            && name.starts_with('-')
                            && name.len() > 1
                        {
                            self.palette.flag
                        } else {
                            self.palette.argument
                        };

                        in_word = true;
                        style
                    }
                    TokenKind::SingleQuoted(_)
                    | TokenKind::DoubleQuoteStart
                    | TokenKind::DoubleQuoted(_)
                    | TokenKind::DoubleQuoteEnd => {
                        in_word = true;
                        self.palette.string
                    }
                    TokenKind::Var(_) | TokenKind::VarIndex(_, _) => {
                        in_word = true;
                        self.palette.variable
                    }
                };

                push_span(&mut styled, style, &line[token.start..token.end]);
                pos = token.end;
            }
        });

        if pos < line.len() {
            let err_start = lexed
                .error
                .as_ref()
                .map_or(pos, |err| err.pos.clamp(pos, line.len()));

            if err_start > pos {
                push_span(&mut styled, Style::new(), &line[pos..err_start]);
            }

            if err_start < line.len() {
                let tail_style = self.tail_style(lexed.error.as_ref());
                push_span(&mut styled, tail_style, &line[err_start..]);
            }
        }

        styled
    }
}

fn finish_word(
    in_word: &mut bool,
    cmd_pos: &mut CmdPos,
    next_cmd_pos: &mut Option<CmdPos>,
    expect_redirect: &mut bool,
) {
    if !*in_word {
        return;
    }

    if *expect_redirect {
        *expect_redirect = false;
    } else if let Some(next) = next_cmd_pos.take() {
        *cmd_pos = next;
    } else {
        *cmd_pos = match *cmd_pos {
            CmdPos::ForVar => CmdPos::ForIn,
            CmdPos::Command | CmdPos::ForIn | CmdPos::Arg => CmdPos::Arg,
        };
    }

    *in_word = false;
}

fn is_standalone_word(tokens: &[Token], idx: usize, error: Option<&LexError>) -> bool {
    let token = &tokens[idx];

    if let Some(next) = tokens.get(idx + 1)
        && next.start == token.end
        && is_word_part(&next.kind)
    {
        return false;
    }

    if let Some(err) = error
        && err.pos == token.end
        && matches!(
            err.kind,
            LexErrorKind::UnterminatedSingleQuote
                | LexErrorKind::UnterminatedVariable
                | LexErrorKind::InvalidVariable
                | LexErrorKind::TrailingBackslash
        )
    {
        return false;
    }

    true
}

fn is_word_part(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Word(_)
            | TokenKind::SingleQuoted(_)
            | TokenKind::DoubleQuoteStart
            | TokenKind::Var(_)
            | TokenKind::VarIndex(_, _)
            | TokenKind::SubstStart
    )
}

fn push_span(styled: &mut StyledText, style: Style, text: &str) {
    if text.is_empty() {
        return;
    }

    if let Some((last_style, last_text)) = styled.buffer.last_mut()
        && *last_style == style
    {
        last_text.push_str(text);
        return;
    }

    styled.push((style, String::from(text)));
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let path = std::env::temp_dir().join(format!("teesh_hl_{}_{name}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp dir");
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn create_exec(dir: &std::path::Path, name: &str) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let file = dir.join(name);
            fs::write(&file, "#!/bin/sh\n").expect("write exec");
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).expect("chmod");
        }

        #[cfg(windows)]
        {
            let file = dir.join(format!("{name}.cmd"));
            fs::write(&file, "@echo off\r\n").expect("write exec");
        }
    }

    fn plain_text(styled: &StyledText) -> String {
        styled
            .buffer
            .iter()
            .map(|(_, text)| text.as_str())
            .collect()
    }

    fn style_of(styled: &StyledText, needle: &str) -> Option<Style> {
        styled
            .buffer
            .iter()
            .find(|(_, text)| text.contains(needle))
            .map(|(style, _)| *style)
    }

    #[test]
    fn highlights_commands_flags_strings_vars_operators_and_comments() {
        let dir = TempDir::new("basic");
        create_exec(&dir.0, "tool");

        let state = SharedSnapshot::new(ShellSnapshot {
            cwd: dir.0.clone(),
            path: Some(dir.0.to_string_lossy().into_owned()),
            ..ShellSnapshot::default()
        });
        let hl = TeeHighlighter::new(state);
        let p = HighlightPalette::default();

        let line = r#"< in.txt tool --flag - "hi $name" | cd - && bogus # note"#;
        let styled = hl.highlight(line, line.len());

        assert_eq!(plain_text(&styled), line);
        assert_eq!(style_of(&styled, "<"), Some(p.redirect));
        assert_eq!(style_of(&styled, "in.txt"), Some(p.argument));
        assert_eq!(style_of(&styled, "tool"), Some(p.command_valid));
        assert_eq!(style_of(&styled, "--flag"), Some(p.flag));
        assert_eq!(style_of(&styled, "$name"), Some(p.variable));
        assert_eq!(style_of(&styled, "\"hi "), Some(p.string));
        assert_eq!(style_of(&styled, "|"), Some(p.operator));
        assert_eq!(style_of(&styled, "cd"), Some(p.command_builtin));
        assert_eq!(style_of(&styled, "bogus"), Some(p.command_invalid));
        assert_eq!(style_of(&styled, "# note"), Some(p.comment));
    }

    #[test]
    fn highlights_nested_substitutions_incomplete_inputs_and_errors() {
        let dir = TempDir::new("edge");
        create_exec(&dir.0, "tool");

        let state = SharedSnapshot::new(ShellSnapshot {
            cwd: dir.0.clone(),
            path: Some(dir.0.to_string_lossy().into_owned()),
            ..ShellSnapshot::default()
        });
        let hl = TeeHighlighter::new(state);
        let p = HighlightPalette::default();

        let cases = [
            "tool \"v=$(cd /tmp | bogus)\" arg",
            "tool 'café open",
            "tool \"hi ${HO",
            "tool ${1bad} rest",
            "tool a \\\n b",
            r"tool hi\",
        ];

        for line in cases {
            let styled = hl.highlight(line, line.len());
            assert_eq!(plain_text(&styled), line, "mismatch for {line:?}");
        }

        let subst = hl.highlight("tool $(cd | bogus) arg", 0);
        assert_eq!(style_of(&subst, "$("), Some(p.subst));
        assert_eq!(style_of(&subst, "cd"), Some(p.command_builtin));
        assert_eq!(style_of(&subst, "bogus"), Some(p.command_invalid));
        assert_eq!(style_of(&subst, "arg"), Some(p.argument));

        let unclosed_sq = hl.highlight("tool 'café", 0);
        assert_eq!(style_of(&unclosed_sq, "'café"), Some(p.string));

        let unclosed_var = hl.highlight("tool ${HO", 0);
        assert_eq!(style_of(&unclosed_var, "${HO"), Some(p.variable));

        let bad_var = hl.highlight("tool ${1bad}", 0);
        assert_eq!(style_of(&bad_var, "${1bad}"), Some(p.error));

        let trailing = hl.highlight(r"tool hi\", 0);
        assert_eq!(style_of(&trailing, r"\"), Some(p.error));
    }

    #[test]
    fn refreshes_command_cache_when_snapshot_updates() {
        let dir = TempDir::new("cache");
        let state = SharedSnapshot::new(ShellSnapshot {
            cwd: dir.0.clone(),
            path: Some(dir.0.to_string_lossy().into_owned()),
            ..ShellSnapshot::default()
        });
        let hl = TeeHighlighter::new(state.clone());
        let p = HighlightPalette::default();

        let before = hl.highlight("later_tool", 0);
        assert_eq!(style_of(&before, "later_tool"), Some(p.command_invalid));

        create_exec(&dir.0, "later_tool");
        state.update(ShellSnapshot {
            cwd: dir.0.clone(),
            path: Some(dir.0.to_string_lossy().into_owned()),
            ..ShellSnapshot::default()
        });

        let after = hl.highlight("later_tool", 0);
        assert_eq!(style_of(&after, "later_tool"), Some(p.command_valid));
    }

    #[test]
    fn highlights_keywords_functions_and_aliases() {
        let state = SharedSnapshot::new(ShellSnapshot {
            function_names: vec![String::from("greet")],
            aliases: vec![(String::from("ll"), String::from("ls -la"))],
            ..ShellSnapshot::default()
        });
        let hl = TeeHighlighter::new(state);
        let p = HighlightPalette::default();

        let block = "if not test -f a\n  greet end\nelse if ll\n  for item in x y\n    set v $item\n  end\nend";
        let styled = hl.highlight(block, block.len());

        assert_eq!(plain_text(&styled), block);
        assert_eq!(style_of(&styled, "if"), Some(p.keyword));
        assert_eq!(style_of(&styled, "not"), Some(p.command_builtin));
        assert_eq!(style_of(&styled, "test"), Some(p.command_builtin));
        assert_eq!(style_of(&styled, "greet"), Some(p.command_valid));
        assert_eq!(style_of(&styled, " end\n"), Some(p.argument));
        assert_eq!(style_of(&styled, "else"), Some(p.keyword));
        assert_eq!(style_of(&styled, "ll"), Some(p.command_valid));
        assert_eq!(style_of(&styled, "for"), Some(p.keyword));
        assert_eq!(style_of(&styled, "item"), Some(p.argument));
        assert_eq!(style_of(&styled, "in"), Some(p.keyword));
    }
}
