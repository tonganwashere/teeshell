use crate::completion::{CompletionContext, CompletionKind, QuoteState, TextSpan};
use crate::parser::lexer::{LexErrorKind, RedirectKind, TokenKind, lex_lossy};

#[derive(Default)]
struct WordDraft {
    start: usize,
    text: String,
}

#[derive(Default)]
struct CmdFrame {
    command: Option<String>,
    args: Vec<String>,
    expect_redirect: bool,
    current_word: Option<WordDraft>,
    double_quote: Option<(usize, String)>,
}

impl CmdFrame {
    fn finish_word(&mut self) {
        let Some(word) = self.current_word.take() else {
            return;
        };

        if self.expect_redirect {
            self.expect_redirect = false;
        } else if self.command.is_none() {
            if !matches!(word.text.as_str(), "if" | "else" | "while" | "not") {
                self.command = Some(word.text);
            }
        } else {
            self.args.push(word.text);
        }
    }

    fn append_word(&mut self, start: usize, piece: &str) {
        match &mut self.current_word {
            Some(word) => word.text.push_str(piece),
            None => {
                self.current_word = Some(WordDraft {
                    start,
                    text: String::from(piece),
                });
            }
        }
    }

    fn reset(&mut self) {
        self.command = None;
        self.args.clear();
        self.expect_redirect = false;
        self.current_word = None;
        self.double_quote = None;
    }

    fn position_kind(&self) -> CompletionKind {
        if self.expect_redirect {
            CompletionKind::RedirectPath
        } else if let Some(command) = &self.command {
            CompletionKind::Argument {
                command: command.clone(),
                args_before: self.args.clone(),
            }
        } else {
            CompletionKind::Command
        }
    }
}

pub fn analyze(line: &str, cursor: usize) -> Option<CompletionContext> {
    let cursor = clamp_char_boundary(line, cursor);
    let before = &line[..cursor];
    let after = &line[cursor..];
    let lexed = lex_lossy(before);

    let mut frame = CmdFrame::default();
    let mut subst_stack: Vec<CmdFrame> = Vec::new();

    for token in &lexed.tokens {
        match &token.kind {
            TokenKind::Space => frame.finish_word(),
            TokenKind::Comment => {
                if token.end == cursor {
                    return None;
                }

                frame.finish_word();
            }
            TokenKind::Pipe
            | TokenKind::And
            | TokenKind::Or
            | TokenKind::Semi
            | TokenKind::Newline => frame.reset(),
            TokenKind::Redirect(kind) => {
                frame.finish_word();

                if *kind != RedirectKind::ErrToOut {
                    frame.expect_redirect = true;
                }
            }
            TokenKind::SubstStart => {
                frame.append_word(token.start, "$(");

                if let Some((_, text)) = &mut frame.double_quote {
                    text.push_str("$(");
                }

                subst_stack.push(std::mem::take(&mut frame));
            }
            TokenKind::SubstEnd => {
                if let Some(outer) = subst_stack.pop() {
                    frame = outer;
                    frame.append_word(token.start, ")");

                    if let Some((_, text)) = &mut frame.double_quote {
                        text.push(')');
                    }
                }
            }
            TokenKind::Word(text) => frame.append_word(token.start, text),
            TokenKind::SingleQuoted(text) => frame.append_word(token.start, text),
            TokenKind::DoubleQuoteStart => {
                frame.append_word(token.start, "");
                frame.double_quote = Some((token.end, String::new()));
            }
            TokenKind::DoubleQuoted(text) => {
                frame.append_word(token.start, text);

                if let Some((_, dq)) = &mut frame.double_quote {
                    dq.push_str(text);
                }
            }
            TokenKind::DoubleQuoteEnd => {
                frame.double_quote = None;
            }
            TokenKind::Var(_) | TokenKind::VarIndex(_, _) => {
                let raw = &before[token.start..token.end];
                frame.append_word(token.start, raw);

                if let Some((_, dq)) = &mut frame.double_quote {
                    dq.push_str(raw);
                }
            }
        }
    }

    let quote = if frame.double_quote.is_some() {
        QuoteState::Double
    } else {
        QuoteState::None
    };

    if let Some(err) = &lexed.error {
        match err.kind {
            LexErrorKind::UnterminatedSingleQuote => {
                let start = (err.pos + 1).min(cursor);
                let prefix = unescape_single_quoted(&before[start..]);

                return Some(CompletionContext {
                    span: TextSpan::new(start, cursor),
                    prefix,
                    quote: QuoteState::Single,
                    kind: frame.position_kind(),
                });
            }
            LexErrorKind::UnterminatedVariable => {
                let start = (err.pos + 2).min(cursor);

                return Some(CompletionContext {
                    span: TextSpan::new(start, cursor),
                    prefix: String::from(&before[start..]),
                    quote,
                    kind: CompletionKind::Variable {
                        braced: true,
                        has_closing_brace: after.starts_with('}'),
                    },
                });
            }
            LexErrorKind::UnterminatedDoubleQuote | LexErrorKind::UnterminatedSubst => {}
            LexErrorKind::TrailingBackslash
            | LexErrorKind::InvalidVariable
            | LexErrorKind::InvalidRedirect
            | LexErrorKind::NestingTooDeep => return None,
        }
    }

    if let Some(var_ctx) = trailing_variable(&lexed.tokens, before, cursor, quote) {
        return Some(var_ctx);
    }

    let kind = frame.position_kind();

    if let Some((start, text)) = frame.double_quote {
        return Some(CompletionContext {
            span: TextSpan::new(start, cursor),
            prefix: text,
            quote: QuoteState::Double,
            kind,
        });
    }

    let (span, prefix) = match frame.current_word {
        Some(word) => (TextSpan::new(word.start, cursor), word.text),
        None => (TextSpan::new(cursor, cursor), String::new()),
    };

    Some(CompletionContext {
        span,
        prefix,
        quote: QuoteState::None,
        kind,
    })
}

