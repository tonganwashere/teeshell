use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::iter;

use crate::platform;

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
        self.join_with(" ")
    }

    pub fn join_with(&self, sep: &str) -> String {
        match self {
            Value::Text(text) => text.clone(),
            Value::List(items) => items.join(sep),
        }
    }

    pub fn get_index(&self, index: i64) -> Option<&str> {
        let items: &[String] = match self {
            Value::Text(text) => std::slice::from_ref(text),
            Value::List(items) => items,
        };

        if index > 0 {
            let pos = usize::try_from(index - 1).ok()?;
            items.get(pos).map(String::as_str)
        } else if index < 0 {
            let back = usize::try_from(index.unsigned_abs()).ok()?;
            let pos = items.len().checked_sub(back)?;
            items.get(pos).map(String::as_str)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarScope {
    Default,
    Local,
    Global,
}

#[derive(Debug, PartialEq, Eq)]
pub enum VarError {
    ReadOnly,
    InvalidName,
}

#[derive(Debug, Clone, Default)]
struct Scope {
    values: HashMap<String, Value>,
    exported: HashSet<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Vars {
    global: Scope,
    locals: Vec<Scope>,
    last_status: i32,
}

impl Vars {
    pub fn new() -> Vars {
        Vars::default()
    }

    pub fn from_env() -> Vars {
        let mut vars = Vars::new();

        for (raw_key, raw_value) in platform::env_vars() {
            vars.load_os_entry(raw_key, raw_value);
        }

        vars
    }

    fn load_os_entry(&mut self, raw_key: OsString, raw_value: OsString) {
        let Ok(key) = raw_key.into_string() else {
            return;
        };

        if key == "status" {
            return;
        }

        let Ok(value) = raw_value.into_string() else {
            return;
        };

        self.global.values.insert(key.clone(), Value::Text(value));
        self.global.exported.insert(key);
    }

    pub fn push_scope(&mut self) {
        self.locals.push(Scope::default());
    }

    pub fn pop_scope(&mut self) {
        self.locals.pop();
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        if name == "status" {
            return Some(Value::Text(self.last_status.to_string()));
        }

        self.scopes_rev()
            .find_map(|scope| scope.values.get(name).cloned())
    }

    pub fn set(&mut self, name: &str, value: Value) -> Result<(), VarError> {
        self.set_scoped(name, value, VarScope::Default, false)
    }

    pub fn set_scoped(
        &mut self,
        name: &str,
        value: Value,
        scope: VarScope,
        export: bool,
    ) -> Result<(), VarError> {
        validate_name(name)?;

        let target = match scope {
            VarScope::Default | VarScope::Local => self.current_scope_mut(),
            VarScope::Global => &mut self.global,
        };

        target.values.insert(String::from(name), value);

        if export {
            target.exported.insert(String::from(name));
        }

        Ok(())
    }

    pub fn export(&mut self, name: &str, value: Option<Value>) -> Result<(), VarError> {
        validate_name(name)?;
        let target = self.current_scope_mut();

        if let Some(val) = value {
            target.values.insert(String::from(name), val);
        }

        target.exported.insert(String::from(name));
        Ok(())
    }

    pub fn unset(&mut self, name: &str) -> Result<(), VarError> {
        validate_name(name)?;

        for scope in self
            .locals
            .iter_mut()
            .rev()
            .chain(iter::once(&mut self.global))
        {
            let removed_val = scope.values.remove(name).is_some();
            let removed_exp = scope.exported.remove(name);

            if removed_val || removed_exp {
                break;
            }
        }

        Ok(())
    }

    pub fn is_exported(&self, name: &str) -> bool {
        self.scopes_rev().any(|scope| scope.exported.contains(name))
    }

    pub fn exported_env(&self) -> HashMap<String, String> {
        let mut out = HashMap::new();

        for scope in iter::once(&self.global).chain(&self.locals) {
            for name in &scope.exported {
                if out.contains_key(name) {
                    continue;
                }

                if let Some(value) = self.get(name) {
                    out.insert(name.clone(), value.join_with(export_separator(name)));
                }
            }
        }

        out
    }

    pub fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = iter::once(&self.global)
            .chain(&self.locals)
            .flat_map(|scope| scope.values.keys().cloned())
            .collect();
        out.push(String::from("status"));
        out.sort();
        out.dedup();
        out
    }

    pub fn path_value(&self) -> Option<String> {
        let value = self.scopes_rev().find_map(|scope| {
            scope.values.get("PATH").or_else(|| {
                scope
                    .values
                    .iter()
                    .find(|(k, _)| platform::is_path_var(k))
                    .map(|(_, v)| v)
            })
        })?;

        let joined = value.join_with(platform::path_list_separator());
        (!joined.is_empty()).then_some(joined)
    }

    pub fn home_dir(&self) -> Option<String> {
        for key in ["HOME", "USERPROFILE"] {
            if let Some(value) = self.get(key) {
                let path = value.to_joined();

                if !path.is_empty() {
                    return Some(path);
                }
            }
        }

        None
    }

    pub fn status(&self) -> i32 {
        self.last_status
    }

    pub fn set_status(&mut self, code: i32) {
        self.last_status = code;
    }

    fn current_scope_mut(&mut self) -> &mut Scope {
        self.locals.last_mut().unwrap_or(&mut self.global)
    }

    fn scopes_rev(&self) -> impl Iterator<Item = &Scope> {
        self.locals.iter().rev().chain(iter::once(&self.global))
    }
}

fn export_separator(name: &str) -> &'static str {
    if platform::is_path_var(name) {
        platform::path_list_separator()
    } else {
        " "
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
        vars.export("PATH", Some(Value::List(vec![s("/my/bin"), s("/usr/bin")])))
            .expect("valid");
        vars.export("LATER", None).expect("valid");

        assert!(!vars.is_exported("local_only"));
        assert!(vars.is_exported("APP_ENV"));
        assert!(vars.is_exported("LATER"));

        let env = vars.exported_env();
        let expected_path = if cfg!(windows) {
            s("/my/bin;/usr/bin")
        } else {
            s("/my/bin:/usr/bin")
        };
        assert_eq!(env.get("local_only"), None);
        assert_eq!(env.get("APP_ENV"), Some(&s("dev")));
        assert_eq!(env.get("ITEMS"), Some(&s("a b")));
        assert_eq!(env.get("PATH"), Some(&expected_path));
        assert_eq!(env.get("LATER"), None);

        vars.set("LATER", Value::Text(s("ready"))).expect("valid");
        assert_eq!(vars.exported_env().get("LATER"), Some(&s("ready")));

        vars.unset("APP_ENV").expect("valid");
        assert!(!vars.is_exported("APP_ENV"));
        assert_eq!(vars.exported_env().get("APP_ENV"), None);
    }

    #[test]
    fn loads_from_env_and_skips_status_and_invalid_utf8() {
        let from_os = Vars::from_env();
        assert!(!from_os.is_exported("status"));

        let mut vars = Vars::new();
        vars.load_os_entry(OsString::from("APP"), OsString::from("teesh"));
        vars.load_os_entry(OsString::from("status"), OsString::from("99"));

        assert_eq!(vars.get("APP"), Some(Value::Text(s("teesh"))));
        assert!(vars.is_exported("APP"));
        assert_eq!(vars.status(), 0);
        assert!(!vars.is_exported("status"));

        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;

            let bad = OsString::from_vec(vec![0xff, 0xfe]);
            vars.load_os_entry(bad.clone(), OsString::from("value"));
            vars.load_os_entry(OsString::from("BAD_VAL"), bad);

            assert_eq!(vars.get("BAD_VAL"), None);
            assert!(!vars.is_exported("BAD_VAL"));
        }
    }

    #[test]
    fn scopes_local_writes_shadow_globals_and_clean_up_on_pop() {
        let mut vars = Vars::new();
        vars.export("APP", Some(Value::Text(s("prod"))))
            .expect("valid");
        vars.set("outer", Value::Text(s("keep"))).expect("valid");

        vars.push_scope();
        vars.set("APP", Value::Text(s("dev"))).expect("valid");
        vars.set_scoped("tmp", Value::Text(s("1")), VarScope::Local, true)
            .expect("valid");
        vars.set_scoped("shared", Value::Text(s("ok")), VarScope::Global, true)
            .expect("valid");

        assert_eq!(vars.get("APP"), Some(Value::Text(s("dev"))));
        assert_eq!(vars.get("outer"), Some(Value::Text(s("keep"))));
        assert_eq!(vars.exported_env().get("APP"), Some(&s("dev")));
        assert_eq!(vars.exported_env().get("tmp"), Some(&s("1")));
        assert_eq!(vars.exported_env().get("shared"), Some(&s("ok")));

        vars.unset("APP").expect("valid");
        assert_eq!(vars.get("APP"), Some(Value::Text(s("prod"))));

        vars.pop_scope();
        vars.pop_scope();
        assert_eq!(vars.get("APP"), Some(Value::Text(s("prod"))));
        assert_eq!(vars.get("tmp"), None);
        assert!(!vars.is_exported("tmp"));
        assert_eq!(vars.get("shared"), Some(Value::Text(s("ok"))));
        assert!(vars.is_exported("shared"));
    }
}
