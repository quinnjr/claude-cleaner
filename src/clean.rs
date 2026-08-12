use std::path::{Path, PathBuf};

use crate::model::Item;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Trash,
    Permanent,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CleanOutcome {
    pub path: PathBuf,
    pub label: String,
    pub bytes: u64,
    pub error: Option<String>,
    pub dry_run: bool,
}

/// The containment guard: the item's parent directory, fully resolved, must
/// live inside one of the resolved roots. We resolve the parent (not the item)
/// so a symlink item is deleted as a link without chasing its target.
fn guard(path: &Path, roots: &[PathBuf]) -> Result<(), String> {
    let parent = path.parent().ok_or("path has no parent")?;
    let parent = parent
        .canonicalize()
        .map_err(|e| format!("cannot resolve parent of {}: {e}", path.display()))?;
    for root in roots {
        if let Ok(root) = root.canonicalize()
            && parent.starts_with(&root)
        {
            return Ok(());
        }
    }
    Err(format!("refusing: {} is outside all scanned locations", path.display()))
}

fn remove(path: &Path, mode: Mode) -> Result<(), String> {
    match mode {
        Mode::Trash => trash::delete(path).map_err(|e| format!("{e} (trash unavailable? retry with --permanent, or press 'p' in the confirm dialog)")),
        Mode::Permanent => {
            let md = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
            if md.is_dir() {
                std::fs::remove_dir_all(path).map_err(|e| e.to_string())
            } else {
                std::fs::remove_file(path).map_err(|e| e.to_string())
            }
        }
    }
}

pub fn clean(items: &[Item], roots: &[PathBuf], mode: Mode, dry_run: bool) -> Vec<CleanOutcome> {
    items
        .iter()
        .map(|it| {
            let checked = guard(&it.path, roots)
                .and_then(|()| if dry_run { Ok(()) } else { remove(&it.path, mode) });
            CleanOutcome {
                path: it.path.clone(),
                label: it.label.clone(),
                bytes: it.size,
                error: checked.err(),
                dry_run,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Item;
    use std::time::SystemTime;

    fn item(path: std::path::PathBuf) -> Item {
        Item {
            label: path.display().to_string(),
            size: 1,
            mtime: SystemTime::now(),
            stale: true,
            protected: false,
            path,
        }
    }

    #[test]
    fn dry_run_touches_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("victim");
        std::fs::write(&f, "x").unwrap();
        let out = clean(&[item(f.clone())], &[tmp.path().to_path_buf()], Mode::Permanent, true);
        assert!(f.exists());
        assert!(out[0].dry_run && out[0].error.is_none());
    }

    #[test]
    fn permanent_deletes_files_and_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("dir");
        std::fs::create_dir_all(d.join("nested")).unwrap();
        std::fs::write(d.join("nested/f"), "x").unwrap();
        let out = clean(&[item(d.clone())], &[tmp.path().to_path_buf()], Mode::Permanent, false);
        assert!(!d.exists());
        assert!(out[0].error.is_none());
    }

    #[test]
    fn guard_rejects_paths_outside_roots() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let f = outside.path().join("victim");
        std::fs::write(&f, "x").unwrap();
        let out = clean(&[item(f.clone())], &[tmp.path().to_path_buf()], Mode::Permanent, false);
        assert!(f.exists());
        assert!(out[0].error.as_deref().unwrap().contains("outside"));
    }

    #[test]
    fn guard_rejects_root_itself() {
        let tmp = tempfile::tempdir().unwrap();
        let out = clean(
            &[item(tmp.path().to_path_buf())],
            &[tmp.path().to_path_buf()],
            Mode::Permanent,
            false,
        );
        assert!(tmp.path().exists());
        assert!(out[0].error.is_some());
    }

    #[test]
    fn trash_error_carries_permanent_mode_hint() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("missing");
        let out = clean(&[item(missing)], &[tmp.path().to_path_buf()], Mode::Trash, false);
        let msg = out[0].error.as_deref().unwrap();
        assert!(msg.contains("--permanent"), "error missing hint: {msg}");
    }

    #[test]
    fn batch_continues_after_error() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("missing");
        let real = tmp.path().join("real");
        std::fs::write(&real, "x").unwrap();
        let out = clean(
            &[item(missing), item(real.clone())],
            &[tmp.path().to_path_buf()],
            Mode::Permanent,
            false,
        );
        assert!(out[0].error.is_some());
        assert!(out[1].error.is_none());
        assert!(!real.exists());
    }
}
