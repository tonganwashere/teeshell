use std::path::is_separator;

use crate::parser::ast::{Program, Word, WordPart};
use crate::shell::variables::{Value, Vars};

#[derive(Debug, PartialEq, Eq)]
pub enum ExpandError {
    CommandSubst(String),
}

pub fn expand_word(word: &Word, vars: &Vars) -> Result<Vec<String>, ExpandError> {
    expand_word_with(word, vars, &mut |_| {
        Err(String::from("command substitution unavailable"))
    })
}

pub fn expand_word_with(
    word: &Word,
    vars: &Vars,
    run_subst: &mut dyn FnMut(&Program) -> Result<String, String>,
) -> Result<Vec<String>, ExpandError> {
    let mut results = vec![String::new()];
    let mut has_value = false;

    for part in &word.parts {
        match part {
            WordPart::Literal(text) => {
                has_value = true;
                append_all(&mut results, text);
            }
            WordPart::Tilde => {
                has_value = true;
                let expanded = match vars.home_dir() {
                    Some(home) if word.parts.len() > 1 => {
                        String::from(home.trim_end_matches(is_separator))
                    }
                    Some(home) => home,
                    None => String::from("~"),
                };
                append_all(&mut results, &expanded);
            }
            WordPart::DoubleQuoted(inner) => {
                has_value = true;
                let text = expand_double_quoted(inner, vars, run_subst)?;
                append_all(&mut results, &text);
            }
            WordPart::Var(name) => match vars.get(name) {
                Some(Value::Text(text)) => {
                    has_value = true;
                    append_all(&mut results, &text);
                }
                Some(Value::List(items)) if !items.is_empty() => {
                    has_value = true;
                    results = multiply(&results, &items);
                }
                _ => {}
            },
            WordPart::VarIndex(name, index) => {
                if let Some(value) = vars.get(name)
                    && let Some(item) = value.get_index(*index)
                {
                    has_value = true;
                    append_all(&mut results, item);
                }
            }
            WordPart::CommandSubst(program) => {
                let output = run_subst(program).map_err(ExpandError::CommandSubst)?;
                let lines = split_subst_lines(&output);

                if !lines.is_empty() {
                    has_value = true;
                    results = multiply(&results, &lines);
                }
            }
        }
    }

    if !has_value {
        return Ok(Vec::new());
    }

    Ok(results)
}

fn expand_double_quoted(
    parts: &[WordPart],
    vars: &Vars,
    run_subst: &mut dyn FnMut(&Program) -> Result<String, String>,
) -> Result<String, ExpandError> {
    let mut out = String::new();

    for part in parts {
        match part {
            WordPart::Literal(text) => out.push_str(text),
            WordPart::Tilde => out.push('~'),
            WordPart::Var(name) => {
                if let Some(value) = vars.get(name) {
                    out.push_str(&value.to_joined());
                }
            }
            WordPart::VarIndex(name, index) => {
                if let Some(value) = vars.get(name)
                    && let Some(item) = value.get_index(*index)
                {
                    out.push_str(item);
                }
            }
            WordPart::DoubleQuoted(inner) => {
                out.push_str(&expand_double_quoted(inner, vars, run_subst)?);
            }
            WordPart::CommandSubst(program) => {
                let output = run_subst(program).map_err(ExpandError::CommandSubst)?;
                out.push_str(strip_trailing_newlines(&output));
            }
        }
    }

    Ok(out)
}

fn split_subst_lines(output: &str) -> Vec<String> {
    let trimmed = strip_trailing_newlines(output);

    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut lines = Vec::new();

    for line in trimmed.split('\n') {
        let clean = line.strip_suffix('\r').unwrap_or(line);
        lines.push(String::from(clean));
    }

    lines
}

fn strip_trailing_newlines(mut text: &str) -> &str {
    loop {
        if let Some(stripped) = text.strip_suffix("\r\n") {
            text = stripped;
        } else if let Some(stripped) = text.strip_suffix('\n') {
            text = stripped;
        } else {
            return text;
        }
    }
}

fn append_all(results: &mut [String], suffix: &str) {
    for item in results {
        item.push_str(suffix);
    }
}

