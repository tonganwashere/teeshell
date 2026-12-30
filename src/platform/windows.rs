use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

pub fn setup_signals() {}

pub fn normalize_path(path: PathBuf) -> PathBuf {
    if let Some(text) = path.to_str()
        && let Some(rest) = text.strip_prefix(r"\\?\")
        && rest.as_bytes().get(1) == Some(&b':')
    {
        return PathBuf::from(rest);
    }

    path
}

pub fn path_list_separator() -> &'static str {
    ";"
}

pub fn is_path_var(name: &str) -> bool {
    name.eq_ignore_ascii_case("PATH")
}

pub fn config_dir(get_env: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    if let Some(appdata) = non_empty(get_env("APPDATA")) {
        return Some(PathBuf::from(appdata).join("teeshell"));
    }

    let profile = non_empty(get_env("USERPROFILE"))?;
    Some(PathBuf::from(profile).join(".config").join("teeshell"))
}

pub fn data_dir(get_env: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    if let Some(local) = non_empty(get_env("LOCALAPPDATA")) {
        return Some(PathBuf::from(local).join("teeshell"));
    }

    let profile = non_empty(get_env("USERPROFILE"))?;
    Some(
        PathBuf::from(profile)
            .join(".local")
            .join("share")
            .join("teeshell"),
    )
}

pub struct ExecutableChecker {
    exts: Vec<String>,
}

impl ExecutableChecker {
    pub fn new() -> ExecutableChecker {
        let raw = env::var("PATHEXT")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| String::from(DEFAULT_PATHEXT));
        let exts = raw
            .split(';')
            .filter_map(|ext| {
                let trimmed = ext.trim();
                trimmed
                    .starts_with('.')
                    .then(|| trimmed.to_ascii_lowercase())
            })
            .collect();

        ExecutableChecker { exts }
    }

    pub fn is_executable(&self, path: &Path) -> bool {
        let Some(file_name) = path.file_name() else {
            return false;
        };

        self.command_name(path, file_name).is_some()
    }

    pub fn command_name(&self, path: &Path, file_name: &OsStr) -> Option<String> {
        let name = file_name.to_str()?;
        let lower = name.to_ascii_lowercase();
        let matched = self.exts.iter().find(|ext| lower.ends_with(ext.as_str()))?;
        let stem = name.get(..name.len().saturating_sub(matched.len()))?;

        if stem.is_empty() {
            return None;
        }

        let is_file = match fs::metadata(path) {
            Ok(meta) => meta.is_file(),
            Err(_) => fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()),
        };

        if !is_file {
            return None;
        }

        Some(String::from(stem))
    }
}

fn non_empty(val: Option<OsString>) -> Option<OsString> {
    val.filter(|v| !v.is_empty())
}
