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
