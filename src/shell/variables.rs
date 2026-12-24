use std::collections::{HashMap, HashSet};
use std::env;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    List(Vec<String>),
}

impl Value {
    pub fn from_items(mut items: Vec<String>) -> Value {
        if items.len() == 1 {
            return Value::Text(items.remove(0));
        }

        Value::List(items)
    }

    pub fn to_args(&self) -> Vec<String> {
        match self {
            Value::Text(text) => vec![text.clone()],
            Value::List(items) => items.clone(),
        }
    }

    pub fn to_joined(&self) -> String {
        match self {
            Value::Text(text) => text.clone(),
            Value::List(items) => items.join(" "),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum VarError {
    ReadOnly,
    InvalidName,
}

#[derive(Debug, Default)]
pub struct Vars {
    values: HashMap<String, Value>,
    exported: HashSet<String>,
    last_status: i32,
}

impl Vars {
    pub fn new() -> Vars {
        Vars::default()
    }

    pub fn from_env() -> Vars {
        let mut vars = Vars::new();

        for (key, value) in env::vars() {
            if key == "status" {
                continue;
            }
            vars.values.insert(key.clone(), Value::Text(value));
            vars.exported.insert(key);
        }

        vars
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        if name == "status" {
            return Some(Value::Text(self.last_status.to_string()));
        }

        self.values.get(name).cloned()
    }

    pub fn set(&mut self, name: &str, value: Value) -> Result<(), VarError> {
        validate_name(name)?;
        self.values.insert(String::from(name), value);
        Ok(())
    }

    pub fn export(&mut self, name: &str, value: Option<Value>) -> Result<(), VarError> {
        validate_name(name)?;

        if let Some(val) = value {
            self.values.insert(String::from(name), val);
        }

        self.exported.insert(String::from(name));
        Ok(())
    }

    pub fn unset(&mut self, name: &str) -> Result<(), VarError> {
        validate_name(name)?;
        self.values.remove(name);
        self.exported.remove(name);
        Ok(())
    }

    pub fn is_exported(&self, name: &str) -> bool {
        self.exported.contains(name)
    }

    pub fn exported_env(&self) -> HashMap<String, String> {
        let mut out = HashMap::new();

        for name in &self.exported {
            if let Some(value) = self.values.get(name) {
                out.insert(name.clone(), value.to_joined());
            }
        }

        out
    }

    pub fn status(&self) -> i32 {
        self.last_status
    }

    pub fn set_status(&mut self, code: i32) {
        self.last_status = code;
    }
}

fn validate_name(name: &str) -> Result<(), VarError> {
    if name == "status" {
        return Err(VarError::ReadOnly);
    }

    let mut chars = name.chars();
    match chars.next() {
        Some(ch) if ch.is_ascii_alphabetic() || ch == '_' => {}
        _ => return Err(VarError::InvalidName),
    }

    for ch in chars {
        if !ch.is_ascii_alphanumeric() && ch != '_' {
            return Err(VarError::InvalidName);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(text: &str) -> String {
        String::from(text)
    }

    #[test]
    fn value_converts_to_args_and_joined() {
        let single = Value::from_items(vec![s("hello world")]);
        assert_eq!(single, Value::Text(s("hello world")));
        assert_eq!(single.to_args(), vec![s("hello world")]);
        assert_eq!(single.to_joined(), "hello world");

        let list = Value::from_items(vec![s("1"), s("2"), s("3")]);
        assert_eq!(list, Value::List(vec![s("1"), s("2"), s("3")]));
        assert_eq!(list.to_args(), vec![s("1"), s("2"), s("3")]);
        assert_eq!(list.to_joined(), "1 2 3");

        let empty = Value::from_items(Vec::new());
        assert_eq!(empty, Value::List(Vec::new()));
        assert_eq!(empty.to_args(), Vec::<String>::new());
        assert_eq!(empty.to_joined(), "");
    }

    #[test]
    fn gets_sets_and_unsets_variables() {
        let mut vars = Vars::new();
        assert_eq!(vars.get("name"), None);

        assert_eq!(vars.set("name", Value::Text(s("Tongan"))), Ok(()));
        assert_eq!(vars.get("name"), Some(Value::Text(s("Tongan"))));

        assert_eq!(vars.set("name", Value::Text(s("Hor"))), Ok(()));
        assert_eq!(vars.get("name"), Some(Value::Text(s("Hor"))));

        assert_eq!(vars.unset("name"), Ok(()));
        assert_eq!(vars.get("name"), None);
    }

    #[test]
    fn validates_names_and_protects_status() {
        let mut vars = Vars::new();
        assert_eq!(vars.status(), 0);
        assert_eq!(vars.get("status"), Some(Value::Text(s("0"))));

        vars.set_status(2);
        assert_eq!(vars.get("status"), Some(Value::Text(s("2"))));

        assert_eq!(
            vars.set("status", Value::Text(s("99"))),
            Err(VarError::ReadOnly)
        );
        assert_eq!(vars.unset("status"), Err(VarError::ReadOnly));
        assert_eq!(vars.export("status", None), Err(VarError::ReadOnly));
        assert_eq!(vars.get("status"), Some(Value::Text(s("2"))));

        for bad in ["", "1abc", "a-b", "a b"] {
            assert_eq!(
                vars.set(bad, Value::Text(s("x"))),
                Err(VarError::InvalidName)
            );
            assert_eq!(vars.unset(bad), Err(VarError::InvalidName));
            assert_eq!(vars.export(bad, None), Err(VarError::InvalidName));
        }
    }

    #[test]
    fn tracks_exported_environment() {
        let mut vars = Vars::new();
        vars.set("local_only", Value::Text(s("hi"))).expect("valid");
        vars.export("APP_ENV", Some(Value::Text(s("dev"))))
            .expect("valid");
        vars.export("ITEMS", Some(Value::List(vec![s("a"), s("b")])))
            .expect("valid");

        assert!(!vars.is_exported("local_only"));
        assert!(vars.is_exported("APP_ENV"));

        let env = vars.exported_env();
        assert_eq!(env.get("local_only"), None);
        assert_eq!(env.get("APP_ENV"), Some(&s("dev")));
        assert_eq!(env.get("ITEMS"), Some(&s("a b")));

        vars.unset("APP_ENV").expect("valid");
        assert!(!vars.is_exported("APP_ENV"));
        assert_eq!(vars.exported_env().get("APP_ENV"), None);
    }
}
