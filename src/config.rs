use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub older_than_days: u64,
    pub extra_paths: Vec<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            older_than_days: 30,
            extra_paths: Vec::new(),
        }
    }
}

impl Config {
    /// Load from `path`, or the default XDG location when `None`.
    /// Missing file falls back to defaults silently.
    /// Malformed TOML prints a warning and falls back to defaults.
    pub fn load(path: Option<&Path>) -> Self {
        let default_path;
        let p = match path {
            Some(p) => p,
            None => {
                default_path = dirs::config_dir()
                    .unwrap_or_default()
                    .join("claude-cleaner/config.toml");
                &default_path
            }
        };
        match std::fs::read_to_string(p) {
            Ok(s) => match toml::from_str::<Config>(&s) {
                Ok(config) => config,
                Err(e) => {
                    eprintln!("warning: failed to parse config {}: {e}", p.display());
                    Config::default()
                }
            },
            Err(_) => Config::default(), // File missing, return default silently
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gives_defaults() {
        let c = Config::load(Some(Path::new("/nonexistent/nope.toml")));
        assert_eq!(c.older_than_days, 30);
        assert!(c.extra_paths.is_empty());
    }

    #[test]
    fn parses_toml() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("config.toml");
        std::fs::write(&p, "older_than_days = 7\nextra_paths = [\"/a/b\"]\n").unwrap();
        let c = Config::load(Some(&p));
        assert_eq!(c.older_than_days, 7);
        assert_eq!(c.extra_paths, vec![PathBuf::from("/a/b")]);
    }

    #[test]
    fn malformed_toml_gives_defaults() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("config.toml");
        std::fs::write(&p, "not = [valid toml").unwrap();
        let c = Config::load(Some(&p));
        assert_eq!(c.older_than_days, 30);
        assert!(c.extra_paths.is_empty());
    }
}
