pub fn setup_signals() {}

pub fn path_list_separator() -> &'static str {
    ";"
}

pub fn is_path_var(name: &str) -> bool {
    name.eq_ignore_ascii_case("PATH")
}
