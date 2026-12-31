use std::ffi::{OsStr, OsString, c_int};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use nix::sys::signal::{SaFlags, SigAction, SigHandler, SigSet, Signal, sigaction};

extern "C" fn handle_sigint(_: c_int) {}

pub fn setup_signals() {
    let action = SigAction::new(
        SigHandler::Handler(handle_sigint),
        SaFlags::empty(),
        SigSet::empty(),
    );

    // caught handler resets to SIG_DFL in children on exec
    unsafe {
        let _ = sigaction(Signal::SIGINT, &action);
    }
}

pub fn normalize_path(path: PathBuf) -> PathBuf {
    path
}

pub fn path_list_separator() -> &'static str {
    ":"
}

pub fn is_path_var(name: &str) -> bool {
    name == "PATH"
}

pub fn config_dir(get_env: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    if let Some(xdg) = absolute_env(get_env("XDG_CONFIG_HOME")) {
        return Some(xdg.join("teeshell"));
    }

    let home = non_empty(get_env("HOME"))?;
    Some(PathBuf::from(home).join(".config").join("teeshell"))
}

pub fn data_dir(get_env: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    if let Some(xdg) = absolute_env(get_env("XDG_DATA_HOME")) {
        return Some(xdg.join("teeshell"));
    }

    let home = non_empty(get_env("HOME"))?;
    Some(
        PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("teeshell"),
    )
}

pub fn find_executable(name: &str, paths: Option<&str>, cwd: &Path) -> Option<PathBuf> {
    which::which_in(name, paths, cwd).ok()
}

pub struct ExecutableChecker;

impl ExecutableChecker {
    pub fn new() -> ExecutableChecker {
        ExecutableChecker
    }

    pub fn is_executable(&self, path: &Path) -> bool {
        fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }

    pub fn command_name(&self, path: &Path, file_name: &OsStr) -> Option<String> {
        if !self.is_executable(path) {
            return None;
        }

        file_name.to_str().map(String::from)
    }
}

fn absolute_env(val: Option<OsString>) -> Option<PathBuf> {
    let path = PathBuf::from(non_empty(val)?);
    path.is_absolute().then_some(path)
}

fn non_empty(val: Option<OsString>) -> Option<OsString> {
    val.filter(|v| !v.is_empty())
}
