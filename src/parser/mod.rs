pub mod ast;
pub mod lexer;

use std::path::is_separator;

use ast::{
    Chain, ChainOp, ChainStep, Command, ForStmt, FunctionDef, IfBranch, IfStmt, Pipeline, Program,
    Redirect, Statement, WhileStmt, Word, WordPart,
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

    let (program, pos) = parse_program(input, &tokens, 0, StopMode::Top, 0)?;

    if pos < tokens.len() {
        return Err(unexpected_at(&tokens, pos));
    }

    Ok(program)
}

fn parse_program(
    input: &str,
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

        let (stmt, next_pos) = parse_statement(input, tokens, pos, depth)?;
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
    input: &str,
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<(Statement, usize), ParseError> {
    match keyword_at(tokens, start) {
        Some("if") => parse_if(input, tokens, start, depth),
        Some("for") => parse_for(input, tokens, start, depth),
        Some("while") => parse_while(input, tokens, start, depth),
        Some("function") => parse_function(input, tokens, start, depth),
        _ => {
            let (chain, next_pos) = parse_chain(input, tokens, start, depth)?;
            Ok((Statement::Chain(chain), next_pos))
        }
    }
}

fn parse_if(
    input: &str,
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<(Statement, usize), ParseError> {
    let if_pos = tokens[start].start;
    check_block_depth(depth, if_pos)?;

    let mut pos = skip_ignored(tokens, start + 1);
    let mut branches = Vec::new();

    loop {
        let (condition, next_pos) = parse_chain(input, tokens, pos, depth + 1)?;
        pos = expect_block_separator(tokens, skip_ignored(tokens, next_pos), if_pos)?;

        let (body, next_pos) = parse_program(input, tokens, pos, StopMode::IfBranch, depth + 1)?;
        branches.push(IfBranch { condition, body });
        pos = next_pos;

        match keyword_at(tokens, pos) {
            Some("end") => {
                return Ok((
                    Statement::If(IfStmt {
                        branches,
                        else_body: None,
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
                let (else_body, next_pos) =
                    parse_block_body(input, tokens, pos, if_pos, depth + 1)?;
                return Ok((
                    Statement::If(IfStmt {
                        branches,
                        else_body: Some(else_body),
                    }),
                    next_pos,
                ));
            }
            _ => return Err(unclosed_block_error(tokens, pos, if_pos)),
        }
    }
}

fn parse_for(
    input: &str,
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<(Statement, usize), ParseError> {
    let for_pos = tokens[start].start;
    check_block_depth(depth, for_pos)?;

    let var_pos = skip_ignored(tokens, start + 1);
    let Some(var) = keyword_at(tokens, var_pos).filter(|name| is_valid_var_name(name)) else {
        return Err(unexpected_at(tokens, var_pos));
    };

    let in_pos = skip_ignored(tokens, var_pos + 1);

    if keyword_at(tokens, in_pos) != Some("in") {
        return Err(unexpected_at(tokens, in_pos));
    }

    let mut pos = skip_ignored(tokens, in_pos + 1);
    let mut items = Vec::new();

    while let Some((word, next_pos)) = parse_word(input, tokens, pos, depth + 1)? {
        items.push(word);
        pos = skip_ignored(tokens, next_pos);
    }

    pos = expect_block_separator(tokens, pos, for_pos)?;
    let (body, next_pos) = parse_block_body(input, tokens, pos, for_pos, depth + 1)?;

    Ok((
        Statement::For(ForStmt {
            var: String::from(var),
            items,
            body,
        }),
        next_pos,
    ))
}

fn parse_while(
    input: &str,
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<(Statement, usize), ParseError> {
    let while_pos = tokens[start].start;
    check_block_depth(depth, while_pos)?;

    let pos = skip_ignored(tokens, start + 1);
    let (condition, next_pos) = parse_chain(input, tokens, pos, depth + 1)?;
    let body_pos = expect_block_separator(tokens, skip_ignored(tokens, next_pos), while_pos)?;
    let (body, end_pos) = parse_block_body(input, tokens, body_pos, while_pos, depth + 1)?;

    Ok((Statement::While(WhileStmt { condition, body }), end_pos))
}

fn parse_function(
    input: &str,
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<(Statement, usize), ParseError> {
    let fn_pos = tokens[start].start;
    check_block_depth(depth, fn_pos)?;

    let name_pos = skip_ignored(tokens, start + 1);
    let Some(name) = keyword_at(tokens, name_pos).filter(|name| is_valid_command_name(name)) else {
        return Err(unexpected_at(tokens, name_pos));
    };

    let body_pos = expect_block_separator(tokens, skip_ignored(tokens, name_pos + 1), fn_pos)?;
    let (body, end_pos) = parse_block_body(input, tokens, body_pos, fn_pos, depth + 1)?;

    Ok((
        Statement::Function(FunctionDef {
            name: String::from(name),
            body,
        }),
        end_pos,
    ))
}

fn check_block_depth(depth: usize, block_pos: usize) -> Result<(), ParseError> {
    if depth >= MAX_BLOCK_DEPTH {
        return Err(ParseError {
            kind: ParseErrorKind::NestingTooDeep,
            pos: block_pos,
        });
    }

    Ok(())
}

fn parse_block_body(
    input: &str,
    tokens: &[Token],
    start: usize,
    block_pos: usize,
    depth: usize,
) -> Result<(Program, usize), ParseError> {
    let (body, pos) = parse_program(input, tokens, start, StopMode::Block, depth)?;

    if keyword_at(tokens, pos) == Some("end") {
        Ok((body, pos + 1))
    } else {
        Err(unclosed_block_error(tokens, pos, block_pos))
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

fn is_keyword(word: &str) -> bool {
    matches!(word, "if" | "else" | "for" | "while" | "function" | "end")
}

fn is_reserved_keyword(tokens: &[Token], pos: usize) -> bool {
    keyword_at(tokens, pos).is_some_and(is_keyword)
}

fn is_valid_var_name(name: &str) -> bool {
    let mut chars = name.chars();

    let Some(first) = chars.next() else {
        return false;
    };

    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

pub(crate) fn is_valid_command_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !is_keyword(name)
        && !name.contains(['/', '\\', '='])
        && !name.chars().any(char::is_whitespace)
}

pub fn format_error(input: &str, err: &ParseError) -> String {
    let prefix = input.get(..err.pos).unwrap_or(input);
    let line_num = prefix.matches('\n').count() + 1;
    let last_line = match prefix.rfind('\n') {
        Some(idx) => &prefix[idx + 1..],
        None => prefix,
    };
    let col = last_line.chars().count() + 1;

    let location = if line_num == 1 {
        format!("column {col}")
    } else {
        format!("line {line_num}, column {col}")
    };

    let detail = match &err.kind {
        ParseErrorKind::UnexpectedToken => "unexpected token",
        ParseErrorKind::UnexpectedEnd => "unexpected end of input",
        ParseErrorKind::MissingRedirectTarget => "missing redirection target",
        ParseErrorKind::NestingTooDeep => "block nesting too deep",
        ParseErrorKind::Lex(LexErrorKind::TrailingBackslash) => "trailing backslash",
        ParseErrorKind::Lex(LexErrorKind::UnterminatedSingleQuote) => "unterminated single quote",
        ParseErrorKind::Lex(LexErrorKind::UnterminatedDoubleQuote) => "unterminated double quote",
        ParseErrorKind::Lex(LexErrorKind::UnterminatedVariable) => "unterminated variable",
        ParseErrorKind::Lex(LexErrorKind::InvalidVariable) => "invalid variable name",
        ParseErrorKind::Lex(LexErrorKind::UnterminatedSubst) => "unterminated command substitution",
        ParseErrorKind::Lex(LexErrorKind::NestingTooDeep) => {
            "command substitution nested too deeply"
        }
        ParseErrorKind::Lex(LexErrorKind::InvalidRedirect) => "invalid redirection",
    };

    format!("syntax error at {location}: {detail}")
}

fn is_word_part_token(kind: &TokenKind) -> bool {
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

fn parse_chain(
    input: &str,
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<(Chain, usize), ParseError> {
    let (first, mut pos) = parse_pipeline(input, tokens, start, depth)?;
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

        let (pipeline, next_pos) = parse_pipeline(input, tokens, pos, depth)?;
        rest.push(ChainStep { op, pipeline });
        pos = next_pos;
    }

    Ok((Chain { first, rest }, pos))
}

fn parse_pipeline(
    input: &str,
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<(Pipeline, usize), ParseError> {
    let (first, mut pos) = parse_command(input, tokens, start, depth)?;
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

        let (cmd, next_pos) = parse_command(input, tokens, pos, depth)?;
        commands.push(cmd);
        pos = next_pos;
    }

    Ok((Pipeline { commands }, pos))
}

fn parse_command(
    input: &str,
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<(Command, usize), ParseError> {
    let mut pos = start;
    let mut words = Vec::new();
    let mut redirects = Vec::new();

    while let Some(token) = tokens.get(pos) {
        if let TokenKind::Redirect(kind) = token.kind {
            let (redir, next_pos) = parse_redirect(input, tokens, pos, kind, token.start, depth)?;
            redirects.push(redir);
            pos = skip_ignored(tokens, next_pos);
            continue;
        }

        if words.is_empty() && is_reserved_keyword(tokens, pos) {
            return Err(unexpected_at(tokens, pos));
        }

        match parse_word(input, tokens, pos, depth)? {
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
    input: &str,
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

    match parse_word(input, tokens, target_pos, depth)? {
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
    input: &str,
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<Option<(Word, usize)>, ParseError> {
    let mut pos = start;
    let mut parts = Vec::new();

    while let Some(token) = tokens.get(pos) {
        match &token.kind {
            TokenKind::Word(text) => {
                push_word_part(&mut parts, input, tokens, pos, text);
                pos += 1;
            }
            TokenKind::SingleQuoted(text) => {
                parts.push(WordPart::Literal(text.clone()));
                pos += 1;
            }
            TokenKind::Var(name) => {
                parts.push(WordPart::Var(name.clone()));
                pos += 1;
            }
            TokenKind::VarIndex(name, index) => {
                parts.push(WordPart::VarIndex(name.clone(), *index));
                pos += 1;
            }
            TokenKind::DoubleQuoteStart => {
                let (part, next_pos) = parse_double_quoted(input, tokens, pos, depth)?;
                parts.push(part);
                pos = next_pos;
            }
            TokenKind::SubstStart => {
                let (part, next_pos) = parse_subst(input, tokens, pos, depth)?;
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

fn push_word_part(
    parts: &mut Vec<WordPart>,
    input: &str,
    tokens: &[Token],
    pos: usize,
    text: &str,
) {
    if parts.is_empty() && input[tokens[pos].start..].starts_with('~') {
        if text == "~" {
            let glued = tokens
                .get(pos + 1)
                .is_some_and(|next| is_word_part_token(&next.kind));

            if !glued {
                parts.push(WordPart::Tilde);
                return;
            }
        } else if let Some(rest) = text.strip_prefix('~')
            && rest.starts_with(is_separator)
        {
            parts.push(WordPart::Tilde);
            parts.push(WordPart::Literal(String::from(rest)));
            return;
        }
    }

    parts.push(WordPart::Literal(String::from(text)));
}

fn parse_double_quoted(
    input: &str,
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
            TokenKind::VarIndex(name, index) => {
                parts.push(WordPart::VarIndex(name.clone(), *index));
                pos += 1;
            }
            TokenKind::SubstStart => {
                let (part, next_pos) = parse_subst(input, tokens, pos, depth)?;
                parts.push(part);
                pos = next_pos;
            }
            _ => return Err(unexpected_at(tokens, pos)),
        }
    }

    Err(unexpected_at(tokens, start))
}

fn parse_subst(
    input: &str,
    tokens: &[Token],
    start: usize,
    depth: usize,
) -> Result<(WordPart, usize), ParseError> {
    let (program, pos) = parse_program(input, tokens, start + 1, StopMode::Top, depth)?;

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
            ("for", ParseErrorKind::UnexpectedToken, 3),
            ("for 1bad in a; end", ParseErrorKind::UnexpectedToken, 4),
            ("for x a b; end", ParseErrorKind::UnexpectedToken, 6),
            ("for x in a | b; end", ParseErrorKind::UnexpectedToken, 11),
            ("for x in a; echo $x", ParseErrorKind::UnexpectedEnd, 0),
            ("while", ParseErrorKind::UnexpectedToken, 5),
            ("while true; echo a", ParseErrorKind::UnexpectedEnd, 0),
            ("function", ParseErrorKind::UnexpectedToken, 8),
            ("function end; end", ParseErrorKind::UnexpectedToken, 9),
            ("function -f; end", ParseErrorKind::UnexpectedToken, 9),
            ("function a/b; end", ParseErrorKind::UnexpectedToken, 9),
            (
                "function greet extra; end",
                ParseErrorKind::UnexpectedToken,
                15,
            ),
            ("function greet; echo hi", ParseErrorKind::UnexpectedEnd, 0),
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
    fn parses_for_while_and_function_blocks() {
        let for_prog = parse("for item in $list 'a b' end\n  echo $item\nend").expect("for loop");

        match &for_prog.statements[0] {
            Statement::For(stmt) => {
                assert_eq!(stmt.var, "item");
                assert_eq!(stmt.items.len(), 3);
                assert_eq!(stmt.body.statements.len(), 1);
            }
            other => panic!("expected for statement, got {other:?}"),
        }

        let empty_for = parse("for x in; end").expect("empty for items");
        assert!(matches!(
            &empty_for.statements[0],
            Statement::For(ForStmt { var, items, body })
                if var == "x" && items.is_empty() && body.statements.is_empty()
        ));

        let while_prog =
            parse("while test -f lock && test -r lock\n  sleep 1\nend").expect("while");

        match &while_prog.statements[0] {
            Statement::While(stmt) => {
                assert_eq!(stmt.condition.rest.len(), 1);
                assert_eq!(stmt.body.statements.len(), 1);
            }
            other => panic!("expected while statement, got {other:?}"),
        }

        let fn_prog = parse("function my-greet\n  echo $argv\nend; echo for while function in")
            .expect("function");
        assert_eq!(fn_prog.statements.len(), 2);

        match &fn_prog.statements[0] {
            Statement::Function(def) => {
                assert_eq!(def.name, "my-greet");
                assert_eq!(def.body.statements.len(), 1);
            }
            other => panic!("expected function statement, got {other:?}"),
        }
    }

    #[test]
    fn never_panics_on_messy_inputs() {
        let alphabet = [
            "a", " ", "\t", "\n", "\r\n", "'", "\"", "\\", "\\\n", "$", "${", "}", "$(", "(", ")",
            "[", "]", "~", "|", "||", "&&", ";", "#", "<", ">", ">>", "2>", "2>>", "2>&1", "2>&10",
            "&>", "&>>", "if", "else", "for", "in", "while", "function", "end", "é", "🚀", "\0",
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
            "for x in a b",
            "for x in",
            "for x in a b\n  echo $x",
            "while true",
            "while true\n  echo hi",
            "function greet",
            "function greet\n  echo hi",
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
            "for",
            "for x",
            "while",
            "function",
            "end",
            "if true; echo ok; end",
            "for x in a; echo $x; end",
            "while true; echo ok; end",
            "function greet; echo hi; end",
            "echo $(if true; echo a)",
        ];

        for input in complete_or_invalid {
            assert!(!is_incomplete(input), "expected not incomplete: {input:?}");
        }
    }
}
