use std::ffi::OsString;
use std::path::PathBuf;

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

fn non_empty(val: Option<OsString>) -> Option<OsString> {
    val.filter(|v| !v.is_empty())
}
