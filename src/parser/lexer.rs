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
}

/// split raw input into words and spaces
pub fn lex(input: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut pos = 0;

    while let Some(ch) = next_char(input, pos) {
        let token = if is_space(ch) {
            read_space(input, pos)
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
        if is_space(ch) {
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
}
