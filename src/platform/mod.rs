pub mod terminal;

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
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum ResolveDirError {
    NotDirectory,
    Io(io::Error),
}

pub fn setup_signals() {
    imp::setup_signals();
}

pub fn env_vars() -> Vec<(OsString, OsString)> {
    env::vars_os().collect()
}

pub fn current_dir() -> io::Result<PathBuf> {
    env::current_dir()
}

pub fn normalize_path(path: PathBuf) -> PathBuf {
    imp::normalize_path(path)
}

pub fn resolve_dir(cwd: &Path, raw: &str) -> Result<PathBuf, ResolveDirError> {
    let candidate = cwd.join(raw);
    let meta = fs::metadata(&candidate).map_err(ResolveDirError::Io)?;

    if !meta.is_dir() {
        return Err(ResolveDirError::NotDirectory);
    }

    // verify +x traversal permission on unix
    fs::metadata(candidate.join(".")).map_err(ResolveDirError::Io)?;

    let canonical = fs::canonicalize(&candidate).map_err(ResolveDirError::Io)?;
    Ok(normalize_path(canonical))
}

pub fn path_list_separator() -> &'static str {
    imp::path_list_separator()
}

pub fn is_path_var(name: &str) -> bool {
    imp::is_path_var(name)
}

pub fn config_file_path() -> Option<PathBuf> {
    imp::config_dir(&env_var_os).map(|dir| dir.join("config.toml"))
}

pub fn history_file_path() -> Option<PathBuf> {
    imp::data_dir(&env_var_os).map(|dir| dir.join("history"))
}

fn env_var_os(name: &str) -> Option<OsString> {
    env::var_os(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let path = env::temp_dir().join(format!("teesh_plat_{}_{name}", std::process::id()));
            fs::create_dir_all(&path).expect("create temp dir");
            let canonical = normalize_path(fs::canonicalize(&path).expect("canonicalize"));
            TempDir(canonical)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn reads_env_and_current_dir() {
        assert!(current_dir().expect("current dir").is_dir());
        assert_eq!(env_vars().len(), env::vars_os().count());
    }

    #[test]
    fn resolves_directories_and_rejects_files_or_missing() {
        let dir = TempDir::new("resolve");
        let file = dir.0.join("note.txt");
        fs::write(&file, "hi").expect("write file");

        assert_eq!(resolve_dir(&dir.0, ".").expect("resolve dot"), dir.0);
        assert!(matches!(
            resolve_dir(&dir.0, "note.txt"),
            Err(ResolveDirError::NotDirectory)
        ));
        assert!(matches!(
            resolve_dir(&dir.0, "missing_dir_xyz"),
            Err(ResolveDirError::Io(_))
        ));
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
            assert_eq!(
                normalize_path(PathBuf::from(r"\\?\C:\Users")),
                PathBuf::from(r"C:\Users")
            );
        }
    }

    #[test]
    fn resolves_config_and_data_dirs_from_env() {
        let lookup = |pairs: &[(&str, &str)]| {
            let pairs: Vec<(String, OsString)> = pairs
                .iter()
                .map(|(k, v)| (String::from(*k), OsString::from(*v)))
                .collect();

            move |key: &str| pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
        };

        #[cfg(unix)]
        {
            let xdg = lookup(&[
                ("XDG_CONFIG_HOME", "/tmp/cfg"),
                ("XDG_DATA_HOME", "/tmp/data"),
                ("HOME", "/home/tongan"),
            ]);
            assert_eq!(
                imp::config_dir(&xdg),
                Some(PathBuf::from("/tmp/cfg/teeshell"))
            );
            assert_eq!(
                imp::data_dir(&xdg),
                Some(PathBuf::from("/tmp/data/teeshell"))
            );

            let rel_xdg = lookup(&[
                ("XDG_CONFIG_HOME", "relative/cfg"),
                ("XDG_DATA_HOME", ""),
                ("HOME", "/home/tongan"),
            ]);
            assert_eq!(
                imp::config_dir(&rel_xdg),
                Some(PathBuf::from("/home/tongan/.config/teeshell"))
            );
            assert_eq!(
                imp::data_dir(&rel_xdg),
                Some(PathBuf::from("/home/tongan/.local/share/teeshell"))
            );
        }

        #[cfg(windows)]
        {
            let appdata = lookup(&[
                ("APPDATA", r"C:\Users\t\AppData\Roaming"),
                ("LOCALAPPDATA", r"C:\Users\t\AppData\Local"),
                ("USERPROFILE", r"C:\Users\t"),
            ]);
            assert_eq!(
                imp::config_dir(&appdata),
                Some(PathBuf::from(r"C:\Users\t\AppData\Roaming\teeshell"))
            );
            assert_eq!(
                imp::data_dir(&appdata),
                Some(PathBuf::from(r"C:\Users\t\AppData\Local\teeshell"))
            );

            let fallback = lookup(&[("APPDATA", ""), ("USERPROFILE", r"C:\Users\t")]);
            assert_eq!(
                imp::config_dir(&fallback),
                Some(PathBuf::from(r"C:\Users\t\.config\teeshell"))
            );
            assert_eq!(
                imp::data_dir(&fallback),
                Some(PathBuf::from(r"C:\Users\t\.local\share\teeshell"))
            );
        }

        let empty = lookup(&[]);
        assert_eq!(imp::config_dir(&empty), None);
        assert_eq!(imp::data_dir(&empty), None);
    }
}
