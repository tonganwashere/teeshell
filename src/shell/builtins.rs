use std::fs;
use std::path::{Path, PathBuf};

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

pub fn is_builtin(name: &str) -> bool {
    matches!(name, "cd" | "set" | "export" | "unset" | "exit")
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
        _ => None,
    }
}

fn builtin_cd(args: &[String], vars: &mut Vars, cwd: &mut PathBuf) -> BuiltinResult {
    let raw = match args {
        [] => match home_dir(vars) {
            Some(home) => home,
            None => return BuiltinResult::err(String::from("cd: home directory not set\n")),
        },
        [path] => path.clone(),
        _ => return BuiltinResult::err(String::from("cd: too many arguments\n")),
    };

    if raw.is_empty() {
        return BuiltinResult::err(String::from("cd: empty path\n"));
    }

    let next = match resolve_dir(cwd, &raw) {
        Ok(path) => path,
        Err(msg) => return BuiltinResult::err(msg),
    };

    let _ = vars.export(
        "PWD",
        Some(Value::Text(next.to_string_lossy().into_owned())),
    );
    *cwd = next;
    BuiltinResult::ok()
}

fn resolve_dir(cwd: &Path, raw: &str) -> Result<PathBuf, String> {
    let candidate = cwd.join(raw);

    let meta = match fs::metadata(&candidate) {
        Ok(meta) => meta,
        Err(err) => return Err(format!("cd: {raw}: {err}\n")),
    };

    if !meta.is_dir() {
        return Err(format!("cd: not a directory: {raw}\n"));
    }

    // verify +x traversal permission on unix
    if let Err(err) = fs::metadata(candidate.join(".")) {
        return Err(format!("cd: {raw}: {err}\n"));
    }

    let canonical = match fs::canonicalize(&candidate) {
        Ok(path) => path,
        Err(err) => return Err(format!("cd: {raw}: {err}\n")),
    };

    Ok(strip_verbatim_prefix(canonical))
}

#[cfg(windows)]
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    if let Some(text) = path.to_str()
        && let Some(rest) = text.strip_prefix(r"\\?\")
        && rest.as_bytes().get(1) == Some(&b':')
    {
        return PathBuf::from(rest);
    }

    path
}

#[cfg(not(windows))]
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    path
}

fn home_dir(vars: &Vars) -> Option<String> {
    for key in ["HOME", "USERPROFILE"] {
        if let Some(value) = vars.get(key) {
            let path = value.to_joined();

            if !path.is_empty() {
                return Some(path);
            }
        }
    }

    None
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

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let path = std::env::temp_dir().join(format!("teesh_cd_{}_{name}", std::process::id()));
            fs::create_dir_all(&path).expect("create temp dir");
            let canonical = strip_verbatim_prefix(fs::canonicalize(&path).expect("canonicalize"));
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
}
