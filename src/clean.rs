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
/// live inside one of the roots (which are already canonical — see PINNED
/// CONTRACT: `roots` are pre-canonicalized by the caller, so we must NOT
/// re-canonicalize them here; doing so would let a swapped-symlink root
/// resolve together with the parent and pass `starts_with` vacuously). We
/// resolve the parent (not the item) so a symlink item is deleted as a link
/// without chasing its target. On success, returns the canonical target path
/// (`parent_canon.join(file_name)`) so callers check-and-use the same bytes.
fn guard(path: &Path, roots: &[PathBuf]) -> Result<PathBuf, String> {
    let parent = path.parent().ok_or("path has no parent")?;
    let parent = parent
        .canonicalize()
        .map_err(|e| format!("cannot resolve parent of {}: {e}", path.display()))?;
    let file_name = path
        .file_name()
        .ok_or_else(|| format!("path has no file name: {}", path.display()))?;
    for root in roots {
        if parent.starts_with(root) {
            return Ok(parent.join(file_name));
        }
    }
    Err(format!(
        "refusing: {} is outside all scanned locations",
        path.display()
    ))
}

fn remove(path: &Path, mode: Mode) -> Result<(), String> {
    // If the path exists and is itself a symlink, never let the trash
    // backend follow/copy its target: remove the link directly, regardless
    // of mode. If the path doesn't exist at all, fall through to the
    // mode-specific handling below so Trash mode still surfaces its
    // permanent-mode-hinted error from `trash::delete`.
    if let Ok(md) = std::fs::symlink_metadata(path)
        && md.file_type().is_symlink()
    {
        return std::fs::remove_file(path).map_err(|e| e.to_string());
    }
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
            let checked = guard(&it.path, roots).and_then(|target| {
                if dry_run {
                    Ok(())
                } else {
                    remove(&target, mode)
                }
            });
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
        let out = clean(
            &[item(f.clone())],
            &[tmp.path().to_path_buf()],
            Mode::Permanent,
            true,
        );
        assert!(f.exists());
        assert!(out[0].dry_run && out[0].error.is_none());
    }

    #[test]
    fn permanent_deletes_files_and_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("dir");
        std::fs::create_dir_all(d.join("nested")).unwrap();
        std::fs::write(d.join("nested/f"), "x").unwrap();
        let out = clean(
            &[item(d.clone())],
            &[tmp.path().to_path_buf()],
            Mode::Permanent,
            false,
        );
        assert!(!d.exists());
        assert!(out[0].error.is_none());
    }

    #[test]
    fn guard_rejects_paths_outside_roots() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let f = outside.path().join("victim");
        std::fs::write(&f, "x").unwrap();
        let out = clean(
            &[item(f.clone())],
            &[tmp.path().to_path_buf()],
            Mode::Permanent,
            false,
        );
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
        let out = clean(
            &[item(missing)],
            &[tmp.path().to_path_buf()],
            Mode::Trash,
            false,
        );
        let msg = out[0].error.as_deref().unwrap();
        assert!(msg.contains("--permanent"), "error missing hint: {msg}");
    }

    #[test]
    fn trash_deletes_real_file() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("victim");
        std::fs::write(&f, "x").unwrap();
        let out = clean(
            &[item(f.clone())],
            &[tmp.path().to_path_buf()],
            Mode::Trash,
            false,
        );
        // The dev/CI machine is expected to have a working XDG trash
        // backend; if this ever flakes in a sandbox without one, gate the
        // assertion behind a cfg/env check rather than deleting the test.
        assert!(
            out[0].error.is_none(),
            "trash delete failed: {:?}",
            out[0].error
        );
        assert!(!f.exists());
    }

    #[cfg(unix)]
    #[test]
    fn trash_of_symlink_leaves_target_dir_untouched() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let target_dir = tmp.path().join("target_dir");
        std::fs::create_dir_all(&target_dir).unwrap();
        std::fs::write(target_dir.join("keep"), "x").unwrap();

        let link = tmp.path().join("link");
        symlink(&target_dir, &link).unwrap();

        let out = clean(
            &[item(link.clone())],
            &[tmp.path().to_path_buf()],
            Mode::Trash,
            false,
        );
        assert!(
            out[0].error.is_none(),
            "trash of symlink failed: {:?}",
            out[0].error
        );

        assert!(!link.exists() && std::fs::symlink_metadata(&link).is_err());
        assert!(target_dir.exists());
        assert!(target_dir.join("keep").exists());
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
