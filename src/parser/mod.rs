pub mod ast;
pub mod lexer;

use ast::{
    Chain, ChainOp, ChainStep, Command, Pipeline, Program, Redirect, Statement, Word, WordPart,
};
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
    UnexpectedEnd,
    MissingRedirectTarget,
}

pub fn is_incomplete(input: &str) -> bool {
    matches!(
        parse(input),
        Err(ParseError {
            kind: ParseErrorKind::UnexpectedEnd
                | ParseErrorKind::Lex(
                    LexErrorKind::TrailingBackslash
                        | LexErrorKind::UnterminatedSingleQuote
                        | LexErrorKind::UnterminatedDoubleQuote
                        | LexErrorKind::UnterminatedSubst
                ),
            ..
        })
    )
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

    if pos < tokens.len() {
        return Err(unexpected_at(&tokens, pos));
    }

    Ok(program)
}

fn parse_program(tokens: &[Token], start: usize) -> Result<(Program, usize), ParseError> {
    let mut pos = skip_newlines(tokens, start);
    let mut statements = Vec::new();

    while let Some(token) = tokens.get(pos) {
        if token.kind == TokenKind::SubstEnd {
            break;
        }

        let (chain, next_pos) = parse_chain(tokens, pos)?;
        statements.push(Statement::Chain(chain));
        pos = skip_ignored(tokens, next_pos);

        match tokens.get(pos) {
            Some(token) if token.kind == TokenKind::Semi || token.kind == TokenKind::Newline => {
                pos = skip_newlines(tokens, pos + 1);
            }
            _ => break,
        }
    }

    Ok((Program { statements }, pos))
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
        pos = skip_newlines(tokens, pos + 1);

        if pos == tokens.len() {
            return Err(ParseError {
                kind: ParseErrorKind::UnexpectedEnd,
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
        pos = skip_newlines(tokens, pos + 1);

        if pos == tokens.len() {
            return Err(ParseError {
                kind: ParseErrorKind::UnexpectedEnd,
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
        return Err(unexpected_at(tokens, start));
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
            _ => return Err(unexpected_at(tokens, pos)),
        }
    }

    Err(unexpected_at(tokens, start))
}

fn parse_subst(tokens: &[Token], start: usize) -> Result<(WordPart, usize), ParseError> {
    let (program, pos) = parse_program(tokens, start + 1)?;

    match tokens.get(pos) {
        Some(token) if token.kind == TokenKind::SubstEnd => {
            Ok((WordPart::CommandSubst(program), pos + 1))
        }
        Some(_) => Err(unexpected_at(tokens, pos)),
        None => Err(unexpected_at(tokens, start)),
    }
}

fn unexpected_at(tokens: &[Token], pos: usize) -> ParseError {
    let err_pos = match tokens.get(pos) {
        Some(token) => token.start,
        None => tokens.last().map_or(0, |token| token.end),
    };

    ParseError {
        kind: ParseErrorKind::UnexpectedToken,
        pos: err_pos,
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

    fn lit(s: &str) -> WordPart {
        WordPart::Literal(String::from(s))
    }

    fn var(s: &str) -> WordPart {
        WordPart::Var(String::from(s))
    }

    fn word(s: &str) -> Word {
        Word {
            parts: vec![lit(s)],
        }
    }

    fn first_chain(program: &Program) -> &Chain {
        match &program.statements[0] {
            Statement::Chain(chain) => chain,
            other => panic!("expected chain statement, got {other:?}"),
        }
    }

    #[test]
    fn parses_empty_and_comment_only() {
        assert_eq!(
            parse(""),
            Ok(Program {
                statements: Vec::new()
            })
        );
        assert_eq!(
            parse("  # just a comment"),
            Ok(Program {
                statements: Vec::new()
            })
        );
        assert_eq!(
            parse("\n  # only comments\n\n"),
            Ok(Program {
                statements: Vec::new()
            })
        );
    }

    #[test]
    fn parses_simple_command_and_glued_words() {
        let program = parse("echo --name='Hor Tongan' ${file}_2 ''").expect("should parse");
        let words = &first_chain(&program).first.commands[0].words;

        assert_eq!(
            words,
            &vec![
                word("echo"),
                Word {
                    parts: vec![lit("--name="), lit("Hor Tongan")],
                },
                Word {
                    parts: vec![var("file"), lit("_2")],
                },
                word(""),
            ]
        );
    }

    #[test]
    fn parses_double_quoted_words() {
        let program =
            parse(r#"echo "Hello, $name!" "" --name="Hor Tongan""#).expect("should parse");
        let words = &first_chain(&program).first.commands[0].words;

        assert_eq!(
            words,
            &vec![
                word("echo"),
                Word {
                    parts: vec![WordPart::DoubleQuoted(vec![
                        lit("Hello, "),
                        var("name"),
                        lit("!"),
                    ])],
                },
                Word {
                    parts: vec![WordPart::DoubleQuoted(Vec::new())],
                },
                Word {
                    parts: vec![
                        lit("--name="),
                        WordPart::DoubleQuoted(vec![lit("Hor Tongan")]),
                    ],
                },
            ]
        );
    }

    #[test]
    fn parses_command_redirections() {
        let program = parse("< in.txt sort >out.txt 2>&1").expect("should parse");
        let cmd = &first_chain(&program).first.commands[0];

        assert_eq!(cmd.words, vec![word("sort")]);
        assert_eq!(
            cmd.redirects,
            vec![
                Redirect {
                    kind: RedirectKind::In,
                    target: Some(word("in.txt")),
                },
                Redirect {
                    kind: RedirectKind::Out,
                    target: Some(word("out.txt")),
                },
                Redirect {
                    kind: RedirectKind::ErrToOut,
                    target: None,
                },
            ]
        );
    }

    #[test]
    fn parses_pipeline_and_multiline_operators() {
        let program = parse("ls -la | sort > out.txt | head").expect("should parse");
        let cmds = &first_chain(&program).first.commands;
        assert_eq!(cmds.len(), 3);
        assert_eq!(cmds[0].words, vec![word("ls"), word("-la")]);
        assert_eq!(cmds[1].redirects.len(), 1);
        assert_eq!(cmds[2].words, vec![word("head")]);

        let multiline = parse("ls |\n# pipe note\nsort &&\necho ok ||\necho fail")
            .expect("multiline operators should parse");
        let chain = first_chain(&multiline);
        assert_eq!(chain.first.commands.len(), 2);
        assert_eq!(chain.rest.len(), 2);
        assert_eq!(chain.rest[0].op, ChainOp::And);
        assert_eq!(chain.rest[1].op, ChainOp::Or);
    }

    #[test]
    fn parses_chain_and_multiple_statements() {
        let program = parse("a | b && c || d | e; f\n\n# hi\ng;").expect("should parse");
        assert_eq!(program.statements.len(), 3);

        let chain = first_chain(&program);
        assert_eq!(chain.first.commands.len(), 2);
        assert_eq!(chain.rest.len(), 2);
        assert_eq!(chain.rest[0].op, ChainOp::And);
        assert_eq!(chain.rest[0].pipeline.commands.len(), 1);
        assert_eq!(chain.rest[1].op, ChainOp::Or);
        assert_eq!(chain.rest[1].pipeline.commands.len(), 2);
    }

    #[test]
    fn parses_command_substitution() {
        let program = parse("echo dir=$(ls | sort) $()").expect("should parse");
        let words = &first_chain(&program).first.commands[0].words;

        assert_eq!(words.len(), 3);
        assert_eq!(words[1].parts[0], lit("dir="));
        assert_eq!(
            words[1].parts[1],
            WordPart::CommandSubst(parse("ls | sort").expect("inner"))
        );
        assert_eq!(
            words[2].parts,
            vec![WordPart::CommandSubst(Program {
                statements: Vec::new()
            })]
        );

        let quoted = parse(r#"echo "in $(echo "hi")""#).expect("should parse");
        assert_eq!(
            first_chain(&quoted).first.commands[0].words[1].parts,
            vec![WordPart::DoubleQuoted(vec![
                lit("in "),
                WordPart::CommandSubst(parse(r#"echo "hi""#).expect("inner")),
            ])]
        );
    }

    #[test]
    fn parse_valid_table() {
        let cases = [
            ("echo hi", 1, 1),
            ("a | b | c", 1, 3),
            ("a && b || c; d\ne", 3, 1),
            ("echo $(echo (a b)) > out.txt 2>> err.txt &>> all.txt", 1, 1),
            ("echo a\\\nb \"${x}_1\" 'it\\'s ok'", 1, 1),
            ("echo a; # trailing comment\n", 1, 1),
        ];

        for (input, expected_stmts, first_stages) in cases {
            let program = parse(input).expect("valid input should parse");
            assert_eq!(program.statements.len(), expected_stmts, "input: {input:?}");
            assert_eq!(
                first_chain(&program).first.commands.len(),
                first_stages,
                "input: {input:?}"
            );
        }
    }

    #[test]
    fn parse_error_table() {
        let cases = [
            (
                "echo 'unclosed",
                ParseErrorKind::Lex(LexErrorKind::UnterminatedSingleQuote),
                5,
            ),
            (
                "echo \"unclosed",
                ParseErrorKind::Lex(LexErrorKind::UnterminatedDoubleQuote),
                5,
            ),
            (
                "echo ${unclosed",
                ParseErrorKind::Lex(LexErrorKind::UnterminatedVariable),
                5,
            ),
            (
                "echo ${1bad}",
                ParseErrorKind::Lex(LexErrorKind::InvalidVariable),
                5,
            ),
            (
                "echo $(pwd",
                ParseErrorKind::Lex(LexErrorKind::UnterminatedSubst),
                5,
            ),
            (
                r"echo hi\",
                ParseErrorKind::Lex(LexErrorKind::TrailingBackslash),
                7,
            ),
            (
                "echo hi 2>&10",
                ParseErrorKind::Lex(LexErrorKind::InvalidRedirect),
                8,
            ),
            ("| ls", ParseErrorKind::UnexpectedToken, 0),
            ("> out.txt", ParseErrorKind::UnexpectedToken, 0),
            ("echo hi >", ParseErrorKind::MissingRedirectTarget, 8),
            ("echo hi > | sort", ParseErrorKind::MissingRedirectTarget, 8),
            ("ls |", ParseErrorKind::UnexpectedEnd, 3),
            ("ls |\n", ParseErrorKind::UnexpectedEnd, 3),
            ("ls | | sort", ParseErrorKind::UnexpectedToken, 5),
            ("a &&", ParseErrorKind::UnexpectedEnd, 2),
            ("a &&\n", ParseErrorKind::UnexpectedEnd, 2),
            ("a && || b", ParseErrorKind::UnexpectedToken, 5),
            ("&& a", ParseErrorKind::UnexpectedToken, 0),
            ("; echo a", ParseErrorKind::UnexpectedToken, 0),
            ("echo a;; echo b", ParseErrorKind::UnexpectedToken, 7),
            ("echo $(| ls)", ParseErrorKind::UnexpectedToken, 7),
            ("echo $(ls |)", ParseErrorKind::UnexpectedToken, 11),
        ];

        for (input, kind, pos) in cases {
            assert_eq!(
                parse(input),
                Err(ParseError { kind, pos }),
                "input: {input:?}"
            );
        }
    }

    #[test]
    fn never_panics_on_messy_inputs() {
        let alphabet = [
            "a", " ", "\t", "\n", "\r\n", "'", "\"", "\\", "\\\n", "$", "${", "}", "$(", "(", ")",
            "|", "||", "&&", ";", "#", "<", ">", ">>", "2>", "2>>", "2>&1", "2>&10", "&>", "&>>",
            "é", "🚀", "\0",
        ];
        let mut seed: u64 = 0x1234_5678_9abc_def0;

        for case in 0..5000 {
            let len = (case % 32) + 1;
            let mut input = String::new();

            for _ in 0..len {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let idx = (seed >> 33) as usize % alphabet.len();
                input.push_str(alphabet[idx]);
            }

            if let Err(err) = parse(&input) {
                assert!(
                    err.pos <= input.len() && input.is_char_boundary(err.pos),
                    "invalid error pos {} for input {input:?}",
                    err.pos
                );
            }
        }

        let deep = "$(".repeat(100) + &")".repeat(100);
        assert!(matches!(
            parse(&deep),
            Err(ParseError {
                kind: ParseErrorKind::Lex(LexErrorKind::NestingTooDeep),
                ..
            })
        ));
    }

    #[test]
    fn detects_incomplete_multiline_inputs() {
        let incomplete = [
            "echo 'open",
            "echo \"open",
            "echo $(ls",
            r"echo hi\",
            "ls |",
            "ls |\n",
            "a &&",
            "a || # wait",
        ];

        for input in incomplete {
            assert!(is_incomplete(input), "expected incomplete: {input:?}");
        }

        let complete_or_invalid = [
            "",
            "echo hi",
            "echo 'closed'",
            "ls |\nsort",
            "| ls",
            "ls | | sort",
            "echo hi >",
            "echo ${unclosed",
            "echo ${1bad}",
            "echo $(ls |)",
        ];

        for input in complete_or_invalid {
            assert!(!is_incomplete(input), "expected not incomplete: {input:?}");
        }
    }
}
