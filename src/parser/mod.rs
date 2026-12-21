pub mod ast;
pub mod lexer;

use ast::{Chain, Command, Pipeline, Program, Redirect, Word, WordPart};
use lexer::{LexErrorKind, RedirectKind, Token, TokenKind, lex};

#[derive(Debug, PartialEq, Eq)]
pub struct ParseError {
    pub kind: ParseErrorKind,
    pub pos: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ParseErrorKind {
    Lex(LexErrorKind),
    UnexpectedToken,
    MissingRedirectTarget,
}

pub fn parse(input: &str) -> Result<Program, ParseError> {
    let tokens = match lex(input) {
        Ok(tokens) => tokens,
        Err(err) => {
            return Err(ParseError {
                kind: ParseErrorKind::Lex(err.kind),
                pos: err.pos,
            });
        }
    };

    let pos = skip_ignored(&tokens, 0);
    if pos == tokens.len() {
        return Ok(Program { chains: Vec::new() });
    }

    let (command, pos) = parse_command(&tokens, pos)?;

    if let Some(token) = tokens.get(pos) {
        return Err(ParseError {
            kind: ParseErrorKind::UnexpectedToken,
            pos: token.start,
        });
    }

    Ok(Program {
        chains: vec![Chain {
            first: Pipeline {
                commands: vec![command],
            },
            rest: Vec::new(),
        }],
    })
}

fn parse_command(tokens: &[Token], start: usize) -> Result<(Command, usize), ParseError> {
    let mut pos = start;
    let mut words = Vec::new();
    let mut redirects = Vec::new();

    while let Some(token) = tokens.get(pos) {
        if let TokenKind::Redirect(kind) = token.kind {
            let (redir, next_pos) = parse_redirect(tokens, pos, kind, token.start)?;
            redirects.push(redir);
            pos = skip_ignored(tokens, next_pos);
            continue;
        }

        match parse_word(tokens, pos)? {
            Some((word, next_pos)) => {
                words.push(word);
                pos = skip_ignored(tokens, next_pos);
            }
            None => break,
        }
    }

    if words.is_empty() {
        let err_pos = match tokens.get(start) {
            Some(token) => token.start,
            None => 0,
        };
        return Err(ParseError {
            kind: ParseErrorKind::UnexpectedToken,
            pos: err_pos,
        });
    }

    Ok((Command { words, redirects }, pos))
}

fn parse_redirect(
    tokens: &[Token],
    start: usize,
    kind: RedirectKind,
    op_pos: usize,
) -> Result<(Redirect, usize), ParseError> {
    if kind == RedirectKind::ErrToOut {
        return Ok((Redirect { kind, target: None }, start + 1));
    }

    let target_pos = skip_ignored(tokens, start + 1);

    match parse_word(tokens, target_pos)? {
        Some((word, next_pos)) => Ok((
            Redirect {
                kind,
                target: Some(word),
            },
            next_pos,
        )),
        None => Err(ParseError {
            kind: ParseErrorKind::MissingRedirectTarget,
            pos: op_pos,
        }),
    }
}

fn parse_word(tokens: &[Token], start: usize) -> Result<Option<(Word, usize)>, ParseError> {
    let mut pos = start;
    let mut parts = Vec::new();

    while let Some(token) = tokens.get(pos) {
        match &token.kind {
            TokenKind::Word(text) | TokenKind::SingleQuoted(text) => {
                parts.push(WordPart::Literal(text.clone()));
                pos += 1;
            }
            TokenKind::Var(name) => {
                parts.push(WordPart::Var(name.clone()));
                pos += 1;
            }
            TokenKind::DoubleQuoteStart => {
                let (part, next_pos) = parse_double_quoted(tokens, pos)?;
                parts.push(part);
                pos = next_pos;
            }
            _ => break,
        }
    }

    if parts.is_empty() {
        return Ok(None);
    }

    Ok(Some((Word { parts }, pos)))
}

fn parse_double_quoted(tokens: &[Token], start: usize) -> Result<(WordPart, usize), ParseError> {
    let mut pos = start + 1;
    let mut parts = Vec::new();

    while let Some(token) = tokens.get(pos) {
        match &token.kind {
            TokenKind::DoubleQuoteEnd => {
                return Ok((WordPart::DoubleQuoted(parts), pos + 1));
            }
            TokenKind::DoubleQuoted(text) => {
                parts.push(WordPart::Literal(text.clone()));
                pos += 1;
            }
            TokenKind::Var(name) => {
                parts.push(WordPart::Var(name.clone()));
                pos += 1;
            }
            _ => {
                return Err(ParseError {
                    kind: ParseErrorKind::UnexpectedToken,
                    pos: token.start,
                });
            }
        }
    }

    let err_pos = match tokens.get(start) {
        Some(t) => t.start,
        None => 0,
    };

    Err(ParseError {
        kind: ParseErrorKind::UnexpectedToken,
        pos: err_pos,
    })
}

fn skip_ignored(tokens: &[Token], mut pos: usize) -> usize {
    while let Some(token) = tokens.get(pos) {
        match token.kind {
            TokenKind::Space | TokenKind::Comment => pos += 1,
            _ => break,
        }
    }

    pos
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_empty_and_comment_only() {
        assert_eq!(parse(""), Ok(Program { chains: Vec::new() }));
        assert_eq!(
            parse("  # just a comment"),
            Ok(Program { chains: Vec::new() })
        );
    }

    #[test]
    fn parses_simple_command_and_glued_words() {
        let program = parse("echo --name='Hor Tongan' ${file}_2 ''").expect("should parse");
        let words = &program.chains[0].first.commands[0].words;

        assert_eq!(
            words,
            &vec![
                Word {
                    parts: vec![WordPart::Literal(String::from("echo"))],
                },
                Word {
                    parts: vec![
                        WordPart::Literal(String::from("--name=")),
                        WordPart::Literal(String::from("Hor Tongan")),
                    ],
                },
                Word {
                    parts: vec![
                        WordPart::Var(String::from("file")),
                        WordPart::Literal(String::from("_2")),
                    ],
                },
                Word {
                    parts: vec![WordPart::Literal(String::new())],
                },
            ]
        );
    }

    #[test]
    fn propagates_lex_error() {
        assert_eq!(
            parse("echo 'unclosed"),
            Err(ParseError {
                kind: ParseErrorKind::Lex(LexErrorKind::UnterminatedSingleQuote),
                pos: 5,
            })
        );
    }

    #[test]
    fn errors_on_unexpected_token() {
        assert_eq!(
            parse("| ls"),
            Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken,
                pos: 0,
            })
        );
    }

    #[test]
    fn parses_double_quoted_words() {
        let program =
            parse(r#"echo "Hello, $name!" "" --name="Hor Tongan""#).expect("should parse");
        let words = &program.chains[0].first.commands[0].words;

        assert_eq!(
            words,
            &vec![
                Word {
                    parts: vec![WordPart::Literal(String::from("echo"))],
                },
                Word {
                    parts: vec![WordPart::DoubleQuoted(vec![
                        WordPart::Literal(String::from("Hello, ")),
                        WordPart::Var(String::from("name")),
                        WordPart::Literal(String::from("!")),
                    ])],
                },
                Word {
                    parts: vec![WordPart::DoubleQuoted(Vec::new())],
                },
                Word {
                    parts: vec![
                        WordPart::Literal(String::from("--name=")),
                        WordPart::DoubleQuoted(vec![WordPart::Literal(String::from("Hor Tongan"))]),
                    ],
                },
            ]
        );
    }

    #[test]
    fn parses_command_redirections() {
        let program = parse("< in.txt sort >out.txt 2>&1").expect("should parse");
        let cmd = &program.chains[0].first.commands[0];

        assert_eq!(
            cmd.words,
            vec![Word {
                parts: vec![WordPart::Literal(String::from("sort"))],
            }]
        );
        assert_eq!(
            cmd.redirects,
            vec![
                Redirect {
                    kind: RedirectKind::In,
                    target: Some(Word {
                        parts: vec![WordPart::Literal(String::from("in.txt"))],
                    }),
                },
                Redirect {
                    kind: RedirectKind::Out,
                    target: Some(Word {
                        parts: vec![WordPart::Literal(String::from("out.txt"))],
                    }),
                },
                Redirect {
                    kind: RedirectKind::ErrToOut,
                    target: None,
                },
            ]
        );
    }

    #[test]
    fn errors_on_bad_redirections() {
        assert_eq!(
            parse("echo hi >"),
            Err(ParseError {
                kind: ParseErrorKind::MissingRedirectTarget,
                pos: 8,
            })
        );
        assert_eq!(
            parse("echo hi > | sort"),
            Err(ParseError {
                kind: ParseErrorKind::MissingRedirectTarget,
                pos: 8,
            })
        );
        assert_eq!(
            parse("> out.txt"),
            Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken,
                pos: 0,
            })
        );
    }
}
