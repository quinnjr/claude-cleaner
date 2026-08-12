use std::path::{Path, PathBuf};

use crate::model::*;

const HOME_MARKERS: &[&str] = &["projects", "todos", "shell-snapshots", "plugins", "session-env"];

pub fn looks_like_claude_home(p: &Path) -> bool {
    HOME_MARKERS.iter().any(|m| p.join(m).is_dir())
}

/// Discover Claude locations. `home` is the user's home dir, `tmp` the system
/// temp root — parameterized for testability.
pub fn discover(extra: &[PathBuf], home: &Path, tmp: &Path) -> Vec<Location> {
    let mut out = Vec::new();
    let default = home.join(".claude");
    if looks_like_claude_home(&default) {
        out.push(Location {
            name: "~/.claude".into(),
            root: default,
            kind: LocationKind::ClaudeHome,
        });
    }
    let profiles = home.join(".local/share/claude-profiles");
    if let Ok(entries) = std::fs::read_dir(&profiles) {
        let mut dirs: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        for p in dirs {
            if looks_like_claude_home(&p) {
                let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                out.push(Location {
                    name: format!("profile:{name}"),
                    root: p,
                    kind: LocationKind::ClaudeHome,
                });
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(tmp) {
        let mut dirs: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_dir()
                    && p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("claude-"))
            })
            .collect();
        dirs.sort();
        for p in dirs {
            let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            out.push(Location {
                name: format!("scratch:{name}"),
                root: p,
                kind: LocationKind::ScratchRoot,
            });
        }
    }
    for p in extra {
        if looks_like_claude_home(p) {
            out.push(Location {
                name: p.display().to_string(),
                root: p.clone(),
                kind: LocationKind::ClaudeHome,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn discovers_default_home_profiles_and_scratch() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        fs::create_dir_all(home.join(".claude/projects")).unwrap();
        fs::create_dir_all(home.join(".local/share/claude-profiles/personal/todos")).unwrap();
        fs::create_dir_all(home.join(".local/share/claude-profiles/notahome")).unwrap();
        let sys_tmp = tmp.path().join("tmp");
        fs::create_dir_all(sys_tmp.join("claude-1000")).unwrap();
        fs::create_dir_all(sys_tmp.join("unrelated")).unwrap();

        let locs = discover(&[], &home, &sys_tmp);
        let names: Vec<_> = locs.iter().map(|l| l.name.as_str()).collect();
        assert!(names.contains(&"~/.claude"));
        assert!(names.contains(&"profile:personal"));
        assert!(names.iter().any(|n| n.starts_with("scratch:")));
        assert!(!names.contains(&"profile:notahome"));
    }

    #[test]
    fn extra_paths_are_included_verbatim() {
        let tmp = tempfile::tempdir().unwrap();
        let extra = tmp.path().join("custom");
        std::fs::create_dir_all(extra.join("shell-snapshots")).unwrap();
        let locs = discover(&[extra.clone()], tmp.path(), tmp.path());
        assert!(locs.iter().any(|l| l.root == extra));
    }

    #[test]
    fn non_home_extra_path_is_skipped() {
        let tmp = tempfile::tempdir().unwrap();
        let extra = tmp.path().join("empty");
        std::fs::create_dir_all(&extra).unwrap();
        let locs = discover(&[extra], tmp.path(), tmp.path());
        assert!(locs.is_empty());
    }
}