fn trailing_variable(
    tokens: &[crate::parser::lexer::Token],
    before: &str,
    cursor: usize,
    quote: QuoteState,
) -> Option<CompletionContext> {
    let last = tokens.last()?;

    if last.end != cursor {
        return None;
    }

    match &last.kind {
        TokenKind::Var(name) => {
            let raw = &before[last.start..last.end];

            if raw.starts_with("${") {
                return None;
            }

            Some(CompletionContext {
                span: TextSpan::new(last.start + 1, cursor),
                prefix: name.clone(),
                quote,
                kind: CompletionKind::Variable {
                    braced: false,
                    has_closing_brace: false,
                },
            })
        }
        TokenKind::Word(text) if text == "$" && last.end - last.start == 1 => {
            Some(CompletionContext {
                span: TextSpan::new(cursor, cursor),
                prefix: String::new(),
                quote,
                kind: CompletionKind::Variable {
                    braced: false,
                    has_closing_brace: false,
                },
            })
        }
        TokenKind::DoubleQuoted(_) if ends_with_unescaped_dollar(&before[last.start..last.end]) => {
            Some(CompletionContext {
                span: TextSpan::new(cursor, cursor),
                prefix: String::new(),
                quote: QuoteState::Double,
                kind: CompletionKind::Variable {
                    braced: false,
                    has_closing_brace: false,
                },
            })
        }
        _ => None,
    }
}

fn ends_with_unescaped_dollar(raw: &str) -> bool {
    let Some(before_dollar) = raw.strip_suffix('$') else {
        return false;
    };

    let slashes = before_dollar
        .chars()
        .rev()
        .take_while(|&ch| ch == '\\')
        .count();
    slashes % 2 == 0
}

fn unescape_single_quoted(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();

    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\'') => out.push('\''),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }

    out
}

