pub mod ast;
pub mod lexer;

use ast::{
    Chain, ChainOp, ChainStep, Command, IfBranch, IfStmt, Pipeline, Program, Redirect, Statement,
    Word, WordPart,
};
use lexer::{LexErrorKind, RedirectKind, Token, TokenKind, lex};

const MAX_BLOCK_DEPTH: usize = 64;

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
    NestingTooDeep,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StopMode {
    Top,
    IfBranch,
    Block,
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

    let (program, pos) = parse_program(&tokens, 0, StopMode::Top, 0)?;

    if pos < tokens.len() {
        return Err(unexpected_at(&tokens, pos));
    }

    Ok(program)
}

fn parse_program(
    tokens: &[Token],
    start: usize,
    stop: StopMode,
    depth: usize,
) -> Result<(Program, usize), ParseError> {
    let mut pos = skip_newlines(tokens, start);
    let mut statements = Vec::new();

    while pos < tokens.len() {
        if should_stop(tokens, pos, stop) {
            break;
        }

        let (stmt, next_pos) = parse_statement(tokens, pos, depth)?;
        statements.push(stmt);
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

fn parse_statement(
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<(Statement, usize), ParseError> {
    if keyword_at(tokens, start) == Some("if") {
        return parse_if(tokens, start, depth);
    }

    let (chain, next_pos) = parse_chain(tokens, start, depth)?;
    Ok((Statement::Chain(chain), next_pos))
}

fn parse_if(
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<(Statement, usize), ParseError> {
    let if_pos = tokens[start].start;

    if depth >= MAX_BLOCK_DEPTH {
        return Err(ParseError {
            kind: ParseErrorKind::NestingTooDeep,
            pos: if_pos,
        });
    }

    let mut pos = skip_ignored(tokens, start + 1);
    let mut branches = Vec::new();
    let mut else_body = None;

    loop {
        let (condition, next_pos) = parse_chain(tokens, pos, depth + 1)?;
        pos = expect_block_separator(tokens, skip_ignored(tokens, next_pos), if_pos)?;

        let (body, next_pos) = parse_program(tokens, pos, StopMode::IfBranch, depth + 1)?;
        branches.push(IfBranch { condition, body });
        pos = next_pos;

        match keyword_at(tokens, pos) {
            Some("end") => {
                return Ok((
                    Statement::If(IfStmt {
                        branches,
                        else_body,
                    }),
                    pos + 1,
                ));
            }
            Some("else") => {
                let after_else = skip_ignored(tokens, pos + 1);

                if keyword_at(tokens, after_else) == Some("if") {
                    pos = skip_ignored(tokens, after_else + 1);
                    continue;
                }

                pos = expect_block_separator(tokens, after_else, if_pos)?;
                let (body, next_pos) = parse_program(tokens, pos, StopMode::Block, depth + 1)?;
                else_body = Some(body);
                pos = next_pos;
                break;
            }
            _ => return Err(unclosed_block_error(tokens, pos, if_pos)),
        }
    }

    if keyword_at(tokens, pos) == Some("end") {
        Ok((
            Statement::If(IfStmt {
                branches,
                else_body,
            }),
            pos + 1,
        ))
    } else {
        Err(unclosed_block_error(tokens, pos, if_pos))
    }
}

fn expect_block_separator(
    tokens: &[Token],
    pos: usize,
    block_pos: usize,
) -> Result<usize, ParseError> {
    match tokens.get(pos) {
        Some(token) if token.kind == TokenKind::Semi || token.kind == TokenKind::Newline => {
            Ok(skip_newlines(tokens, pos + 1))
        }
        None => Err(ParseError {
            kind: ParseErrorKind::UnexpectedEnd,
            pos: block_pos,
        }),
        Some(_) => Err(unexpected_at(tokens, pos)),
    }
}

fn unclosed_block_error(tokens: &[Token], pos: usize, block_pos: usize) -> ParseError {
    if pos >= tokens.len() {
        ParseError {
            kind: ParseErrorKind::UnexpectedEnd,
            pos: block_pos,
        }
    } else {
        unexpected_at(tokens, pos)
    }
}

fn should_stop(tokens: &[Token], pos: usize, stop: StopMode) -> bool {
    if tokens[pos].kind == TokenKind::SubstEnd {
        return true;
    }

    match stop {
        StopMode::Top => false,
        StopMode::IfBranch => matches!(keyword_at(tokens, pos), Some("else" | "end")),
        StopMode::Block => matches!(keyword_at(tokens, pos), Some("end")),
    }
}

fn keyword_at(tokens: &[Token], pos: usize) -> Option<&str> {
    let token = tokens.get(pos)?;
    let TokenKind::Word(word) = &token.kind else {
        return None;
    };

    if token.end - token.start != word.len() {
        return None;
    }

    if let Some(next) = tokens.get(pos + 1)
        && is_word_part_token(&next.kind)
    {
        return None;
    }

    Some(word.as_str())
}

fn is_reserved_keyword(tokens: &[Token], pos: usize) -> bool {
    matches!(keyword_at(tokens, pos), Some("if" | "else" | "end"))
}

fn is_word_part_token(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Word(_)
            | TokenKind::SingleQuoted(_)
            | TokenKind::DoubleQuoteStart
            | TokenKind::Var(_)
            | TokenKind::SubstStart
    )
}

fn parse_chain(tokens: &[Token], start: usize, depth: usize) -> Result<(Chain, usize), ParseError> {
    let (first, mut pos) = parse_pipeline(tokens, start, depth)?;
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

        let (pipeline, next_pos) = parse_pipeline(tokens, pos, depth)?;
        rest.push(ChainStep { op, pipeline });
        pos = next_pos;
    }

    Ok((Chain { first, rest }, pos))
}

fn parse_pipeline(
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<(Pipeline, usize), ParseError> {
    let (first, mut pos) = parse_command(tokens, start, depth)?;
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

        let (cmd, next_pos) = parse_command(tokens, pos, depth)?;
        commands.push(cmd);
        pos = next_pos;
    }

    Ok((Pipeline { commands }, pos))
}

fn parse_command(
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<(Command, usize), ParseError> {
    let mut pos = start;
    let mut words = Vec::new();
    let mut redirects = Vec::new();

    while let Some(token) = tokens.get(pos) {
        if let TokenKind::Redirect(kind) = token.kind {
            let (redir, next_pos) = parse_redirect(tokens, pos, kind, token.start, depth)?;
            redirects.push(redir);
            pos = skip_ignored(tokens, next_pos);
            continue;
        }

        if words.is_empty() && is_reserved_keyword(tokens, pos) {
            return Err(unexpected_at(tokens, pos));
        }

        match parse_word(tokens, pos, depth)? {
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
    depth: usize,
) -> Result<(Redirect, usize), ParseError> {
    if kind == RedirectKind::ErrToOut {
        return Ok((Redirect { kind, target: None }, start + 1));
    }

    let target_pos = skip_ignored(tokens, start + 1);

    match parse_word(tokens, target_pos, depth)? {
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

fn parse_word(
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<Option<(Word, usize)>, ParseError> {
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
                let (part, next_pos) = parse_double_quoted(tokens, pos, depth)?;
                parts.push(part);
                pos = next_pos;
            }
            TokenKind::SubstStart => {
                let (part, next_pos) = parse_subst(tokens, pos, depth)?;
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

fn parse_double_quoted(
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<(WordPart, usize), ParseError> {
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
                let (part, next_pos) = parse_subst(tokens, pos, depth)?;
                parts.push(part);
                pos = next_pos;
            }
            _ => return Err(unexpected_at(tokens, pos)),
        }
    }

    Err(unexpected_at(tokens, start))
}

fn parse_subst(
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<(WordPart, usize), ParseError> {
    let (program, pos) = parse_program(tokens, start + 1, StopMode::Top, depth)?;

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
            ("end", ParseErrorKind::UnexpectedToken, 0),
            ("else", ParseErrorKind::UnexpectedToken, 0),
            ("if", ParseErrorKind::UnexpectedToken, 2),
            ("if;", ParseErrorKind::UnexpectedToken, 2),
            ("if end; echo a; end", ParseErrorKind::UnexpectedToken, 3),
            ("if true; echo a", ParseErrorKind::UnexpectedEnd, 0),
            (
                "if true; echo a; else foo; end",
                ParseErrorKind::UnexpectedToken,
                22,
            ),
            (
                "if true; echo a; else; echo b; else; echo c; end",
                ParseErrorKind::UnexpectedToken,
                31,
            ),
            (
                "if true; echo a; end echo b",
                ParseErrorKind::UnexpectedToken,
                21,
            ),
            (
                "echo $(if true; echo a)",
                ParseErrorKind::UnexpectedToken,
                22,
            ),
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
    fn parses_if_else_if_else_and_nested_blocks() {
        let multi = "if test -f a && test -r a\n  echo a\nelse if test -d b\n  echo b\nelse\n  echo c\nend\necho done";
        let program = parse(multi).expect("multiline if should parse");
        assert_eq!(program.statements.len(), 2);

        match &program.statements[0] {
            Statement::If(stmt) => {
                assert_eq!(stmt.branches.len(), 2);
                assert_eq!(stmt.branches[0].condition.rest.len(), 1);
                assert_eq!(stmt.branches[0].body.statements.len(), 1);
                assert_eq!(stmt.branches[1].body.statements.len(), 1);
                assert!(
                    stmt.else_body
                        .as_ref()
                        .is_some_and(|b| b.statements.len() == 1)
                );
            }
            other => panic!("expected if statement, got {other:?}"),
        }

        let one_line = parse("if true; end; echo if else end; 'end' \\if").expect("keywords");
        assert_eq!(one_line.statements.len(), 3);
        assert!(matches!(
            &one_line.statements[0],
            Statement::If(IfStmt {
                branches,
                else_body: None,
            }) if branches.len() == 1 && branches[0].body.statements.is_empty()
        ));

        let nested = parse("if a\n  echo 1\nelse\n  if b\n    echo 2\n  end\nend")
            .expect("nested if inside else should parse");

        match &nested.statements[0] {
            Statement::If(stmt) => {
                assert_eq!(stmt.branches.len(), 1);
                let else_body = stmt.else_body.as_ref().expect("else body");
                assert!(matches!(else_body.statements[0], Statement::If(_)));
            }
            other => panic!("expected outer if, got {other:?}"),
        }

        let in_subst = parse("echo $(if true; echo ok; end)").expect("if inside subst");
        assert_eq!(in_subst.statements.len(), 1);
    }

    #[test]
    fn never_panics_on_messy_inputs() {
        let alphabet = [
            "a", " ", "\t", "\n", "\r\n", "'", "\"", "\\", "\\\n", "$", "${", "}", "$(", "(", ")",
            "|", "||", "&&", ";", "#", "<", ">", ">>", "2>", "2>>", "2>&1", "2>&10", "&>", "&>>",
            "if", "else", "end", "é", "🚀", "\0",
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

        let deep_if = "if true; ".repeat(100) + &"end; ".repeat(100);
        assert!(matches!(
            parse(&deep_if),
            Err(ParseError {
                kind: ParseErrorKind::NestingTooDeep,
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
            "if test -f a",
            "if test -f a\n  echo ok",
            "if test -f a\n  echo ok\nelse",
            "if test -f a\n  echo ok\nelse if test -d a",
            "if true; echo end",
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
            "if",
            "if;",
            "end",
            "if true; echo ok; end",
            "echo $(if true; echo a)",
        ];

        for input in complete_or_invalid {
            assert!(!is_incomplete(input), "expected not incomplete: {input:?}");
        }
    }
}
