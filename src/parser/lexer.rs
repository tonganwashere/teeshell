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
    Space,
    Pipe,
    And,
    Or,
    Semi,
    Newline,
}

/// split raw input into tokens
pub fn lex(input: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut pos = 0;

    while let Some(ch) = next_char(input, pos) {
        let token = if is_space(ch) {
            read_space(input, pos)
        } else if let Some(op) = read_operator(input, pos) {
            op
        } else {
            read_word(input, pos)
        };
        pos = token.end;
        tokens.push(token);
    }

    tokens
}

fn next_char(input: &str, pos: usize) -> Option<char> {
    input[pos..].chars().next()
}

fn read_operator(input: &str, start: usize) -> Option<Token> {
    let rest = &input[start..];
    // check two-char operators before one-char prefixes like '|'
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

fn read_word(input: &str, start: usize) -> Token {
    let mut pos = start;
    while let Some(ch) = next_char(input, pos) {
        if is_space(ch) || read_operator(input, pos).is_some() {
            break;
        }
        pos += ch.len_utf8();
    }
    Token {
        kind: TokenKind::Word(String::from(&input[start..pos])),
        start,
        end: pos,
    }
}

fn is_space(ch: char) -> bool {
    ch == ' ' || ch == '\t'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexes_empty_input() {
        assert_eq!(lex(""), Vec::new());
    }

    #[test]
    fn lexes_words_and_spaces() {
        let tokens = lex("echo \t hi");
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
        let tokens = lex(input);
        assert_eq!(tokens[0].kind, TokenKind::Word(String::from("café")));
        assert_eq!(&input[tokens[0].start..tokens[0].end], "café");
        assert_eq!(&input[tokens[2].start..tokens[2].end], "ok");
    }

    fn kinds(input: &str) -> Vec<TokenKind> {
        let mut out = Vec::new();
        for token in lex(input) {
            out.push(token.kind);
        }
        out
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
        let tokens = lex("a\nb\r\n");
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
}
