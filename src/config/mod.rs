use std::fs;
use std::io;
use std::path::Path;

use serde::Deserialize;

use crate::history::PrivacyFilter;

const DEFAULT_PROMPT: &str = "teesh> ";
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub prompt: PromptConfig,
    pub history: HistoryConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PromptConfig {
    pub text: String,
}

impl Default for PromptConfig {
    fn default() -> PromptConfig {
        PromptConfig {
            text: String::from(DEFAULT_PROMPT),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HistoryConfig {
    pub enabled: bool,
    pub ignore_leading_space: bool,
    pub filter_secrets: bool,
    pub ignore_patterns: Vec<String>,
}

impl Default for HistoryConfig {
    fn default() -> HistoryConfig {
        HistoryConfig {
            enabled: true,
            ignore_leading_space: true,
            filter_secrets: true,
            ignore_patterns: Vec::new(),
        }
    }
}

impl HistoryConfig {
    pub fn privacy_filter(&self) -> PrivacyFilter {
        PrivacyFilter {
            ignore_leading_space: self.ignore_leading_space,
            filter_secrets: self.filter_secrets,
            extra_patterns: self.ignore_patterns.clone(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct LoadOutcome {
    pub config: Config,
    pub warning: Option<String>,
}

fn parse(input: &str) -> Result<Config, String> {
    let config: Config = toml::from_str(input).map_err(|err| err.to_string())?;
    validate(&config)?;
    Ok(config)
}

fn load_from_str(input: &str, source: &str) -> LoadOutcome {
    match parse(input) {
        Ok(config) => LoadOutcome {
            config,
            warning: None,
        },
        Err(err) => LoadOutcome {
            config: Config::default(),
            warning: Some(format!(
                "teesh: invalid config in {source}:\n{err}\nusing defaults"
            )),
        },
    }
}

pub fn load_file(path: &Path) -> LoadOutcome {
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return LoadOutcome {
                config: Config::default(),
                warning: None,
            };
        }
        Err(err) => return read_warning(path, &err.to_string()),
    };

    if meta.len() > MAX_CONFIG_BYTES {
        return read_warning(path, "file exceeds 1 MiB limit");
    }

    match fs::read_to_string(path) {
        Ok(contents) => load_from_str(&contents, &path.display().to_string()),
        Err(err) => read_warning(path, &err.to_string()),
    }
}

fn validate(config: &Config) -> Result<(), String> {
    if config.prompt.text.is_empty() {
        return Err(String::from("prompt.text cannot be empty"));
    }

    if config.prompt.text.chars().any(char::is_control) {
        return Err(String::from(
            "prompt.text cannot contain control characters",
        ));
    }

    if config.history.ignore_patterns.iter().any(|p| p.is_empty()) {
        return Err(String::from(
            "history.ignore_patterns cannot contain an empty string",
        ));
    }

    Ok(())
}

fn read_warning(path: &Path, reason: &str) -> LoadOutcome {
    LoadOutcome {
        config: Config::default(),
        warning: Some(format!(
            "teesh: could not load {}: {reason}; using defaults",
            path.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let path =
                std::env::temp_dir().join(format!("teesh_cfg_{}_{name}", std::process::id()));
            fs::create_dir_all(&path).expect("create temp dir");
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn parses_defaults_and_partial_overrides() {
        assert_eq!(parse("").expect("empty"), Config::default());

        let toml = r#"
[prompt]
text = "dev> "

[history]
filter_secrets = false
ignore_patterns = ["corp-token"]
"#;
        let cfg = parse(toml).expect("partial");
        assert_eq!(cfg.prompt.text, "dev> ");
        assert!(cfg.history.enabled);
        assert!(cfg.history.ignore_leading_space);
        assert!(!cfg.history.filter_secrets);
        assert_eq!(cfg.history.ignore_patterns, vec!["corp-token"]);
        assert_eq!(
            cfg.history.privacy_filter().extra_patterns,
            vec!["corp-token"]
        );
    }

    #[test]
    fn rejects_syntax_unknown_keys_and_invalid_values_with_fallback() {
        let bad_syntax = load_from_str("[prompt\ntext = 1", "config.toml");
        assert_eq!(bad_syntax.config, Config::default());
        let warn = bad_syntax.warning.expect("syntax warning");
        assert!(warn.contains("line 1") || warn.contains("1:"));

        let unknown = load_from_str("[prompt]\ntextt = '> '", "config.toml");
        assert_eq!(unknown.config, Config::default());
        assert!(unknown.warning.expect("unknown field").contains("textt"));

        let empty_prompt = load_from_str("[prompt]\ntext = ''", "config.toml");
        assert_eq!(empty_prompt.config, Config::default());
        assert!(
            empty_prompt
                .warning
                .expect("empty prompt")
                .contains("prompt.text cannot be empty")
        );

        for bad in ["\"bad\\u001b> \"", "\"line1\\nline2> \""] {
            let ctrl = load_from_str(&format!("[prompt]\ntext = {bad}"), "config.toml");
            assert_eq!(ctrl.config, Config::default());
            assert!(
                ctrl.warning
                    .expect("control char warning")
                    .contains("control characters")
            );
        }

        let empty_pat = load_from_str("[history]\nignore_patterns = ['']", "config.toml");
        assert_eq!(empty_pat.config, Config::default());
        assert!(empty_pat.warning.is_some());
    }

    #[test]
    fn loads_missing_valid_and_oversized_files_safely() {
        let dir = TempDir::new("files");
        let missing = dir.0.join("missing.toml");
        let out = load_file(&missing);
        assert_eq!(out.config, Config::default());
        assert_eq!(out.warning, None);

        let valid = dir.0.join("config.toml");
        fs::write(&valid, "[prompt]\ntext = 'ok> '\n").expect("write");
        let out = load_file(&valid);
        assert_eq!(out.config.prompt.text, "ok> ");
        assert_eq!(out.warning, None);

        let huge = dir.0.join("huge.toml");
        fs::write(&huge, vec![b' '; (MAX_CONFIG_BYTES + 1) as usize]).expect("write huge");
        let out = load_file(&huge);
        assert_eq!(out.config, Config::default());
        assert!(out.warning.expect("size warning").contains("1 MiB"));
    }
}
