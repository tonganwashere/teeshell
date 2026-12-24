use crate::shell::variables::{Value, VarError, Vars};

#[derive(Debug, PartialEq, Eq)]
pub struct BuiltinResult {
    pub status: i32,
    pub stderr: String,
    pub should_exit: Option<i32>,
}

impl BuiltinResult {
    fn ok() -> BuiltinResult {
        BuiltinResult {
            status: 0,
            stderr: String::new(),
            should_exit: None,
        }
    }

    fn err(msg: String) -> BuiltinResult {
        BuiltinResult {
            status: 1,
            stderr: msg,
            should_exit: None,
        }
    }
}

pub fn run_builtin(name: &str, args: &[String], vars: &mut Vars) -> Option<BuiltinResult> {
    match name {
        "set" => Some(builtin_set(args, vars)),
        "export" => Some(builtin_export(args, vars)),
        "unset" => Some(builtin_unset(args, vars)),
        "exit" => Some(builtin_exit(args, vars)),
        _ => None,
    }
}

fn builtin_set(args: &[String], vars: &mut Vars) -> BuiltinResult {
    let (name, values) = match args.split_first() {
        Some(pair) => pair,
        None => return BuiltinResult::err(String::from("set: missing variable name\n")),
    };

    match vars.set(name, Value::from_items(values.to_vec())) {
        Ok(()) => BuiltinResult::ok(),
        Err(err) => BuiltinResult::err(var_error_msg("set", name, err)),
    }
}

fn builtin_export(args: &[String], vars: &mut Vars) -> BuiltinResult {
    let (name, values) = match args.split_first() {
        Some(pair) => pair,
        None => return BuiltinResult::err(String::from("export: missing variable name\n")),
    };

    let value = if values.is_empty() {
        None
    } else {
        Some(Value::from_items(values.to_vec()))
    };

    match vars.export(name, value) {
        Ok(()) => BuiltinResult::ok(),
        Err(err) => BuiltinResult::err(var_error_msg("export", name, err)),
    }
}

fn builtin_unset(args: &[String], vars: &mut Vars) -> BuiltinResult {
    if args.is_empty() {
        return BuiltinResult::err(String::from("unset: missing variable name\n"));
    }

    for name in args {
        if let Err(err) = vars.unset(name) {
            return BuiltinResult::err(var_error_msg("unset", name, err));
        }
    }

    BuiltinResult::ok()
}

fn builtin_exit(args: &[String], vars: &Vars) -> BuiltinResult {
    let code = match args {
        [] => vars.status(),
        [arg] => match arg.parse::<i32>() {
            Ok(n) => n,
            Err(_) => return BuiltinResult::err(format!("exit: invalid status: {arg}\n")),
        },
        _ => return BuiltinResult::err(String::from("exit: too many arguments\n")),
    };

    BuiltinResult {
        status: code,
        stderr: String::new(),
        should_exit: Some(code),
    }
}

fn var_error_msg(cmd: &str, name: &str, err: VarError) -> String {
    match err {
        VarError::ReadOnly => format!("{cmd}: '{name}' is read-only\n"),
        VarError::InvalidName => format!("{cmd}: invalid variable name: '{name}'\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        let mut out = Vec::new();

        for item in items {
            out.push(String::from(*item));
        }

        out
    }

    #[test]
    fn runs_set_and_unset() {
        let mut vars = Vars::new();

        let res = run_builtin("set", &args(&["name", "Tongan"]), &mut vars).expect("builtin");
        assert_eq!(res.status, 0);
        assert_eq!(vars.get("name"), Some(Value::Text(String::from("Tongan"))));

        let res = run_builtin("set", &args(&["nums", "1", "2"]), &mut vars).expect("builtin");
        assert_eq!(res.status, 0);
        assert_eq!(vars.get("nums"), Some(Value::List(args(&["1", "2"]))));

        let res = run_builtin("unset", &args(&["name", "nums"]), &mut vars).expect("builtin");
        assert_eq!(res.status, 0);
        assert_eq!(vars.get("name"), None);
        assert_eq!(vars.get("nums"), None);

        let bad = run_builtin("set", &args(&["status", "5"]), &mut vars).expect("builtin");
        assert_eq!(bad.status, 1);
        assert!(bad.stderr.contains("read-only"));
    }

    #[test]
    fn runs_export() {
        let mut vars = Vars::new();

        let res = run_builtin("export", &args(&["APP", "teesh"]), &mut vars).expect("builtin");
        assert_eq!(res.status, 0);
        assert!(vars.is_exported("APP"));
        assert_eq!(vars.get("APP"), Some(Value::Text(String::from("teesh"))));

        vars.set("LOCAL", Value::Text(String::from("1")))
            .expect("valid");
        let res = run_builtin("export", &args(&["LOCAL"]), &mut vars).expect("builtin");
        assert_eq!(res.status, 0);
        assert!(vars.is_exported("LOCAL"));

        let bad = run_builtin("export", &args(&["1bad", "x"]), &mut vars).expect("builtin");
        assert_eq!(bad.status, 1);
        assert!(bad.stderr.contains("invalid variable name"));
    }

    #[test]
    fn runs_exit() {
        let mut vars = Vars::new();
        vars.set_status(4);

        let res = run_builtin("exit", &[], &mut vars).expect("builtin");
        assert_eq!(res.should_exit, Some(4));

        let res = run_builtin("exit", &args(&["0"]), &mut vars).expect("builtin");
        assert_eq!(res.should_exit, Some(0));

        let bad = run_builtin("exit", &args(&["abc"]), &mut vars).expect("builtin");
        assert_eq!(bad.status, 1);
        assert_eq!(bad.should_exit, None);

        let extra = run_builtin("exit", &args(&["1", "2"]), &mut vars).expect("builtin");
        assert_eq!(extra.status, 1);
        assert_eq!(extra.should_exit, None);
    }

    #[test]
    fn returns_none_for_external_command() {
        let mut vars = Vars::new();
        assert_eq!(run_builtin("ls", &[], &mut vars), None);
    }
}
