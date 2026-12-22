pub mod ast;
pub mod lexer;

use ast::{Chain, ChainOp, ChainStep, Command, Pipeline, Program, Redirect, Word, WordPart};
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

    let (program, pos) = parse_program(&tokens, 0)?;

    if let Some(token) = tokens.get(pos) {
        return Err(ParseError {
            kind: ParseErrorKind::UnexpectedToken,
            pos: token.start,
        });
    }

    Ok(program)
}

fn parse_program(tokens: &[Token], start: usize) -> Result<(Program, usize), ParseError> {
    let mut pos = skip_newlines(tokens, start);
    let mut chains = Vec::new();

    while let Some(token) = tokens.get(pos) {
        if token.kind == TokenKind::SubstEnd {
            break;
        }

        let (chain, next_pos) = parse_chain(tokens, pos)?;
        chains.push(chain);
        pos = skip_ignored(tokens, next_pos);

        match tokens.get(pos) {
            Some(token) if token.kind == TokenKind::Semi || token.kind == TokenKind::Newline => {
                pos = skip_newlines(tokens, pos + 1);
            }
            _ => break,
        }
    }

    Ok((Program { chains }, pos))
}

fn parse_chain(tokens: &[Token], start: usize) -> Result<(Chain, usize), ParseError> {
    let (first, mut pos) = parse_pipeline(tokens, start)?;
    let mut rest = Vec::new();

    while let Some(token) = tokens.get(pos) {
        let op = match token.kind {
            TokenKind::And => ChainOp::And,
            TokenKind::Or => ChainOp::Or,
            _ => break,
        };

        let op_pos = token.start;
        pos = skip_ignored(tokens, pos + 1);

        if pos == tokens.len() {
            return Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken,
                pos: op_pos,
            });
        }

        let (pipeline, next_pos) = parse_pipeline(tokens, pos)?;
        rest.push(ChainStep { op, pipeline });
        pos = next_pos;
    }

    Ok((Chain { first, rest }, pos))
}

fn parse_pipeline(tokens: &[Token], start: usize) -> Result<(Pipeline, usize), ParseError> {
    let (first, mut pos) = parse_command(tokens, start)?;
    let mut commands = vec![first];

    while let Some(token) = tokens.get(pos) {
        if token.kind != TokenKind::Pipe {
            break;
        }

        let pipe_pos = token.start;
        pos = skip_ignored(tokens, pos + 1);

        if pos == tokens.len() {
            return Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken,
                pos: pipe_pos,
            });
        }

        let (cmd, next_pos) = parse_command(tokens, pos)?;
        commands.push(cmd);
        pos = next_pos;
    }

    Ok((Pipeline { commands }, pos))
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
            TokenKind::SubstStart => {
                let (part, next_pos) = parse_subst(tokens, pos)?;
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
            TokenKind::SubstStart => {
                let (part, next_pos) = parse_subst(tokens, pos)?;
                parts.push(part);
                pos = next_pos;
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

fn parse_subst(tokens: &[Token], start: usize) -> Result<(WordPart, usize), ParseError> {
    let (program, pos) = parse_program(tokens, start + 1)?;

    match tokens.get(pos) {
        Some(token) if token.kind == TokenKind::SubstEnd => {
            Ok((WordPart::CommandSubst(program), pos + 1))
        }
        Some(token) => Err(ParseError {
            kind: ParseErrorKind::UnexpectedToken,
            pos: token.start,
        }),
        None => {
            let err_pos = match tokens.get(start) {
                Some(t) => t.start,
                None => 0,
            };
            Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken,
                pos: err_pos,
            })
        }
    }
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

fn skip_newlines(tokens: &[Token], mut pos: usize) -> usize {
    while let Some(token) = tokens.get(pos) {
        match token.kind {
            TokenKind::Space | TokenKind::Comment | TokenKind::Newline => pos += 1,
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

    #[test]
    fn parses_pipeline() {
        let program = parse("ls -la | sort > out.txt | head").expect("should parse");
        let cmds = &program.chains[0].first.commands;

        assert_eq!(cmds.len(), 3);
        assert_eq!(
            cmds[0].words,
            vec![
                Word {
                    parts: vec![WordPart::Literal(String::from("ls"))],
                },
                Word {
                    parts: vec![WordPart::Literal(String::from("-la"))],
                },
            ]
        );
        assert_eq!(cmds[1].words.len(), 1);
        assert_eq!(cmds[1].redirects.len(), 1);
        assert_eq!(cmds[2].words.len(), 1);
    }

    #[test]
    fn errors_on_bad_pipeline() {
        assert_eq!(
            parse("ls |"),
            Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken,
                pos: 3,
            })
        );
        assert_eq!(
            parse("ls | | sort"),
            Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken,
                pos: 5,
            })
        );
    }

    #[test]
    fn parses_chain_and_precedence() {
        let program = parse("a | b && c || d | e").expect("should parse");
        let chain = &program.chains[0];

        assert_eq!(chain.first.commands.len(), 2);
        assert_eq!(chain.rest.len(), 2);
        assert_eq!(chain.rest[0].op, ChainOp::And);
        assert_eq!(chain.rest[0].pipeline.commands.len(), 1);
        assert_eq!(chain.rest[1].op, ChainOp::Or);
        assert_eq!(chain.rest[1].pipeline.commands.len(), 2);
    }

    #[test]
    fn errors_on_bad_chain() {
        assert_eq!(
            parse("a &&"),
            Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken,
                pos: 2,
            })
        );
        assert_eq!(
            parse("a && || b"),
            Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken,
                pos: 5,
            })
        );
        assert_eq!(
            parse("&& a"),
            Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken,
                pos: 0,
            })
        );
    }

    #[test]
    fn parses_multiple_chains() {
        let program = parse("echo a; echo b\n\n# hi\necho c;").expect("should parse");
        assert_eq!(program.chains.len(), 3);

        let blank = parse("\n  # only comments\n\n").expect("should parse");
        assert!(blank.chains.is_empty());
    }

    #[test]
    fn errors_on_bad_semicolon() {
        assert_eq!(
            parse("; echo a"),
            Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken,
                pos: 0,
            })
        );
        assert_eq!(
            parse("echo a;; echo b"),
            Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken,
                pos: 7,
            })
        );
    }

    #[test]
    fn parses_command_substitution() {
        let program = parse("echo dir=$(ls | sort) $()").expect("should parse");
        let words = &program.chains[0].first.commands[0].words;

        assert_eq!(words.len(), 3);
        assert_eq!(words[1].parts[0], WordPart::Literal(String::from("dir=")));
        assert_eq!(
            words[1].parts[1],
            WordPart::CommandSubst(parse("ls | sort").expect("inner"))
        );
        assert_eq!(
            words[2].parts,
            vec![WordPart::CommandSubst(Program { chains: Vec::new() })]
        );

        let quoted = parse(r#"echo "in $(echo "hi")""#).expect("should parse");
        assert_eq!(
            quoted.chains[0].first.commands[0].words[1].parts,
            vec![WordPart::DoubleQuoted(vec![
                WordPart::Literal(String::from("in ")),
                WordPart::CommandSubst(parse(r#"echo "hi""#).expect("inner")),
            ])]
        );
    }

    #[test]
    fn errors_inside_command_substitution() {
        assert_eq!(
            parse("echo $(| ls)"),
            Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken,
                pos: 7,
            })
        );
        assert_eq!(
            parse("echo $(ls |)"),
            Err(ParseError {
                kind: ParseErrorKind::UnexpectedToken,
                pos: 11,
            })
        );
    }
}
