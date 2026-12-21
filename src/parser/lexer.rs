/// token scanned from shell input with byte range
#[derive(Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub start: usize,
    pub end: usize,
}

/// kind of token found by the lexer
#[derive(Debug, PartialEq, Eq)]
pub enum TokenKind {
    Word(String),
    SingleQuoted(String),
    DoubleQuoteStart,
    DoubleQuoted(String),
    DoubleQuoteEnd,
    Var(String),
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

/// kind of I/O redirection operator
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

/// error return when shell input cant be tokenized
#[derive(Debug, PartialEq, Eq)]
pub struct LexError {
    pub kind: LexErrorKind,
    pub pos: usize,
}

/// kind of lexer error
#[derive(Debug, PartialEq, Eq)]
pub enum LexErrorKind {
    TrailingBackslash,
    UnterminatedSingleQuote,
    UnterminatedDoubleQuote,
    UnterminatedVariable,
    InvalidVariable,
    UnterminatedSubst,
}

/// split raw input into tokens
pub fn lex(input: &str) -> Result<Vec<Token>, LexError> {
    let mut tokens = Vec::new();

    lex_tokens(input, 0, None, &mut tokens)?;

    Ok(tokens)
}

fn lex_tokens(
    input: &str,
    start: usize,
    subst_open: Option<usize>,
    tokens: &mut Vec<Token>,
) -> Result<usize, LexError> {
    let mut pos = start;
    let in_subst = subst_open.is_some();

    while let Some(ch) = next_char(input, pos) {
        if in_subst && ch == ')' {
            tokens.push(Token {
                kind: TokenKind::SubstEnd,
                start: pos,
                end: pos + 1,
            });
            return Ok(pos + 1);
        }

        if input[pos..].starts_with("$(") {
            pos = read_subst(input, pos, tokens)?;
            continue;
        }

        if ch == '"' {
            pos = read_double_quoted(input, pos, tokens)?;
            continue;
        }

        let token = if is_space(ch) {
            read_space(input, pos)
        } else if ch == '#' {
            read_comment(input, pos)
        } else if ch == '\'' {
            read_single_quoted(input, pos)?
        } else if ch == '$' {
            read_dollar(input, pos)?
        } else if let Some(redir) = read_fd_redirect(input, pos) {
            redir
        } else if let Some(op) = read_operator(input, pos) {
            op
        } else {
            read_word(input, pos, in_subst)?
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

// only valid at token start
fn read_fd_redirect(input: &str, start: usize) -> Option<Token> {
    let rest = &input[start..];

    let (kind, len) = if rest.starts_with("2>&1") {
        (RedirectKind::ErrToOut, 4)
    } else if rest.starts_with("2>>") {
        (RedirectKind::ErrAppend, 3)
    } else if rest.starts_with("2>") {
        (RedirectKind::Err, 2)
    } else {
        return None;
    };

    Some(Token {
        kind: TokenKind::Redirect(kind),
        start,
        end: start + len,
    })
}

fn read_operator(input: &str, start: usize) -> Option<Token> {
    let rest = &input[start..];

    // check longer operators before shorter prefixes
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

fn read_subst(input: &str, open_pos: usize, tokens: &mut Vec<Token>) -> Result<usize, LexError> {
    tokens.push(Token {
        kind: TokenKind::SubstStart,
        start: open_pos,
        end: open_pos + 2,
    });

    lex_tokens(input, open_pos + 2, Some(open_pos), tokens)
}

fn read_double_quoted(
    input: &str,
    start: usize,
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
            pos = read_subst(input, pos, tokens)?;
            text_start = pos;
            continue;
        }

        if ch == '$' {
            let token = read_dollar(input, pos)?;

            match token.kind {
                TokenKind::Var(_) => {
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
    let next_pos = start + 1;

    if input[next_pos..].starts_with("\r\n") {
        return next_pos + 2;
    }

    match next_char(input, next_pos) {
        Some('\n') => next_pos + 1,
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

fn read_word(input: &str, start: usize, in_subst: bool) -> Result<Token, LexError> {
    let mut pos = start;
    let mut word = String::new();

    while let Some(ch) = next_char(input, pos) {
        if ch == '\\' {
            let slash_pos = pos;
            pos += ch.len_utf8();

            match next_char(input, pos) {
                Some(escaped) => {
                    word.push(escaped);
                    pos += escaped.len_utf8();
                }
                None => {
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
            || (in_subst && ch == ')')
            || read_operator(input, pos).is_some()
        {
            break;
        }

        word.push(ch);
        pos += ch.len_utf8();
    }

    Ok(Token {
        kind: TokenKind::Word(word),
        start,
        end: pos,
    })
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

    fn kinds(input: &str) -> Vec<TokenKind> {
        let mut out = Vec::new();

        for token in lex(input).expect("test input should lex cleanly") {
            out.push(token.kind);
        }

        out
    }

    #[test]
    fn lexes_empty_input() {
        assert_eq!(lex(""), Ok(Vec::new()));
    }

    #[test]
    fn lexes_words_and_spaces() {
        let tokens = lex("echo \t hi").expect("test input should lex cleanly");
        assert_eq!(
            tokens,
            vec![
                Token {
                    kind: TokenKind::Word(String::from("echo")),
                    start: 0,
                    end: 4,
                },
                Token {
                    kind: TokenKind::Space,
                    start: 4,
                    end: 7,
                },
                Token {
                    kind: TokenKind::Word(String::from("hi")),
                    start: 7,
                    end: 9,
                },
            ]
        );
    }

    #[test]
    fn tracks_utf8_byte_spans() {
        let input = "café ok";
        let tokens = lex(input).expect("test input should lex cleanly");
        assert_eq!(tokens[0].kind, TokenKind::Word(String::from("café")));
        assert_eq!(&input[tokens[0].start..tokens[0].end], "café");
        assert_eq!(&input[tokens[2].start..tokens[2].end], "ok");
    }

    #[test]
    fn lexes_operators_and_separators() {
        assert_eq!(
            kinds("ls|sort && a || b;pwd"),
            vec![
                TokenKind::Word(String::from("ls")),
                TokenKind::Pipe,
                TokenKind::Word(String::from("sort")),
                TokenKind::Space,
                TokenKind::And,
                TokenKind::Space,
                TokenKind::Word(String::from("a")),
                TokenKind::Space,
                TokenKind::Or,
                TokenKind::Space,
                TokenKind::Word(String::from("b")),
                TokenKind::Semi,
                TokenKind::Word(String::from("pwd")),
            ]
        );
    }

    #[test]
    fn lexes_unix_and_windows_newlines() {
        let tokens = lex("a\nb\r\n").expect("test input should lex cleanly");
        assert_eq!(
            tokens,
            vec![
                Token {
                    kind: TokenKind::Word(String::from("a")),
                    start: 0,
                    end: 1,
                },
                Token {
                    kind: TokenKind::Newline,
                    start: 1,
                    end: 2,
                },
                Token {
                    kind: TokenKind::Word(String::from("b")),
                    start: 2,
                    end: 3,
                },
                Token {
                    kind: TokenKind::Newline,
                    start: 3,
                    end: 5,
                },
            ]
        );
    }

    #[test]
    fn lexes_redirections() {
        assert_eq!(
            kinds("< in > out >> app 2> err 2>> err2 &> all &>> all2 2>&1"),
            vec![
                TokenKind::Redirect(RedirectKind::In),
                TokenKind::Space,
                TokenKind::Word(String::from("in")),
                TokenKind::Space,
                TokenKind::Redirect(RedirectKind::Out),
                TokenKind::Space,
                TokenKind::Word(String::from("out")),
                TokenKind::Space,
                TokenKind::Redirect(RedirectKind::Append),
                TokenKind::Space,
                TokenKind::Word(String::from("app")),
                TokenKind::Space,
                TokenKind::Redirect(RedirectKind::Err),
                TokenKind::Space,
                TokenKind::Word(String::from("err")),
                TokenKind::Space,
                TokenKind::Redirect(RedirectKind::ErrAppend),
                TokenKind::Space,
                TokenKind::Word(String::from("err2")),
                TokenKind::Space,
                TokenKind::Redirect(RedirectKind::All),
                TokenKind::Space,
                TokenKind::Word(String::from("all")),
                TokenKind::Space,
                TokenKind::Redirect(RedirectKind::AllAppend),
                TokenKind::Space,
                TokenKind::Word(String::from("all2")),
                TokenKind::Space,
                TokenKind::Redirect(RedirectKind::ErrToOut),
            ]
        );
    }

    #[test]
    fn keeps_word_trailing_digit_separate_from_redirect() {
        assert_eq!(
            kinds("foo2>out"),
            vec![
                TokenKind::Word(String::from("foo2")),
                TokenKind::Redirect(RedirectKind::Out),
                TokenKind::Word(String::from("out")),
            ]
        );
        assert_eq!(
            kinds("echo 2 > out"),
            vec![
                TokenKind::Word(String::from("echo")),
                TokenKind::Space,
                TokenKind::Word(String::from("2")),
                TokenKind::Space,
                TokenKind::Redirect(RedirectKind::Out),
                TokenKind::Space,
                TokenKind::Word(String::from("out")),
            ]
        );
    }

    #[test]
    fn lexes_comments() {
        let input = "echo a#b # note\npwd";
        let tokens = lex(input).expect("test input should lex cleanly");
        assert_eq!(
            kinds(input),
            vec![
                TokenKind::Word(String::from("echo")),
                TokenKind::Space,
                TokenKind::Word(String::from("a#b")),
                TokenKind::Space,
                TokenKind::Comment,
                TokenKind::Newline,
                TokenKind::Word(String::from("pwd")),
            ]
        );
        assert_eq!(&input[tokens[4].start..tokens[4].end], "# note");
        assert_eq!(
            kinds("# windows\r\nok"),
            vec![
                TokenKind::Comment,
                TokenKind::Newline,
                TokenKind::Word(String::from("ok")),
            ]
        );
    }

    #[test]
    fn lexes_escaped_characters_in_words() {
        assert_eq!(
            kinds(r"my\ file.txt a\|b \#hi a\\b"),
            vec![
                TokenKind::Word(String::from("my file.txt")),
                TokenKind::Space,
                TokenKind::Word(String::from("a|b")),
                TokenKind::Space,
                TokenKind::Word(String::from("#hi")),
                TokenKind::Space,
                TokenKind::Word(String::from(r"a\b")),
            ]
        );
    }

    #[test]
    fn errors_on_trailing_backslash() {
        assert_eq!(
            lex(r"hi\"),
            Err(LexError {
                kind: LexErrorKind::TrailingBackslash,
                pos: 2,
            })
        );
    }

    #[test]
    fn lexes_single_quoted_strings() {
        assert_eq!(
            kinds(r"'hello world' '' 'Don\'t' 'a\\b' 'a\nb' --name='Hor Tongan'"),
            vec![
                TokenKind::SingleQuoted(String::from("hello world")),
                TokenKind::Space,
                TokenKind::SingleQuoted(String::new()),
                TokenKind::Space,
                TokenKind::SingleQuoted(String::from("Don't")),
                TokenKind::Space,
                TokenKind::SingleQuoted(String::from(r"a\b")),
                TokenKind::Space,
                TokenKind::SingleQuoted(String::from(r"a\nb")),
                TokenKind::Space,
                TokenKind::Word(String::from("--name=")),
                TokenKind::SingleQuoted(String::from("Hor Tongan")),
            ]
        );
    }

    #[test]
    fn errors_on_unterminated_single_quote() {
        assert_eq!(
            lex("echo 'hello"),
            Err(LexError {
                kind: LexErrorKind::UnterminatedSingleQuote,
                pos: 5,
            })
        );
        assert_eq!(
            lex(r"'hello\'"),
            Err(LexError {
                kind: LexErrorKind::UnterminatedSingleQuote,
                pos: 0,
            })
        );
        assert_eq!(
            lex("'hello\\"),
            Err(LexError {
                kind: LexErrorKind::UnterminatedSingleQuote,
                pos: 0,
            })
        );
    }

    #[test]
    fn lexes_variables() {
        assert_eq!(
            kinds("echo $name $status $_a1 foo$bar"),
            vec![
                TokenKind::Word(String::from("echo")),
                TokenKind::Space,
                TokenKind::Var(String::from("name")),
                TokenKind::Space,
                TokenKind::Var(String::from("status")),
                TokenKind::Space,
                TokenKind::Var(String::from("_a1")),
                TokenKind::Space,
                TokenKind::Word(String::from("foo")),
                TokenKind::Var(String::from("bar")),
            ]
        );
        assert_eq!(
            lex("$name"),
            Ok(vec![Token {
                kind: TokenKind::Var(String::from("name")),
                start: 0,
                end: 5,
            }])
        );
    }

    #[test]
    fn keeps_bare_or_escaped_dollar_literal() {
        assert_eq!(
            kinds(r"$ $100 \$name '$name'"),
            vec![
                TokenKind::Word(String::from("$")),
                TokenKind::Space,
                TokenKind::Word(String::from("$")),
                TokenKind::Word(String::from("100")),
                TokenKind::Space,
                TokenKind::Word(String::from("$name")),
                TokenKind::Space,
                TokenKind::SingleQuoted(String::from("$name")),
            ]
        );
    }

    #[test]
    fn lexes_braced_variables() {
        assert_eq!(
            kinds(r"${file}_2 ${status} \${file}"),
            vec![
                TokenKind::Var(String::from("file")),
                TokenKind::Word(String::from("_2")),
                TokenKind::Space,
                TokenKind::Var(String::from("status")),
                TokenKind::Space,
                TokenKind::Word(String::from("${file}")),
            ]
        );
        assert_eq!(
            lex("${file}"),
            Ok(vec![Token {
                kind: TokenKind::Var(String::from("file")),
                start: 0,
                end: 7,
            }])
        );
    }

    #[test]
    fn errors_on_bad_braced_variables() {
        assert_eq!(
            lex("${"),
            Err(LexError {
                kind: LexErrorKind::UnterminatedVariable,
                pos: 0,
            })
        );
        assert_eq!(
            lex("echo ${file"),
            Err(LexError {
                kind: LexErrorKind::UnterminatedVariable,
                pos: 5,
            })
        );
        assert_eq!(
            lex("${}"),
            Err(LexError {
                kind: LexErrorKind::InvalidVariable,
                pos: 0,
            })
        );
        assert_eq!(
            lex("${1a}"),
            Err(LexError {
                kind: LexErrorKind::InvalidVariable,
                pos: 0,
            })
        );
        assert_eq!(
            lex("${a-b}"),
            Err(LexError {
                kind: LexErrorKind::InvalidVariable,
                pos: 0,
            })
        );
    }

    #[test]
    fn lexes_command_substitution() {
        assert_eq!(
            kinds("echo $(basename $(pwd))"),
            vec![
                TokenKind::Word(String::from("echo")),
                TokenKind::Space,
                TokenKind::SubstStart,
                TokenKind::Word(String::from("basename")),
                TokenKind::Space,
                TokenKind::SubstStart,
                TokenKind::Word(String::from("pwd")),
                TokenKind::SubstEnd,
                TokenKind::SubstEnd,
            ]
        );
        assert_eq!(
            kinds(r"(hi) ($(pwd)) \$(pwd) $(echo 'a)b' a\)b)"),
            vec![
                TokenKind::Word(String::from("(hi)")),
                TokenKind::Space,
                TokenKind::Word(String::from("(")),
                TokenKind::SubstStart,
                TokenKind::Word(String::from("pwd")),
                TokenKind::SubstEnd,
                TokenKind::Word(String::from(")")),
                TokenKind::Space,
                TokenKind::Word(String::from("$(pwd)")),
                TokenKind::Space,
                TokenKind::SubstStart,
                TokenKind::Word(String::from("echo")),
                TokenKind::Space,
                TokenKind::SingleQuoted(String::from("a)b")),
                TokenKind::Space,
                TokenKind::Word(String::from("a)b")),
                TokenKind::SubstEnd,
            ]
        );
    }

    #[test]
    fn errors_on_unterminated_subst() {
        assert_eq!(
            lex("echo $(pwd"),
            Err(LexError {
                kind: LexErrorKind::UnterminatedSubst,
                pos: 5,
            })
        );
        assert_eq!(
            lex("$(echo $(pwd)"),
            Err(LexError {
                kind: LexErrorKind::UnterminatedSubst,
                pos: 0,
            })
        );
    }

    #[test]
    fn lexes_double_quoted_strings() {
        assert_eq!(
            kinds(r#""hello world" "" "a\"b" "a\$b" "a\\b" "C:\new" --name="Hor Tongan""#),
            vec![
                TokenKind::DoubleQuoteStart,
                TokenKind::DoubleQuoted(String::from("hello world")),
                TokenKind::DoubleQuoteEnd,
                TokenKind::Space,
                TokenKind::DoubleQuoteStart,
                TokenKind::DoubleQuoteEnd,
                TokenKind::Space,
                TokenKind::DoubleQuoteStart,
                TokenKind::DoubleQuoted(String::from("a\"b")),
                TokenKind::DoubleQuoteEnd,
                TokenKind::Space,
                TokenKind::DoubleQuoteStart,
                TokenKind::DoubleQuoted(String::from("a$b")),
                TokenKind::DoubleQuoteEnd,
                TokenKind::Space,
                TokenKind::DoubleQuoteStart,
                TokenKind::DoubleQuoted(String::from(r"a\b")),
                TokenKind::DoubleQuoteEnd,
                TokenKind::Space,
                TokenKind::DoubleQuoteStart,
                TokenKind::DoubleQuoted(String::from(r"C:\new")),
                TokenKind::DoubleQuoteEnd,
                TokenKind::Space,
                TokenKind::Word(String::from("--name=")),
                TokenKind::DoubleQuoteStart,
                TokenKind::DoubleQuoted(String::from("Hor Tongan")),
                TokenKind::DoubleQuoteEnd,
            ]
        );
        assert_eq!(
            kinds("\"a\\\nb\" \"c\\\r\nd\""),
            vec![
                TokenKind::DoubleQuoteStart,
                TokenKind::DoubleQuoted(String::from("ab")),
                TokenKind::DoubleQuoteEnd,
                TokenKind::Space,
                TokenKind::DoubleQuoteStart,
                TokenKind::DoubleQuoted(String::from("cd")),
                TokenKind::DoubleQuoteEnd,
            ]
        );
    }

    #[test]
    fn errors_on_unterminated_double_quote() {
        assert_eq!(
            lex("echo \"hello"),
            Err(LexError {
                kind: LexErrorKind::UnterminatedDoubleQuote,
                pos: 5,
            })
        );
        assert_eq!(
            lex("\"hello\\\""),
            Err(LexError {
                kind: LexErrorKind::UnterminatedDoubleQuote,
                pos: 0,
            })
        );
        assert_eq!(
            lex("\"hello\\"),
            Err(LexError {
                kind: LexErrorKind::UnterminatedDoubleQuote,
                pos: 0,
            })
        );
    }

    #[test]
    fn lexes_expansions_inside_double_quotes() {
        assert_eq!(
            kinds(r#""Hello, $name!" "${file}_2" "cost: $5 and $""#),
            vec![
                TokenKind::DoubleQuoteStart,
                TokenKind::DoubleQuoted(String::from("Hello, ")),
                TokenKind::Var(String::from("name")),
                TokenKind::DoubleQuoted(String::from("!")),
                TokenKind::DoubleQuoteEnd,
                TokenKind::Space,
                TokenKind::DoubleQuoteStart,
                TokenKind::Var(String::from("file")),
                TokenKind::DoubleQuoted(String::from("_2")),
                TokenKind::DoubleQuoteEnd,
                TokenKind::Space,
                TokenKind::DoubleQuoteStart,
                TokenKind::DoubleQuoted(String::from("cost: $5 and $")),
                TokenKind::DoubleQuoteEnd,
            ]
        );
        assert_eq!(
            kinds(r#""in $(echo "hi")" "\$name \${file} \$(pwd)""#),
            vec![
                TokenKind::DoubleQuoteStart,
                TokenKind::DoubleQuoted(String::from("in ")),
                TokenKind::SubstStart,
                TokenKind::Word(String::from("echo")),
                TokenKind::Space,
                TokenKind::DoubleQuoteStart,
                TokenKind::DoubleQuoted(String::from("hi")),
                TokenKind::DoubleQuoteEnd,
                TokenKind::SubstEnd,
                TokenKind::DoubleQuoteEnd,
                TokenKind::Space,
                TokenKind::DoubleQuoteStart,
                TokenKind::DoubleQuoted(String::from("$name ${file} $(pwd)")),
                TokenKind::DoubleQuoteEnd,
            ]
        );
    }

    #[test]
    fn errors_inside_double_quotes() {
        assert_eq!(
            lex("\"${file"),
            Err(LexError {
                kind: LexErrorKind::UnterminatedVariable,
                pos: 1,
            })
        );
        assert_eq!(
            lex("\"$(pwd"),
            Err(LexError {
                kind: LexErrorKind::UnterminatedSubst,
                pos: 1,
            })
        );
        assert_eq!(
            lex("\"$(pwd)"),
            Err(LexError {
                kind: LexErrorKind::UnterminatedDoubleQuote,
                pos: 0,
            })
        );
    }
}
