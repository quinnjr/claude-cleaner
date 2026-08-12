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
    /// Missing or unparseable file falls back to defaults.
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
        std::fs::read_to_string(p)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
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
}