fn clamp_char_boundary(s: &str, mut idx: usize) -> usize {
    if idx > s.len() {
        idx = s.len();
    }

    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }

    idx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(line: &str) -> Option<CompletionContext> {
        analyze(line, line.len())
    }

    #[test]
    fn analyzes_command_argument_and_redirect_positions() {
        assert_eq!(
            ctx(""),
            Some(CompletionContext {
                span: TextSpan::new(0, 0),
                prefix: String::new(),
                quote: QuoteState::None,
                kind: CompletionKind::Command,
            })
        );

        assert_eq!(
            ctx("ls | gr"),
            Some(CompletionContext {
                span: TextSpan::new(5, 7),
                prefix: String::from("gr"),
                quote: QuoteState::None,
                kind: CompletionKind::Command,
            })
        );

        assert_eq!(
            ctx("if not te"),
            Some(CompletionContext {
                span: TextSpan::new(7, 9),
                prefix: String::from("te"),
                quote: QuoteState::None,
                kind: CompletionKind::Command,
            })
        );

        assert_eq!(
            ctx("if test -"),
            Some(CompletionContext {
                span: TextSpan::new(8, 9),
                prefix: String::from("-"),
                quote: QuoteState::None,
                kind: CompletionKind::Argument {
                    command: String::from("test"),
                    args_before: Vec::new(),
                },
            })
        );

        assert_eq!(
            ctx("< in.txt ca"),
            Some(CompletionContext {
                span: TextSpan::new(9, 11),
                prefix: String::from("ca"),
                quote: QuoteState::None,
                kind: CompletionKind::Command,
            })
        );

        assert_eq!(
            ctx("git commit --am"),
            Some(CompletionContext {
                span: TextSpan::new(11, 15),
                prefix: String::from("--am"),
                quote: QuoteState::None,
                kind: CompletionKind::Argument {
                    command: String::from("git"),
                    args_before: vec![String::from("commit")],
                },
            })
        );

        assert_eq!(
            ctx("echo hi > sr"),
            Some(CompletionContext {
                span: TextSpan::new(10, 12),
                prefix: String::from("sr"),
                quote: QuoteState::None,
                kind: CompletionKind::RedirectPath,
            })
        );

        assert_eq!(
            ctx("echo hi 2>&1 "),
            Some(CompletionContext {
                span: TextSpan::new(13, 13),
                prefix: String::new(),
                quote: QuoteState::None,
                kind: CompletionKind::Argument {
                    command: String::from("echo"),
                    args_before: vec![String::from("hi")],
                },
            })
        );
    }

    #[test]
    fn analyzes_quotes_escapes_and_nested_substitutions() {
        assert_eq!(
            ctx(r"cd my\ d"),
            Some(CompletionContext {
                span: TextSpan::new(3, 8),
                prefix: String::from("my d"),
                quote: QuoteState::None,
                kind: CompletionKind::Argument {
                    command: String::from("cd"),
                    args_before: Vec::new(),
                },
            })
        );

        assert_eq!(
            ctx(r"cd 'Don\'t"),
            Some(CompletionContext {
                span: TextSpan::new(4, 10),
                prefix: String::from("Don't"),
                quote: QuoteState::Single,
                kind: CompletionKind::Argument {
                    command: String::from("cd"),
                    args_before: Vec::new(),
                },
            })
        );

        assert_eq!(
            ctx(r#"cd "café d"#),
            Some(CompletionContext {
                span: TextSpan::new(4, 11),
                prefix: String::from("café d"),
                quote: QuoteState::Double,
                kind: CompletionKind::Argument {
                    command: String::from("cd"),
                    args_before: Vec::new(),
                },
            })
        );

        assert_eq!(
            ctx("echo $(cd sr"),
            Some(CompletionContext {
                span: TextSpan::new(10, 12),
                prefix: String::from("sr"),
                quote: QuoteState::None,
                kind: CompletionKind::Argument {
                    command: String::from("cd"),
                    args_before: Vec::new(),
                },
            })
        );
    }

    #[test]
    fn analyzes_variables_and_skips_comments_or_broken_syntax() {
        assert_eq!(
            ctx("echo $HO"),
            Some(CompletionContext {
                span: TextSpan::new(6, 8),
                prefix: String::from("HO"),
                quote: QuoteState::None,
                kind: CompletionKind::Variable {
                    braced: false,
                    has_closing_brace: false,
                },
            })
        );

        assert_eq!(
            ctx("echo $"),
            Some(CompletionContext {
                span: TextSpan::new(6, 6),
                prefix: String::new(),
                quote: QuoteState::None,
                kind: CompletionKind::Variable {
                    braced: false,
                    has_closing_brace: false,
                },
            })
        );

        assert_eq!(
            analyze("echo ${HO}", 9),
            Some(CompletionContext {
                span: TextSpan::new(7, 9),
                prefix: String::from("HO"),
                quote: QuoteState::None,
                kind: CompletionKind::Variable {
                    braced: true,
                    has_closing_brace: true,
                },
            })
        );

        assert_eq!(
            ctx(r#"echo "hi $"#),
            Some(CompletionContext {
                span: TextSpan::new(10, 10),
                prefix: String::new(),
                quote: QuoteState::Double,
                kind: CompletionKind::Variable {
                    braced: false,
                    has_closing_brace: false,
                },
            })
        );

        assert_eq!(
            ctx(r#"echo "hi \$"#),
            Some(CompletionContext {
                span: TextSpan::new(6, 11),
                prefix: String::from("hi $"),
                quote: QuoteState::Double,
                kind: CompletionKind::Argument {
                    command: String::from("echo"),
                    args_before: Vec::new(),
                },
            })
        );

        assert_eq!(
            ctx("echo '$HO"),
            Some(CompletionContext {
                span: TextSpan::new(6, 9),
                prefix: String::from("$HO"),
                quote: QuoteState::Single,
                kind: CompletionKind::Argument {
                    command: String::from("echo"),
                    args_before: Vec::new(),
                },
            })
        );

        assert_eq!(
            ctx("echo ${HOME}"),
            Some(CompletionContext {
                span: TextSpan::new(5, 12),
                prefix: String::from("${HOME}"),
                quote: QuoteState::None,
                kind: CompletionKind::Argument {
                    command: String::from("echo"),
                    args_before: Vec::new(),
                },
            })
        );

        assert_eq!(ctx("echo hi # note"), None);
        assert_eq!(ctx("echo ${1bad}"), None);
        assert_eq!(ctx(r"echo hi\"), None);
    }
}
