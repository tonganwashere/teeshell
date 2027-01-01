use std::fs;
use std::path::{Path, PathBuf};

use crate::platform::{self, ResolveDirError};
use crate::shell::variables::{Value, VarError, VarScope, Vars};

#[derive(Debug, PartialEq, Eq)]
pub struct BuiltinResult {
    pub status: i32,
    pub stderr: String,
    pub should_exit: Option<i32>,
}

impl BuiltinResult {
    fn ok() -> BuiltinResult {
        BuiltinResult::status(0)
    }

    fn status(status: i32) -> BuiltinResult {
        BuiltinResult {
            status,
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

pub const BUILTIN_NAMES: &[&str] = &[
    "cd", "set", "export", "unset", "exit", "test", "true", "false", "break", "continue", "return",
    "not", "source", "alias", "unalias",
];

pub fn is_builtin(name: &str) -> bool {
    BUILTIN_NAMES.contains(&name)
}

pub fn builtin_description(name: &str) -> Option<&'static str> {
    match name {
        "cd" => Some("change working directory"),
        "set" => Some("set a shell variable"),
        "export" => Some("export a variable to child processes"),
        "unset" => Some("remove a shell variable"),
        "exit" => Some("exit the shell"),
        "test" => Some("evaluate a conditional expression"),
        "true" => Some("exit with status 0"),
        "false" => Some("exit with status 1"),
        "break" => Some("exit the current loop"),
        "continue" => Some("skip to the next loop iteration"),
        "return" => Some("return from the current function"),
        "not" => Some("invert a command's exit status"),
        "source" => Some("execute a script in the current shell"),
        "alias" => Some("define or list command aliases"),
        "unalias" => Some("remove command aliases"),
        _ => None,
    }
}

pub fn run_builtin(
    name: &str,
    args: &[String],
    vars: &mut Vars,
    cwd: &mut PathBuf,
) -> Option<BuiltinResult> {
    match name {
        "cd" => Some(builtin_cd(args, vars, cwd)),
        "set" => Some(builtin_set(args, vars)),
        "export" => Some(builtin_export(args, vars)),
        "unset" => Some(builtin_unset(args, vars)),
        "exit" => Some(builtin_exit(args, vars)),
        "test" => Some(builtin_test(args, cwd)),
        "true" => Some(BuiltinResult::ok()),
        "false" => Some(BuiltinResult::status(1)),
        _ => None,
    }
}

fn builtin_cd(args: &[String], vars: &mut Vars, cwd: &mut PathBuf) -> BuiltinResult {
    let raw = match args {
        [] => match vars.home_dir() {
            Some(home) => home,
            None => return BuiltinResult::err(String::from("cd: home directory not set\n")),
        },
        [path] => path.clone(),
        _ => return BuiltinResult::err(String::from("cd: too many arguments\n")),
    };

    if raw.is_empty() {
        return BuiltinResult::err(String::from("cd: empty path\n"));
    }

    let next = match platform::resolve_dir(cwd, &raw) {
        Ok(path) => path,
        Err(ResolveDirError::NotDirectory) => {
            return BuiltinResult::err(format!("cd: not a directory: {raw}\n"));
        }
        Err(ResolveDirError::Io(err)) => {
            return BuiltinResult::err(format!("cd: {raw}: {err}\n"));
        }
    };

    let _ = vars.set_scoped(
        "PWD",
        Value::Text(next.to_string_lossy().into_owned()),
        VarScope::Global,
        true,
    );
    *cwd = next;
    BuiltinResult::ok()
}

fn builtin_set(args: &[String], vars: &mut Vars) -> BuiltinResult {
    let mut scope = VarScope::Default;
    let mut export = false;
    let mut idx = 0;

    while let Some(arg) = args.get(idx) {
        if arg == "--" {
            idx += 1;
            break;
        }

        if arg.starts_with("--") {
            return BuiltinResult::err(format!("set: unknown option: {arg}\n"));
        }

        if !arg.starts_with('-') || arg == "-" {
            break;
        }

        for ch in arg.chars().skip(1) {
            match ch {
                'l' => {
                    if scope == VarScope::Global {
                        return BuiltinResult::err(String::from("set: cannot combine -l and -g\n"));
                    }

                    scope = VarScope::Local;
                }
                'g' => {
                    if scope == VarScope::Local {
                        return BuiltinResult::err(String::from("set: cannot combine -l and -g\n"));
                    }

                    scope = VarScope::Global;
                }
                'x' => export = true,
                _ => return BuiltinResult::err(format!("set: unknown option: -{ch}\n")),
            }
        }

        idx += 1;
    }

    let (name, values) = match args[idx..].split_first() {
        Some(pair) => pair,
        None => return BuiltinResult::err(String::from("set: missing variable name\n")),
    };

    match vars.set_scoped(name, Value::from_items(values.to_vec()), scope, export) {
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

pub(crate) fn parse_status_arg(cmd: &str, args: &[String], current: i32) -> Result<i32, String> {
    match args {
        [] => Ok(current),
        [arg] => arg
            .parse::<i32>()
            .map_err(|_| format!("{cmd}: invalid status: {arg}\n")),
        _ => Err(format!("{cmd}: too many arguments\n")),
    }
}

fn builtin_exit(args: &[String], vars: &Vars) -> BuiltinResult {
    let code = match parse_status_arg("exit", args, vars.status()) {
        Ok(n) => n,
        Err(msg) => return BuiltinResult::err(msg),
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

fn builtin_test(args: &[String], cwd: &Path) -> BuiltinResult {
    match eval_test(args, cwd) {
        Ok(true) => BuiltinResult::ok(),
        Ok(false) => BuiltinResult::status(1),
        Err(msg) => BuiltinResult {
            status: 2,
            stderr: format!("test: {msg}\n"),
            should_exit: None,
        },
    }
}

fn eval_test(mut args: &[String], cwd: &Path) -> Result<bool, String> {
    let mut invert = false;

    while args.len() >= 2 && args[0] == "!" && !(args.len() == 3 && is_binary_op(&args[1])) {
        invert = !invert;
        args = &args[1..];
    }

    let result = eval_test_inner(args, cwd)?;
    Ok(if invert { !result } else { result })
}

fn eval_test_inner(args: &[String], cwd: &Path) -> Result<bool, String> {
    match args {
        [] => Ok(false),
        [value] => Ok(!value.is_empty()),
        [op, arg] => eval_unary_test(op, arg, cwd),
        [left, op, right] => eval_binary_test(left, op, right),
        _ => Err(String::from("too many arguments")),
    }
}

fn eval_unary_test(op: &str, arg: &str, cwd: &Path) -> Result<bool, String> {
    match op {
        "-n" => Ok(!arg.is_empty()),
        "-z" => Ok(arg.is_empty()),
        "-e" => Ok(!arg.is_empty() && fs::metadata(cwd.join(arg)).is_ok()),
        "-f" => Ok(!arg.is_empty() && fs::metadata(cwd.join(arg)).is_ok_and(|m| m.is_file())),
        "-d" => Ok(!arg.is_empty() && fs::metadata(cwd.join(arg)).is_ok_and(|m| m.is_dir())),
        "-L" => Ok(!arg.is_empty()
            && fs::symlink_metadata(cwd.join(arg)).is_ok_and(|m| m.file_type().is_symlink())),
        "-s" => Ok(!arg.is_empty()
            && fs::metadata(cwd.join(arg)).is_ok_and(|m| m.is_file() && m.len() > 0)),
        _ => Err(format!("unknown operator: {op}")),
    }
}

fn is_binary_op(op: &str) -> bool {
    matches!(
        op,
        "=" | "==" | "!=" | "-eq" | "-ne" | "-lt" | "-le" | "-gt" | "-ge"
    )
}

fn eval_binary_test(left: &str, op: &str, right: &str) -> Result<bool, String> {
    match op {
        "=" | "==" => Ok(left == right),
        "!=" => Ok(left != right),
        "-eq" | "-ne" | "-lt" | "-le" | "-gt" | "-ge" => {
            let a = parse_test_int(left)?;
            let b = parse_test_int(right)?;

            Ok(match op {
                "-eq" => a == b,
                "-ne" => a != b,
                "-lt" => a < b,
                "-le" => a <= b,
                "-gt" => a > b,
                "-ge" => a >= b,
                _ => false,
            })
        }
        _ => Err(format!("unknown operator: {op}")),
    }
}

fn parse_test_int(raw: &str) -> Result<i64, String> {
    raw.trim()
        .parse::<i64>()
        .map_err(|_| format!("invalid integer: {raw}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let path = std::env::temp_dir().join(format!("teesh_cd_{}_{name}", std::process::id()));
            fs::create_dir_all(&path).expect("create temp dir");
            let canonical =
                platform::normalize_path(fs::canonicalize(&path).expect("canonicalize"));
            TempDir(canonical)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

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
        let mut cwd = PathBuf::from(".");

        let res =
            run_builtin("set", &args(&["name", "Tongan"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(res.status, 0);
        assert_eq!(vars.get("name"), Some(Value::Text(String::from("Tongan"))));

        let res =
            run_builtin("set", &args(&["nums", "1", "2"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(res.status, 0);
        assert_eq!(vars.get("nums"), Some(Value::List(args(&["1", "2"]))));

        let res = run_builtin("set", &args(&["empty"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(res.status, 0);
        assert_eq!(vars.get("empty"), Some(Value::List(Vec::new())));

        let res =
            run_builtin("unset", &args(&["name", "nums"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(res.status, 0);
        assert_eq!(vars.get("name"), None);
        assert_eq!(vars.get("nums"), None);

        let bad =
            run_builtin("set", &args(&["status", "5"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(bad.status, 1);
        assert!(bad.stderr.contains("read-only"));

        vars.push_scope();
        let local =
            run_builtin("set", &args(&["-l", "tmp", "1"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(local.status, 0);
        let global = run_builtin("set", &args(&["-gx", "APP", "teesh"]), &mut vars, &mut cwd)
            .expect("builtin");
        assert_eq!(global.status, 0);
        let dashed = run_builtin("set", &args(&["--", "flags", "-a"]), &mut vars, &mut cwd)
            .expect("builtin");
        assert_eq!(dashed.status, 0);
        assert_eq!(vars.get("flags"), Some(Value::Text(String::from("-a"))));

        let conflict =
            run_builtin("set", &args(&["-lg", "x", "1"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(conflict.status, 1);
        assert!(conflict.stderr.contains("-l and -g"));

        let unknown =
            run_builtin("set", &args(&["-z", "x", "1"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(unknown.status, 1);
        assert!(unknown.stderr.contains("unknown option"));

        vars.pop_scope();
        assert_eq!(vars.get("tmp"), None);
        assert_eq!(vars.get("APP"), Some(Value::Text(String::from("teesh"))));
        assert!(vars.is_exported("APP"));
    }

    #[test]
    fn runs_export() {
        let mut vars = Vars::new();
        let mut cwd = PathBuf::from(".");

        let res =
            run_builtin("export", &args(&["APP", "teesh"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(res.status, 0);
        assert!(vars.is_exported("APP"));
        assert_eq!(vars.get("APP"), Some(Value::Text(String::from("teesh"))));

        vars.set("LOCAL", Value::Text(String::from("1")))
            .expect("valid");
        let res = run_builtin("export", &args(&["LOCAL"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(res.status, 0);
        assert!(vars.is_exported("LOCAL"));

        let bad =
            run_builtin("export", &args(&["1bad", "x"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(bad.status, 1);
        assert!(bad.stderr.contains("invalid variable name"));
    }

    #[test]
    fn runs_exit() {
        let mut vars = Vars::new();
        let mut cwd = PathBuf::from(".");
        vars.set_status(4);

        let res = run_builtin("exit", &[], &mut vars, &mut cwd).expect("builtin");
        assert_eq!(res.should_exit, Some(4));

        let res = run_builtin("exit", &args(&["0"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(res.should_exit, Some(0));

        let bad = run_builtin("exit", &args(&["abc"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(bad.status, 1);
        assert_eq!(bad.should_exit, None);

        let extra = run_builtin("exit", &args(&["1", "2"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(extra.status, 1);
        assert_eq!(extra.should_exit, None);
    }

    #[test]
    fn runs_cd() {
        let dir = TempDir::new("basic");
        let sub = dir.0.join("sub");
        let file = dir.0.join("note.txt");
        fs::create_dir_all(&sub).expect("create sub");
        fs::write(&file, "hi").expect("write file");

        let mut vars = Vars::new();
        let mut cwd = std::env::current_dir().expect("current dir");
        let root_str = dir.0.to_string_lossy().into_owned();

        let res = run_builtin("cd", &args(&[&root_str]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(res.status, 0);
        assert_eq!(cwd, dir.0);
        assert_eq!(vars.get("PWD"), Some(Value::Text(root_str.clone())));
        assert!(vars.is_exported("PWD"));

        let res = run_builtin("cd", &args(&["sub"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(res.status, 0);
        assert_eq!(cwd, sub);

        let res = run_builtin("cd", &args(&[".."]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(res.status, 0);
        assert_eq!(cwd, dir.0);

        let not_dir =
            run_builtin("cd", &args(&["note.txt"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(not_dir.status, 1);
        assert!(not_dir.stderr.contains("not a directory"));
        assert_eq!(cwd, dir.0);

        let missing = run_builtin(
            "cd",
            &args(&["definitely_missing_dir_xyz/.."]),
            &mut vars,
            &mut cwd,
        )
        .expect("builtin");
        assert_eq!(missing.status, 1);
        assert_eq!(cwd, dir.0);

        let empty = run_builtin("cd", &args(&[""]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(empty.status, 1);
        assert!(empty.stderr.contains("empty path"));

        let no_home = run_builtin("cd", &[], &mut vars, &mut cwd).expect("builtin");
        assert_eq!(no_home.status, 1);

        vars.set("HOME", Value::Text(String::new())).expect("valid");
        vars.set(
            "USERPROFILE",
            Value::Text(sub.to_string_lossy().into_owned()),
        )
        .expect("valid");
        let home = run_builtin("cd", &[], &mut vars, &mut cwd).expect("builtin");
        assert_eq!(home.status, 0);
        assert_eq!(cwd, sub);

        let extra = run_builtin("cd", &args(&["a", "b"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(extra.status, 1);
    }

    #[cfg(unix)]
    #[test]
    fn resolves_cd_through_symlink_and_parent() {
        let dir = TempDir::new("symlink");
        let child = dir.0.join("real/child");
        let sibling = dir.0.join("real/sibling");
        let link = dir.0.join("link");
        fs::create_dir_all(&child).expect("create child");
        fs::create_dir_all(&sibling).expect("create sibling");
        std::os::unix::fs::symlink(&child, &link).expect("create symlink");

        let mut vars = Vars::new();
        let mut cwd = dir.0.clone();

        let res = run_builtin("cd", &args(&["link"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(res.status, 0);
        assert_eq!(cwd, child);

        let res = run_builtin("cd", &args(&["../sibling"]), &mut vars, &mut cwd).expect("builtin");
        assert_eq!(res.status, 0);
        assert_eq!(cwd, sibling);
    }

    #[test]
    fn returns_none_for_external_command() {
        let mut vars = Vars::new();
        let mut cwd = PathBuf::from(".");
        assert_eq!(run_builtin("ls", &[], &mut vars, &mut cwd), None);
    }

    #[test]
    fn runs_test_true_and_false() {
        let dir = TempDir::new("test_builtin");
        let sub = dir.0.join("sub");
        let file = dir.0.join("note.txt");
        let empty = dir.0.join("empty.txt");
        fs::create_dir_all(&sub).expect("create sub");
        fs::write(&file, "hi").expect("write file");
        fs::write(&empty, "").expect("write empty");

        let mut vars = Vars::new();
        let mut cwd = dir.0.clone();

        assert_eq!(
            run_builtin("true", &[], &mut vars, &mut cwd)
                .expect("true")
                .status,
            0
        );
        assert_eq!(
            run_builtin("false", &[], &mut vars, &mut cwd)
                .expect("false")
                .status,
            1
        );

        let mut check = |items: &[&str]| {
            run_builtin("test", &args(items), &mut vars, &mut cwd)
                .expect("test")
                .status
        };

        assert_eq!(check(&[]), 1);
        assert_eq!(check(&[""]), 1);
        assert_eq!(check(&["hi"]), 0);
        assert_eq!(check(&["!"]), 0);
        assert_eq!(check(&["!", ""]), 0);
        assert_eq!(check(&["-n", "ok"]), 0);
        assert_eq!(check(&["-z", ""]), 0);
        assert_eq!(check(&["-e", "note.txt"]), 0);
        assert_eq!(check(&["-f", "note.txt"]), 0);
        assert_eq!(check(&["-d", "sub"]), 0);
        assert_eq!(check(&["-d", ""]), 1);
        assert_eq!(check(&["-s", "note.txt"]), 0);
        assert_eq!(check(&["-s", "empty.txt"]), 1);
        assert_eq!(check(&["-s", "sub"]), 1);
        assert_eq!(check(&["!", "-f", "missing"]), 0);
        assert_eq!(check(&["a", "=", "a"]), 0);
        assert_eq!(check(&["a", "!=", "b"]), 0);
        assert_eq!(check(&["!", "=", "x"]), 1);
        assert_eq!(check(&["!", "a", "=", "b"]), 0);
        assert_eq!(check(&["2", "-lt", "10"]), 0);
        assert_eq!(check(&["10", "-ge", "10"]), 0);
        assert_eq!(check(&["-5", "-eq", "-5"]), 0);
        assert_eq!(check(&["2", "-eq", "abc"]), 2);
        assert_eq!(check(&["!", "2", "-eq", "abc"]), 2);
        assert_eq!(check(&["-q", "x"]), 2);
        assert_eq!(check(&["a", "b", "c", "d"]), 2);
    }
}
