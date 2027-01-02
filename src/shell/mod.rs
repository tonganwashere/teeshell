pub mod builtins;
pub mod evaluator;
pub mod expand;
pub mod variables;

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShellSnapshot {
    pub cwd: PathBuf,
    pub path: Option<String>,
    pub home: Option<String>,
    pub var_names: Vec<String>,
    pub function_names: Vec<String>,
    pub aliases: Vec<(String, String)>,
}

impl ShellSnapshot {
    pub fn has_function(&self, name: &str) -> bool {
        self.function_names.iter().any(|item| item == name)
    }

    pub fn has_alias(&self, name: &str) -> bool {
        self.aliases.iter().any(|(item, _)| item == name)
    }
}

#[derive(Debug, Default)]
struct SnapshotInner {
    version: u64,
    snapshot: ShellSnapshot,
}

#[derive(Debug, Clone, Default)]
pub struct SharedSnapshot {
    inner: Arc<RwLock<SnapshotInner>>,
}

impl SharedSnapshot {
    pub fn new(snapshot: ShellSnapshot) -> SharedSnapshot {
        SharedSnapshot {
            inner: Arc::new(RwLock::new(SnapshotInner {
                version: 0,
                snapshot,
            })),
        }
    }

    pub fn update(&self, snapshot: ShellSnapshot) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.version = guard.version.wrapping_add(1);
        guard.snapshot = snapshot;
    }

    pub fn with<R>(&self, f: impl FnOnce(&ShellSnapshot) -> R) -> R {
        self.with_version(|_, snapshot| f(snapshot))
    }

    pub fn with_version<R>(&self, f: impl FnOnce(u64, &ShellSnapshot) -> R) -> R {
        let guard = self
            .inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(guard.version, &guard.snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execution::IoMode;
    use crate::parser::parse;
    use crate::shell::evaluator::Shell;
    use crate::shell::variables::{Value, Vars};

    #[test]
    fn shared_snapshot_tracks_live_shell_updates() {
        let mut vars = Vars::new();
        vars.export(
            "PATH",
            Some(Value::List(vec![
                String::from("/bin"),
                String::from("/usr/bin"),
            ])),
        )
        .expect("valid");
        vars.set("HOME", Value::Text(String::from("/home/demo")))
            .expect("valid");

        let mut shell = Shell::with_state(vars, PathBuf::from("/tmp"), IoMode::Null);
        let shared = SharedSnapshot::new(shell.snapshot());
        let reader = shared.clone();

        let expected_path = format!("/bin{}/usr/bin", crate::platform::path_list_separator());
        reader.with(|snap| {
            assert_eq!(snap.cwd, PathBuf::from("/tmp"));
            assert_eq!(snap.path.as_deref(), Some(expected_path.as_str()));
            assert_eq!(snap.home.as_deref(), Some("/home/demo"));
            assert_eq!(snap.var_names, vec!["HOME", "PATH", "status"]);
        });

        let program =
            parse("set project teesh; unset HOME\nfunction greet\n  true\nend\nalias ll 'ls -la'")
                .expect("parse");
        shell.eval_program(&program);
        shared.update(shell.snapshot());

        reader.with(|snap| {
            assert_eq!(snap.home, None);
            assert_eq!(snap.var_names, vec!["PATH", "project", "status"]);
            assert_eq!(snap.function_names, vec!["greet"]);
            assert_eq!(
                snap.aliases,
                vec![(String::from("ll"), String::from("ls -la"))]
            );
        });
    }
}