fn multiply(prefixes: &[String], items: &[String]) -> Vec<String> {
    let mut out = Vec::new();

    for prefix in prefixes {
        for item in items {
            out.push(format!("{prefix}{item}"));
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::ast::Statement;
    use crate::parser::parse;

    fn first_words(program: &Program) -> &[Word] {
        match &program.statements[0] {
            Statement::Chain(chain) => &chain.first.commands[0].words,
            other => panic!("expected chain statement, got {other:?}"),
        }
    }

    fn expand_all(input: &str, vars: &Vars) -> Vec<String> {
        let program = parse(input).expect("should parse");
        let mut out = Vec::new();

        for word in first_words(&program) {
            let expanded = expand_word(word, vars).expect("should expand");
            out.extend(expanded);
        }

        out
    }

    fn expand_with_output(input: &str, vars: &Vars, output: &str) -> Vec<String> {
        let program = parse(input).expect("should parse");
        let mut out = Vec::new();

        for word in first_words(&program) {
            let expanded = expand_word_with(word, vars, &mut |_| Ok(String::from(output)))
                .expect("should expand");
            out.extend(expanded);
        }

        out
    }

    #[test]
    fn expands_literals_and_quotes() {
        let vars = Vars::new();
        assert_eq!(
            expand_all(r#"echo "hello world" '' "" --name='Hor Tongan'"#, &vars),
            vec!["echo", "hello world", "", "", "--name=Hor Tongan"]
        );
    }

    #[test]
    fn expands_text_list_and_unset_variables() {
        let mut vars = Vars::new();
        vars.set("greeting", Value::Text(String::from("hello world")))
            .expect("valid");
        vars.set(
            "nums",
            Value::List(vec![
                String::from("1"),
                String::from("2"),
                String::from("3"),
            ]),
        )
        .expect("valid");
        vars.set("empty", Value::List(Vec::new())).expect("valid");
        vars.set_status(7);

        assert_eq!(
            expand_all(
                r#"echo $greeting $nums "$nums" $missing $missing$missing $empty $empty$empty "$empty" "$missing" $status"#,
                &vars
            ),
            vec!["echo", "hello world", "1", "2", "3", "1 2 3", "", "", "7"]
        );
    }

    #[test]
    fn expands_glued_variables_and_lists() {
        let mut vars = Vars::new();
        vars.set("file", Value::Text(String::from("log")))
            .expect("valid");
        vars.set(
            "nums",
            Value::List(vec![String::from("1"), String::from("2")]),
        )
        .expect("valid");
        vars.set("empty", Value::List(Vec::new())).expect("valid");

        assert_eq!(
            expand_all(
                r#"echo ${file}_2 "Hi, $file!" img_${nums}.png pre_$missing pre_$empty"#,
                &vars
            ),
            vec![
                "echo",
                "log_2",
                "Hi, log!",
                "img_1.png",
                "img_2.png",
                "pre_",
                "pre_"
            ]
        );
    }

    #[test]
    fn expands_command_substitution_lines_and_quotes() {
        let vars = Vars::new();

        assert_eq!(
            expand_with_output(
                r#"echo $(cmd) "$(cmd)" pre_$(cmd).txt"#,
                &vars,
                "my file\r\nsecond line\r\n\n"
            ),
            vec![
                "echo",
                "my file",
                "second line",
                "my file\r\nsecond line",
                "pre_my file.txt",
                "pre_second line.txt"
            ]
        );

        assert_eq!(
            expand_with_output(r#"echo $(cmd) "$(cmd)" pre_$(cmd)"#, &vars, "\n\n"),
            vec!["echo", "", "pre_"]
        );
    }

    #[test]
    fn errors_on_command_substitution_without_runner() {
        let vars = Vars::new();
        let program = parse("echo $(pwd)").expect("should parse");
        let word = &first_words(&program)[1];

        assert!(matches!(
            expand_word(word, &vars),
            Err(ExpandError::CommandSubst(_))
        ));
    }

    #[test]
    fn expands_one_based_and_negative_list_indexes() {
        let mut vars = Vars::new();
        vars.set(
            "argv",
            Value::List(vec![
                String::from("first"),
                String::from("second"),
                String::from("third"),
            ]),
        )
        .expect("valid");
        vars.set("single", Value::Text(String::from("only")))
            .expect("valid");

        assert_eq!(
            expand_all(
                r#"echo $argv[1] $argv[-1] "${argv[2]}" $single[1] $single[-1] $argv[0] $argv[9] $argv[-9] "$argv[9]" $missing[1]"#,
                &vars
            ),
            vec!["echo", "first", "third", "second", "only", "only", ""]
        );
    }

    #[test]
    fn expands_unquoted_tilde_and_preserves_quoted_or_escaped() {
        let mut vars = Vars::new();
        assert_eq!(
            expand_all("echo ~ ~/docs", &vars),
            vec!["echo", "~", "~/docs"]
        );

        vars.set("HOME", Value::Text(String::from("/home/tongan/")))
            .expect("valid");
        vars.set("sub", Value::Text(String::from("notes")))
            .expect("valid");

        assert_eq!(
            expand_all(
                r#"echo ~ ~/docs ~/my\ file ~/$sub '~' "~/docs" \~ \~/docs ~foo ~"""#,
                &vars
            ),
            vec![
                "echo",
                "/home/tongan/",
                "/home/tongan/docs",
                "/home/tongan/my file",
                "/home/tongan/notes",
                "~",
                "~/docs",
                "~",
                "~/docs",
                "~foo",
                "~",
            ]
        );
    }
}
