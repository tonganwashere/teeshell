use std::collections::HashMap;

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
}

#[derive(Debug, Default)]
pub struct Vars {
    values: HashMap<String, Value>,
    last_status: i32,
}

impl Vars {
    pub fn new() -> Vars {
        Vars::default()
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        if name == "status" {
            return Some(Value::Text(self.last_status.to_string()));
        }

        self.values.get(name).cloned()
    }

    pub fn set(&mut self, name: &str, value: Value) -> Result<(), VarError> {
        if name == "status" {
            return Err(VarError::ReadOnly);
        }

        self.values.insert(String::from(name), value);
        Ok(())
    }

    pub fn status(&self) -> i32 {
        self.last_status
    }

    pub fn set_status(&mut self, code: i32) {
        self.last_status = code;
    }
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
    fn gets_and_sets_variables() {
        let mut vars = Vars::new();
        assert_eq!(vars.get("name"), None);

        assert_eq!(vars.set("name", Value::Text(s("Tongan"))), Ok(()));
        assert_eq!(vars.get("name"), Some(Value::Text(s("Tongan"))));

        assert_eq!(vars.set("name", Value::Text(s("Hor"))), Ok(()));
        assert_eq!(vars.get("name"), Some(Value::Text(s("Hor"))));
    }

    #[test]
    fn protects_status_variable() {
        let mut vars = Vars::new();
        assert_eq!(vars.status(), 0);
        assert_eq!(vars.get("status"), Some(Value::Text(s("0"))));

        vars.set_status(2);
        assert_eq!(vars.status(), 2);
        assert_eq!(vars.get("status"), Some(Value::Text(s("2"))));

        assert_eq!(
            vars.set("status", Value::Text(s("99"))),
            Err(VarError::ReadOnly)
        );
        assert_eq!(vars.get("status"), Some(Value::Text(s("2"))));
    }
}
