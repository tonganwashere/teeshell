use crate::parser::ast::{Word, WordPart};
use crate::shell::variables::{Value, Vars};

#[derive(Debug, PartialEq, Eq)]
pub enum ExpandError {
    CommandSubst(String),
}

pub fn expand_word(word: &Word, vars: &Vars) -> Result<Vec<String>, ExpandError> {
    if let [WordPart::Var(name)] = word.parts.as_slice() {
        return match vars.get(name) {
            Some(value) => Ok(value.to_args()),
            None => Ok(Vec::new()),
        };
    }

    let mut results = vec![String::new()];

    for part in &word.parts {
        match part {
            WordPart::Literal(text) => append_all(&mut results, text),
            WordPart::DoubleQuoted(inner) => {
                let text = expand_double_quoted(inner, vars)?;
                append_all(&mut results, &text);
            }
            WordPart::Var(name) => match vars.get(name) {
                Some(Value::Text(text)) => append_all(&mut results, &text),
                Some(Value::List(items)) if !items.is_empty() => {
                    results = multiply(&results, &items);
                }
                _ => {}
            },
            WordPart::CommandSubst(_) => {
                return Err(ExpandError::CommandSubst(String::from(
                    "command substitution unavailable",
                )));
            }
        }
    }

    Ok(results)
}

fn expand_double_quoted(parts: &[WordPart], vars: &Vars) -> Result<String, ExpandError> {
    let mut out = String::new();

    for part in parts {
        match part {
            WordPart::Literal(text) => out.push_str(text),
            WordPart::Var(name) => {
                if let Some(value) = vars.get(name) {
                    out.push_str(&value.to_joined());
                }
            }
            WordPart::DoubleQuoted(inner) => {
                out.push_str(&expand_double_quoted(inner, vars)?);
            }
            WordPart::CommandSubst(_) => {
                return Err(ExpandError::CommandSubst(String::from(
                    "command substitution unavailable",
                )));
            }
        }
    }

    Ok(out)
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
    use crate::parser::parse;

    fn expand_all(input: &str, vars: &Vars) -> Vec<String> {
        let program = parse(input).expect("should parse");
        let mut out = Vec::new();

        for word in &program.chains[0].first.commands[0].words {
            let expanded = expand_word(word, vars).expect("should expand");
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
        vars.set_status(7);

        assert_eq!(
            expand_all(
                r#"echo $greeting $nums "$nums" $missing "$missing" $status"#,
                &vars
            ),
            vec!["echo", "hello world", "1", "2", "3", "1 2 3", "", "7"]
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

        assert_eq!(
            expand_all(
                r#"echo ${file}_2 "Hi, $file!" img_${nums}.png pre_$missing"#,
                &vars
            ),
            vec![
                "echo",
                "log_2",
                "Hi, log!",
                "img_1.png",
                "img_2.png",
                "pre_"
            ]
        );
    }

    #[test]
    fn errors_on_command_substitution_without_runner() {
        let vars = Vars::new();
        let program = parse("echo $(pwd)").expect("should parse");
        let word = &program.chains[0].first.commands[0].words[1];

        assert!(matches!(
            expand_word(word, &vars),
            Err(ExpandError::CommandSubst(_))
        ));
    }
}
