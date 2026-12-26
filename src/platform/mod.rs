#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use unix as imp;
#[cfg(windows)]
use windows as imp;

use std::env;
use std::ffi::OsString;
use std::io;
use std::path::PathBuf;

pub fn setup_signals() {
    imp::setup_signals();
}

pub fn env_vars() -> Vec<(OsString, OsString)> {
    env::vars_os().collect()
}

pub fn current_dir() -> io::Result<PathBuf> {
    env::current_dir()
}

pub fn path_list_separator() -> &'static str {
    imp::path_list_separator()
}

pub fn is_path_var(name: &str) -> bool {
    imp::is_path_var(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_env_and_current_dir() {
        assert!(current_dir().expect("current dir").is_dir());
        assert_eq!(env_vars().len(), env::vars_os().count());
    }

    #[test]
    fn reports_platform_path_rules() {
        assert!(is_path_var("PATH"));
        assert!(!is_path_var("HOME"));

        #[cfg(unix)]
        {
            assert_eq!(path_list_separator(), ":");
            assert!(!is_path_var("Path"));
        }

        #[cfg(windows)]
        {
            assert_eq!(path_list_separator(), ";");
            assert!(is_path_var("Path"));
        }
    }
}
