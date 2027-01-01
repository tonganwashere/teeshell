const MAX_DEPTH: usize = 64;

#[derive(Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum TokenKind {
    Word(String),
    SingleQuoted(String),
    DoubleQuoteStart,
    DoubleQuoted(String),
    DoubleQuoteEnd,
    Var(String),
    VarIndex(String, i64),
    SubstStart,
    SubstEnd,
    Space,
    Pipe,
    And,
    Or,
    Semi,
    Newline,
    Redirect(RedirectKind),
    Comment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedirectKind {
    In,
    Out,
    Append,
    Err,
    ErrAppend,
    All,
    AllAppend,
    ErrToOut,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LexError {
    pub kind: LexErrorKind,
    pub pos: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LexErrorKind {
    TrailingBackslash,
    UnterminatedSingleQuote,
    UnterminatedDoubleQuote,
    UnterminatedVariable,
    InvalidVariable,
    UnterminatedSubst,
    NestingTooDeep,
    InvalidRedirect,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LossyLex {
    pub tokens: Vec<Token>,
    pub error: Option<LexError>,
}

pub fn lex(input: &str) -> Result<Vec<Token>, LexError> {
    let result = lex_lossy(input);

    match result.error {
        Some(err) => Err(err),
        None => Ok(result.tokens),
    }
}

pub fn lex_lossy(input: &str) -> LossyLex {
    let mut tokens = Vec::new();
    let error = lex_tokens(input, 0, None, 0, &mut tokens).err();

    LossyLex { tokens, error }
}

fn lex_tokens(
    input: &str,
    start: usize,
    subst_open: Option<usize>,
    depth: usize,
    tokens: &mut Vec<Token>,
) -> Result<usize, LexError> {
    let mut pos = start;
    let in_subst = subst_open.is_some();
    let mut paren_depth = 0;

    while let Some(ch) = next_char(input, pos) {
        if in_subst && paren_depth == 0 && ch == ')' {
            tokens.push(Token {
                kind: TokenKind::SubstEnd,
                start: pos,
                end: pos + 1,
            });
            return Ok(pos + 1);
        }

        if let Some(next_pos) = skip_line_continuation(input, pos) {
            pos = next_pos;
            continue;
        }

        if input[pos..].starts_with("$(") {
            pos = read_subst(input, pos, depth, tokens)?;
            continue;
        }

        if ch == '"' {
            pos = read_double_quoted(input, pos, depth, tokens)?;
            continue;
        }

        let at_boundary = match tokens.last() {
            Some(last) => !is_word_token(&last.kind),
            None => true,
        };

        let token = if is_space(ch) {
            read_space(input, pos)
        } else if at_boundary && ch == '#' {
            read_comment(input, pos)
        } else if ch == '\'' {
            read_single_quoted(input, pos)?
        } else if ch == '$' {
            read_dollar(input, pos)?
        } else if let Some(redir) =
            read_fd_redirect(input, pos, at_boundary, in_subst, paren_depth)?
        {
            redir
        } else if let Some(op) = read_operator(input, pos) {
            op
        } else {
            pos = read_word(input, pos, in_subst, &mut paren_depth, tokens)?;
            continue;
        };

        pos = token.end;
        tokens.push(token);
    }

    if let Some(open_pos) = subst_open {
        return Err(LexError {
            kind: LexErrorKind::UnterminatedSubst,
            pos: open_pos,
        });
    }

    Ok(pos)
}

fn next_char(input: &str, pos: usize) -> Option<char> {
    input[pos..].chars().next()
}

fn skip_line_continuation(input: &str, pos: usize) -> Option<usize> {
    let rest = &input[pos..];

    if rest.starts_with("\\\r\n") {
        Some(pos + 3)
    } else if rest.starts_with("\\\n") {
        Some(pos + 2)
    } else {
        None
    }
}

fn is_word_token(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Word(_)
            | TokenKind::SingleQuoted(_)
            | TokenKind::DoubleQuoteEnd
            | TokenKind::Var(_)
            | TokenKind::VarIndex(_, _)
            | TokenKind::SubstEnd
    )
}

fn read_comment(input: &str, start: usize) -> Token {
    let mut pos = start;

    while let Some(ch) = next_char(input, pos) {
        if ch == '\n' || input[pos..].starts_with("\r\n") {
            break;
        }

        pos += ch.len_utf8();
    }

    Token {
        kind: TokenKind::Comment,
        start,
        end: pos,
    }
}

fn read_fd_redirect(
    input: &str,
    start: usize,
    at_boundary: bool,
    in_subst: bool,
    paren_depth: usize,
) -> Result<Option<Token>, LexError> {
    if !at_boundary {
        return Ok(None);
    }

    let rest = &input[start..];

    if rest.starts_with("2>&1") {
        if !is_err_to_out_end(input, start + 4, in_subst, paren_depth) {
            return Err(LexError {
                kind: LexErrorKind::InvalidRedirect,
                pos: start,
            });
        }

        return Ok(Some(Token {
            kind: TokenKind::Redirect(RedirectKind::ErrToOut),
            start,
            end: start + 4,
        }));
    }

    let (kind, len) = if rest.starts_with("2>>") {
        (RedirectKind::ErrAppend, 3)
    } else if rest.starts_with("2>") {
        (RedirectKind::Err, 2)
    } else {
        return Ok(None);
    };

    Ok(Some(Token {
        kind: TokenKind::Redirect(kind),
        start,
        end: start + len,
    }))
}

fn is_err_to_out_end(input: &str, pos: usize, in_subst: bool, paren_depth: usize) -> bool {
    match next_char(input, pos) {
        None => true,
        Some(ch) => {
            is_space(ch)
                || (in_subst && paren_depth == 0 && ch == ')')
                || read_operator(input, pos).is_some()
        }
    }
}

fn read_operator(input: &str, start: usize) -> Option<Token> {
    let rest = &input[start..];

    // longer operators first
    let (kind, len) = if rest.starts_with("&&") {
        (TokenKind::And, 2)
    } else if rest.starts_with("||") {
        (TokenKind::Or, 2)
    } else if rest.starts_with('|') {
        (TokenKind::Pipe, 1)
    } else if rest.starts_with(';') {
        (TokenKind::Semi, 1)
    } else if rest.starts_with("\r\n") {
        (TokenKind::Newline, 2)
    } else if rest.starts_with('\n') {
        (TokenKind::Newline, 1)
    } else if rest.starts_with("&>>") {
        (TokenKind::Redirect(RedirectKind::AllAppend), 3)
    } else if rest.starts_with("&>") {
        (TokenKind::Redirect(RedirectKind::All), 2)
    } else if rest.starts_with(">>") {
        (TokenKind::Redirect(RedirectKind::Append), 2)
    } else if rest.starts_with('>') {
        (TokenKind::Redirect(RedirectKind::Out), 1)
    } else if rest.starts_with('<') {
        (TokenKind::Redirect(RedirectKind::In), 1)
    } else {
        return None;
    };

    Some(Token {
        kind,
        start,
        end: start + len,
    })
}

fn read_space(input: &str, start: usize) -> Token {
    let mut pos = start;

    while let Some(ch) = next_char(input, pos) {
        if !is_space(ch) {
            break;
        }

        pos += ch.len_utf8();
    }

    Token {
        kind: TokenKind::Space,
        start,
        end: pos,
    }
}

fn read_single_quoted(input: &str, start: usize) -> Result<Token, LexError> {
    let mut pos = start + 1;
    let mut text = String::new();

    while let Some(ch) = next_char(input, pos) {
        if ch == '\'' {
            pos += ch.len_utf8();
            return Ok(Token {
                kind: TokenKind::SingleQuoted(text),
                start,
                end: pos,
            });
        }

        if ch == '\\' {
            pos += ch.len_utf8();

            match next_char(input, pos) {
                Some('\'') => {
                    text.push('\'');
                    pos += 1;
                }
                Some('\\') => {
                    text.push('\\');
                    pos += 1;
                }
                Some(other) => {
                    text.push('\\');
                    text.push(other);
                    pos += other.len_utf8();
                }
                None => break,
            }

            continue;
        }

        text.push(ch);
        pos += ch.len_utf8();
    }

    Err(LexError {
        kind: LexErrorKind::UnterminatedSingleQuote,
        pos: start,
    })
}

fn read_dollar(input: &str, start: usize) -> Result<Token, LexError> {
    if input[start..].starts_with("${") {
        return read_braced_variable(input, start);
    }

    let name_start = start + 1;
    let end = read_var_name_end(input, name_start);

    if end == name_start {
        return Ok(Token {
            kind: TokenKind::Word(String::from("$")),
            start,
            end: start + 1,
        });
    }

    if let Some((index, idx_end)) = read_var_index(input, end) {
        return Ok(Token {
            kind: TokenKind::VarIndex(String::from(&input[name_start..end]), index),
            start,
            end: idx_end,
        });
    }

    Ok(Token {
        kind: TokenKind::Var(String::from(&input[name_start..end])),
        start,
        end,
    })
}

fn read_braced_variable(input: &str, start: usize) -> Result<Token, LexError> {
    let name_start = start + 2;
    let name_end = read_var_name_end(input, name_start);

    if name_end == name_start {
        let kind = match next_char(input, name_start) {
            None => LexErrorKind::UnterminatedVariable,
            Some(_) => LexErrorKind::InvalidVariable,
        };

        return Err(LexError { kind, pos: start });
    }

    if input[name_end..].starts_with('[') {
        return read_braced_indexed(input, start, name_start, name_end);
    }

    match next_char(input, name_end) {
        Some('}') => Ok(Token {
            kind: TokenKind::Var(String::from(&input[name_start..name_end])),
            start,
            end: name_end + 1,
        }),
        None => Err(LexError {
            kind: LexErrorKind::UnterminatedVariable,
            pos: start,
        }),
        Some(_) => Err(LexError {
            kind: LexErrorKind::InvalidVariable,
            pos: start,
        }),
    }
}

fn read_braced_indexed(
    input: &str,
    start: usize,
    name_start: usize,
    name_end: usize,
) -> Result<Token, LexError> {
    if let Some((index, after_bracket)) = read_var_index(input, name_end) {
        return match next_char(input, after_bracket) {
            Some('}') => Ok(Token {
                kind: TokenKind::VarIndex(String::from(&input[name_start..name_end]), index),
                start,
                end: after_bracket + 1,
            }),
            None => Err(LexError {
                kind: LexErrorKind::UnterminatedVariable,
                pos: start,
            }),
            Some(_) => Err(LexError {
                kind: LexErrorKind::InvalidVariable,
                pos: start,
            }),
        };
    }

    let mut pos = name_end + 1;

    if next_char(input, pos) == Some('-') {
        pos += 1;
    }

    while let Some(ch) = next_char(input, pos) {
        if !ch.is_ascii_digit() {
            return Err(LexError {
                kind: LexErrorKind::InvalidVariable,
                pos: start,
            });
        }

        pos += 1;
    }

    Err(LexError {
        kind: LexErrorKind::UnterminatedVariable,
        pos: start,
    })
}

fn read_var_index(input: &str, start: usize) -> Option<(i64, usize)> {
    if !input[start..].starts_with('[') {
        return None;
    }

    let mut pos = start + 1;
    let num_start = pos;

    if next_char(input, pos) == Some('-') {
        pos += 1;
    }

    let digits_start = pos;

    while let Some(ch) = next_char(input, pos) {
        if !ch.is_ascii_digit() {
            break;
        }

        pos += 1;
    }

    if pos == digits_start || next_char(input, pos) != Some(']') {
        return None;
    }

    let index = input[num_start..pos].parse::<i64>().ok()?;
    Some((index, pos + 1))
}

fn read_var_name_end(input: &str, start: usize) -> usize {
    let mut pos = start;

    match next_char(input, pos) {
        Some(ch) if is_var_start(ch) => pos += ch.len_utf8(),
        _ => return start,
    }

    while let Some(ch) = next_char(input, pos) {
        if !is_var_char(ch) {
            break;
        }

        pos += ch.len_utf8();
    }

    pos
}

fn read_subst(
    input: &str,
    open_pos: usize,
    depth: usize,
    tokens: &mut Vec<Token>,
) -> Result<usize, LexError> {
    if depth >= MAX_DEPTH {
        return Err(LexError {
            kind: LexErrorKind::NestingTooDeep,
            pos: open_pos,
        });
    }

    tokens.push(Token {
        kind: TokenKind::SubstStart,
        start: open_pos,
        end: open_pos + 2,
    });

    lex_tokens(input, open_pos + 2, Some(open_pos), depth + 1, tokens)
}

fn read_double_quoted(
    input: &str,
    start: usize,
    depth: usize,
    tokens: &mut Vec<Token>,
) -> Result<usize, LexError> {
    tokens.push(Token {
        kind: TokenKind::DoubleQuoteStart,
        start,
        end: start + 1,
    });

    let mut pos = start + 1;
    let mut text = String::new();
    let mut text_start = pos;

    while let Some(ch) = next_char(input, pos) {
        if ch == '"' {
            flush_text(text, text_start, pos, tokens);
            tokens.push(Token {
                kind: TokenKind::DoubleQuoteEnd,
                start: pos,
                end: pos + 1,
            });
            return Ok(pos + 1);
        }

        if ch == '\\' {
            pos = read_double_quote_escape(input, pos, &mut text);
            continue;
        }

        if input[pos..].starts_with("$(") {
            text = flush_text(text, text_start, pos, tokens);
            pos = read_subst(input, pos, depth, tokens)?;
            text_start = pos;
            continue;
        }

        if ch == '$' {
            let token = match read_dollar(input, pos) {
                Ok(token) => token,
                Err(err) => {
                    flush_text(text, text_start, pos, tokens);
                    return Err(err);
                }
            };

            match token.kind {
                TokenKind::Var(_) | TokenKind::VarIndex(_, _) => {
                    text = flush_text(text, text_start, pos, tokens);
                    pos = token.end;
                    tokens.push(token);
                    text_start = pos;
                }
                _ => {
                    text.push('$');
                    pos += 1;
                }
            }

            continue;
        }

        text.push(ch);
        pos += ch.len_utf8();
    }

    flush_text(text, text_start, pos, tokens);

    Err(LexError {
        kind: LexErrorKind::UnterminatedDoubleQuote,
        pos: start,
    })
}

fn flush_text(text: String, start: usize, end: usize, tokens: &mut Vec<Token>) -> String {
    if !text.is_empty() {
        tokens.push(Token {
            kind: TokenKind::DoubleQuoted(text),
            start,
            end,
        });
        return String::new();
    }

    text
}

fn read_double_quote_escape(input: &str, start: usize, text: &mut String) -> usize {
    if let Some(next_pos) = skip_line_continuation(input, start) {
        return next_pos;
    }

    let next_pos = start + 1;

    match next_char(input, next_pos) {
        Some('"') => {
            text.push('"');
            next_pos + 1
        }
        Some('$') => {
            text.push('$');
            next_pos + 1
        }
        Some('\\') => {
            text.push('\\');
            next_pos + 1
        }
        Some(other) => {
            text.push('\\');
            text.push(other);
            next_pos + other.len_utf8()
        }
        None => next_pos,
    }
}

fn read_word(
    input: &str,
    start: usize,
    in_subst: bool,
    paren_depth: &mut usize,
    tokens: &mut Vec<Token>,
) -> Result<usize, LexError> {
    let mut pos = start;
    let mut word = String::new();

    while let Some(ch) = next_char(input, pos) {
        if let Some(next_pos) = skip_line_continuation(input, pos) {
            pos = next_pos;
            continue;
        }

        if ch == '\\' {
            let slash_pos = pos;
            pos += ch.len_utf8();

            match next_char(input, pos) {
                Some(escaped) => {
                    word.push(escaped);
                    pos += escaped.len_utf8();
                }
                None => {
                    if !word.is_empty() {
                        tokens.push(Token {
                            kind: TokenKind::Word(word),
                            start,
                            end: slash_pos,
                        });
                    }

                    return Err(LexError {
                        kind: LexErrorKind::TrailingBackslash,
                        pos: slash_pos,
                    });
                }
            }

            continue;
        }

        if is_space(ch)
            || ch == '\''
            || ch == '"'
            || ch == '$'
            || (in_subst && ch == ')' && *paren_depth == 0)
            || read_operator(input, pos).is_some()
        {
            break;
        }

        if in_subst {
            if ch == '(' {
                *paren_depth += 1;
            } else if ch == ')' {
                *paren_depth -= 1;
            }
        }

        word.push(ch);
        pos += ch.len_utf8();
    }

    tokens.push(Token {
        kind: TokenKind::Word(word),
        start,
        end: pos,
    });
    Ok(pos)
}

fn is_space(ch: char) -> bool {
    ch == ' ' || ch == '\t'
}

fn is_var_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn is_var_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

#[cfg(test)]
mod tests {
    use super::*;
    use TokenKind::*;

    fn w(s: &str) -> TokenKind {
        Word(String::from(s))
    }

    fn sq(s: &str) -> TokenKind {
        SingleQuoted(String::from(s))
    }

    fn dq(s: &str) -> TokenKind {
        DoubleQuoted(String::from(s))
    }

    fn var(s: &str) -> TokenKind {
        Var(String::from(s))
    }

    fn var_idx(s: &str, idx: i64) -> TokenKind {
        VarIndex(String::from(s), idx)
    }

    fn kinds(input: &str) -> Vec<TokenKind> {
        let mut out = Vec::new();

        for token in lex(input).expect("test input should lex cleanly") {
            out.push(token.kind);
        }

        out
    }

    fn err(kind: LexErrorKind, pos: usize) -> Result<Vec<Token>, LexError> {
        Err(LexError { kind, pos })
    }

    #[test]
    fn lexes_empty_input() {
        assert_eq!(lex(""), Ok(Vec::new()));
    }

    #[test]
    fn lexes_words_and_spaces() {
        assert_eq!(
            lex("echo \t hi"),
            Ok(vec![
                Token {
                    kind: w("echo"),
                    start: 0,
                    end: 4
                },
                Token {
                    kind: Space,
                    start: 4,
                    end: 7
                },
                Token {
                    kind: w("hi"),
                    start: 7,
                    end: 9
                },
            ])
        );
    }

    #[test]
    fn tracks_utf8_byte_spans() {
        let input = "café ok";
        let tokens = lex(input).expect("test input should lex cleanly");
        assert_eq!(tokens[0].kind, w("café"));
        assert_eq!(&input[tokens[0].start..tokens[0].end], "café");
        assert_eq!(&input[tokens[2].start..tokens[2].end], "ok");
    }

    #[test]
    fn lexes_operators_and_separators() {
        assert_eq!(
            kinds("ls|sort && a || b;pwd"),
            vec![
                w("ls"),
                Pipe,
                w("sort"),
                Space,
                And,
                Space,
                w("a"),
                Space,
                Or,
                Space,
                w("b"),
                Semi,
                w("pwd"),
            ]
        );
    }

    #[test]
    fn lexes_unix_and_windows_newlines() {
        assert_eq!(
            lex("a\nb\r\n"),
            Ok(vec![
                Token {
                    kind: w("a"),
                    start: 0,
                    end: 1
                },
                Token {
                    kind: Newline,
                    start: 1,
                    end: 2
                },
                Token {
                    kind: w("b"),
                    start: 2,
                    end: 3
                },
                Token {
                    kind: Newline,
                    start: 3,
                    end: 5
                },
            ])
        );
    }

    #[test]
    fn lexes_redirections() {
        assert_eq!(
            kinds("< in > out >> app 2> err 2>> err2 &> all &>> all2 2>&1"),
            vec![
                Redirect(RedirectKind::In),
                Space,
                w("in"),
                Space,
                Redirect(RedirectKind::Out),
                Space,
                w("out"),
                Space,
                Redirect(RedirectKind::Append),
                Space,
                w("app"),
                Space,
                Redirect(RedirectKind::Err),
                Space,
                w("err"),
                Space,
                Redirect(RedirectKind::ErrAppend),
                Space,
                w("err2"),
                Space,
                Redirect(RedirectKind::All),
                Space,
                w("all"),
                Space,
                Redirect(RedirectKind::AllAppend),
                Space,
                w("all2"),
                Space,
                Redirect(RedirectKind::ErrToOut),
            ]
        );
    }

    #[test]
    fn errors_on_invalid_err_to_out() {
        assert_eq!(
            kinds("cmd 2>&1|sort; $(cmd 2>&1)"),
            vec![
                w("cmd"),
                Space,
                Redirect(RedirectKind::ErrToOut),
                Pipe,
                w("sort"),
                Semi,
                Space,
                SubstStart,
                w("cmd"),
                Space,
                Redirect(RedirectKind::ErrToOut),
                SubstEnd,
            ]
        );
        assert_eq!(lex("echo hi 2>&10"), err(LexErrorKind::InvalidRedirect, 8));
        assert_eq!(
            lex("echo hi 2>&1foo"),
            err(LexErrorKind::InvalidRedirect, 8)
        );
    }

    #[test]
    fn keeps_glued_redirect_and_hash_as_word() {
        assert_eq!(
            kinds("foo2>out"),
            vec![w("foo2"), Redirect(RedirectKind::Out), w("out")]
        );
        assert_eq!(
            kinds("echo 2 > out"),
            vec![
                w("echo"),
                Space,
                w("2"),
                Space,
                Redirect(RedirectKind::Out),
                Space,
                w("out")
            ]
        );
        assert_eq!(
            kinds("'hi'2>out"),
            vec![sq("hi"), w("2"), Redirect(RedirectKind::Out), w("out")]
        );
        assert_eq!(
            kinds(r#""hi"2>out"#),
            vec![
                DoubleQuoteStart,
                dq("hi"),
                DoubleQuoteEnd,
                w("2"),
                Redirect(RedirectKind::Out),
                w("out")
            ]
        );
        assert_eq!(kinds("'hi'#b"), vec![sq("hi"), w("#b")]);
        assert_eq!(
            kinds(r##""hi"#b"##),
            vec![DoubleQuoteStart, dq("hi"), DoubleQuoteEnd, w("#b")]
        );
    }

    #[test]
    fn lexes_comments() {
        let input = "echo a#b # note\npwd";
        let tokens = lex(input).expect("test input should lex cleanly");
        assert_eq!(
            kinds(input),
            vec![
                w("echo"),
                Space,
                w("a#b"),
                Space,
                Comment,
                Newline,
                w("pwd")
            ]
        );
        assert_eq!(&input[tokens[4].start..tokens[4].end], "# note");
        assert_eq!(kinds("# windows\r\nok"), vec![Comment, Newline, w("ok")]);
    }

    #[test]
    fn lexes_escaped_characters_and_line_continuations() {
        assert_eq!(
            kinds(r"my\ file.txt a\|b \#hi a\\b"),
            vec![
                w("my file.txt"),
                Space,
                w("a|b"),
                Space,
                w("#hi"),
                Space,
                w(r"a\b")
            ]
        );
        assert_eq!(kinds("hel\\\nlo"), vec![w("hello")]);
        assert_eq!(kinds("a \\\n b"), vec![w("a"), Space, Space, w("b")]);
        assert_eq!(kinds("a \\\r\n b"), vec![w("a"), Space, Space, w("b")]);
        assert_eq!(kinds("a\\\\\nb"), vec![w(r"a\"), Newline, w("b")]);
    }

    #[test]
    fn errors_on_trailing_backslash() {
        assert_eq!(lex(r"hi\"), err(LexErrorKind::TrailingBackslash, 2));
    }

    #[test]
    fn lexes_single_quoted_strings() {
        assert_eq!(
            kinds(r"'hello world' '' 'Don\'t' 'a\\b' 'a\nb' --name='Hor Tongan'"),
            vec![
                sq("hello world"),
                Space,
                sq(""),
                Space,
                sq("Don't"),
                Space,
                sq(r"a\b"),
                Space,
                sq(r"a\nb"),
                Space,
                w("--name="),
                sq("Hor Tongan"),
            ]
        );
    }

    #[test]
    fn errors_on_unterminated_single_quote() {
        assert_eq!(
            lex("echo 'hello"),
            err(LexErrorKind::UnterminatedSingleQuote, 5)
        );
        assert_eq!(
            lex(r"'hello\'"),
            err(LexErrorKind::UnterminatedSingleQuote, 0)
        );
        assert_eq!(
            lex("'hello\\"),
            err(LexErrorKind::UnterminatedSingleQuote, 0)
        );
    }

    #[test]
    fn lexes_variables() {
        assert_eq!(
            kinds("echo $name $status $_a1 foo$bar"),
            vec![
                w("echo"),
                Space,
                var("name"),
                Space,
                var("status"),
                Space,
                var("_a1"),
                Space,
                w("foo"),
                var("bar"),
            ]
        );
        assert_eq!(
            lex("$name"),
            Ok(vec![Token {
                kind: var("name"),
                start: 0,
                end: 5
            }])
        );
    }

    #[test]
    fn keeps_bare_or_escaped_dollar_literal() {
        assert_eq!(
            kinds(r"$ $100 \$name '$name'"),
            vec![
                w("$"),
                Space,
                w("$"),
                w("100"),
                Space,
                w("$name"),
                Space,
                sq("$name")
            ]
        );
    }

    #[test]
    fn lexes_braced_variables() {
        assert_eq!(
            kinds(r"${file}_2 ${status} \${file}"),
            vec![
                var("file"),
                w("_2"),
                Space,
                var("status"),
                Space,
                w("${file}")
            ]
        );
        assert_eq!(
            lex("${file}"),
            Ok(vec![Token {
                kind: var("file"),
                start: 0,
                end: 7
            }])
        );
    }

    #[test]
    fn errors_on_bad_braced_variables() {
        assert_eq!(lex("${"), err(LexErrorKind::UnterminatedVariable, 0));
        assert_eq!(
            lex("echo ${file"),
            err(LexErrorKind::UnterminatedVariable, 5)
        );
        assert_eq!(lex("${}"), err(LexErrorKind::InvalidVariable, 0));
        assert_eq!(lex("${1a}"), err(LexErrorKind::InvalidVariable, 0));
        assert_eq!(lex("${a-b}"), err(LexErrorKind::InvalidVariable, 0));
        assert_eq!(lex("${argv[1"), err(LexErrorKind::UnterminatedVariable, 0));
        assert_eq!(lex("${argv[1]"), err(LexErrorKind::UnterminatedVariable, 0));
        assert_eq!(lex("${argv[]}"), err(LexErrorKind::InvalidVariable, 0));
        assert_eq!(lex("${argv[abc]}"), err(LexErrorKind::InvalidVariable, 0));
        assert_eq!(
            lex("${argv[999999999999999999999]}"),
            err(LexErrorKind::InvalidVariable, 0)
        );
    }

    #[test]
    fn lexes_indexed_variables() {
        assert_eq!(
            kinds(r#"$argv[1] $argv[-1] ${argv[2]}_x "$argv[1]" $argv[abc]"#),
            vec![
                var_idx("argv", 1),
                Space,
                var_idx("argv", -1),
                Space,
                var_idx("argv", 2),
                w("_x"),
                Space,
                DoubleQuoteStart,
                var_idx("argv", 1),
                DoubleQuoteEnd,
                Space,
                var("argv"),
                w("[abc]"),
            ]
        );
    }

    #[test]
    fn lexes_command_substitution() {
        assert_eq!(
            kinds("echo $(basename $(pwd))"),
            vec![
                w("echo"),
                Space,
                SubstStart,
                w("basename"),
                Space,
                SubstStart,
                w("pwd"),
                SubstEnd,
                SubstEnd,
            ]
        );
        assert_eq!(
            kinds(r"(hi) ($(pwd)) \$(pwd) $(echo 'a)b' a\)b)"),
            vec![
                w("(hi)"),
                Space,
                w("("),
                SubstStart,
                w("pwd"),
                SubstEnd,
                w(")"),
                Space,
                w("$(pwd)"),
                Space,
                SubstStart,
                w("echo"),
                Space,
                sq("a)b"),
                Space,
                w("a)b"),
                SubstEnd,
            ]
        );
        assert_eq!(
            kinds("$(echo (a)) $(echo (a b)) $(echo ($(pwd)))"),
            vec![
                SubstStart,
                w("echo"),
                Space,
                w("(a)"),
                SubstEnd,
                Space,
                SubstStart,
                w("echo"),
                Space,
                w("(a"),
                Space,
                w("b)"),
                SubstEnd,
                Space,
                SubstStart,
                w("echo"),
                Space,
                w("("),
                SubstStart,
                w("pwd"),
                SubstEnd,
                w(")"),
                SubstEnd,
            ]
        );
    }

    #[test]
    fn errors_on_unterminated_subst() {
        assert_eq!(lex("echo $(pwd"), err(LexErrorKind::UnterminatedSubst, 5));
        assert_eq!(
            lex("$(echo $(pwd)"),
            err(LexErrorKind::UnterminatedSubst, 0)
        );
        assert_eq!(lex("$(echo ()"), err(LexErrorKind::UnterminatedSubst, 0));
    }

    #[test]
    fn errors_on_excessive_nesting() {
        let deep = "$(".repeat(MAX_DEPTH + 1) + &")".repeat(MAX_DEPTH + 1);
        assert_eq!(lex(&deep), err(LexErrorKind::NestingTooDeep, MAX_DEPTH * 2));
    }

    #[test]
    fn lexes_double_quoted_strings() {
        assert_eq!(
            kinds(r#""hello world" "" "a\"b" "a\$b" "a\\b" "C:\new" --name="Hor Tongan""#),
            vec![
                DoubleQuoteStart,
                dq("hello world"),
                DoubleQuoteEnd,
                Space,
                DoubleQuoteStart,
                DoubleQuoteEnd,
                Space,
                DoubleQuoteStart,
                dq("a\"b"),
                DoubleQuoteEnd,
                Space,
                DoubleQuoteStart,
                dq("a$b"),
                DoubleQuoteEnd,
                Space,
                DoubleQuoteStart,
                dq(r"a\b"),
                DoubleQuoteEnd,
                Space,
                DoubleQuoteStart,
                dq(r"C:\new"),
                DoubleQuoteEnd,
                Space,
                w("--name="),
                DoubleQuoteStart,
                dq("Hor Tongan"),
                DoubleQuoteEnd,
            ]
        );
        assert_eq!(
            kinds("\"a\\\nb\" \"c\\\r\nd\""),
            vec![
                DoubleQuoteStart,
                dq("ab"),
                DoubleQuoteEnd,
                Space,
                DoubleQuoteStart,
                dq("cd"),
                DoubleQuoteEnd,
            ]
        );
    }

    #[test]
    fn errors_on_unterminated_double_quote() {
        assert_eq!(
            lex("echo \"hello"),
            err(LexErrorKind::UnterminatedDoubleQuote, 5)
        );
        assert_eq!(
            lex("\"hello\\\""),
            err(LexErrorKind::UnterminatedDoubleQuote, 0)
        );
        assert_eq!(
            lex("\"hello\\"),
            err(LexErrorKind::UnterminatedDoubleQuote, 0)
        );
    }

    #[test]
    fn lexes_expansions_inside_double_quotes() {
        assert_eq!(
            kinds(r#""Hello, $name!" "${file}_2" "cost: $5 and $""#),
            vec![
                DoubleQuoteStart,
                dq("Hello, "),
                var("name"),
                dq("!"),
                DoubleQuoteEnd,
                Space,
                DoubleQuoteStart,
                var("file"),
                dq("_2"),
                DoubleQuoteEnd,
                Space,
                DoubleQuoteStart,
                dq("cost: $5 and $"),
                DoubleQuoteEnd,
            ]
        );
        assert_eq!(
            kinds(r#""in $(echo "hi")" "\$name \${file} \$(pwd)""#),
            vec![
                DoubleQuoteStart,
                dq("in "),
                SubstStart,
                w("echo"),
                Space,
                DoubleQuoteStart,
                dq("hi"),
                DoubleQuoteEnd,
                SubstEnd,
                DoubleQuoteEnd,
                Space,
                DoubleQuoteStart,
                dq("$name ${file} $(pwd)"),
                DoubleQuoteEnd,
            ]
        );
    }

    #[test]
    fn errors_inside_double_quotes() {
        assert_eq!(lex("\"${file"), err(LexErrorKind::UnterminatedVariable, 1));
        assert_eq!(lex("\"$(pwd"), err(LexErrorKind::UnterminatedSubst, 1));
        assert_eq!(
            lex("\"$(pwd)"),
            err(LexErrorKind::UnterminatedDoubleQuote, 0)
        );
    }

    fn lossy_kinds(input: &str) -> (Vec<TokenKind>, Option<LexError>) {
        let res = lex_lossy(input);

        for token in &res.tokens {
            assert!(token.start <= token.end && token.end <= input.len());
            assert!(input.is_char_boundary(token.start));
            assert!(input.is_char_boundary(token.end));
        }

        let kinds = res.tokens.into_iter().map(|t| t.kind).collect();
        (kinds, res.error)
    }

    #[test]
    fn lossy_lex_preserves_tokens_before_and_inside_incomplete_constructs() {
        assert_eq!(
            lossy_kinds("echo hi"),
            (vec![w("echo"), Space, w("hi")], None)
        );

        assert_eq!(
            lossy_kinds(r#"echo "café $user tail"#),
            (
                vec![
                    w("echo"),
                    Space,
                    DoubleQuoteStart,
                    dq("café "),
                    var("user"),
                    dq(" tail"),
                ],
                Some(LexError {
                    kind: LexErrorKind::UnterminatedDoubleQuote,
                    pos: 5,
                }),
            )
        );

        assert_eq!(
            lossy_kinds(r#"echo "hi ${HO"#),
            (
                vec![w("echo"), Space, DoubleQuoteStart, dq("hi ")],
                Some(LexError {
                    kind: LexErrorKind::UnterminatedVariable,
                    pos: 9,
                }),
            )
        );

        assert_eq!(
            lossy_kinds("echo $(git sta"),
            (
                vec![w("echo"), Space, SubstStart, w("git"), Space, w("sta")],
                Some(LexError {
                    kind: LexErrorKind::UnterminatedSubst,
                    pos: 5,
                }),
            )
        );

        assert_eq!(
            lossy_kinds("echo 'open"),
            (
                vec![w("echo"), Space],
                Some(LexError {
                    kind: LexErrorKind::UnterminatedSingleQuote,
                    pos: 5,
                }),
            )
        );

        assert_eq!(
            lossy_kinds(r"echo café\"),
            (
                vec![w("echo"), Space, w("café")],
                Some(LexError {
                    kind: LexErrorKind::TrailingBackslash,
                    pos: 10,
                }),
            )
        );

        assert_eq!(
            lossy_kinds(r"echo \"),
            (
                vec![w("echo"), Space],
                Some(LexError {
                    kind: LexErrorKind::TrailingBackslash,
                    pos: 5,
                }),
            )
        );
    }
}
