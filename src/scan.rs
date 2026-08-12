use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use walkdir::WalkDir;

use crate::model::*;

const CACHE_DIRS: &[&str] = &[
    "plugins/cache",
    "cache",
    "logs",
    "debug",
    "file-history",
    "backups",
];
const PROTECT_AGE: Duration = Duration::from_secs(3600);

const HOME_MARKERS: &[&str] = &[
    "projects",
    "todos",
    "shell-snapshots",
    "plugins",
    "session-env",
];

pub fn looks_like_claude_home(p: &Path) -> bool {
    HOME_MARKERS.iter().any(|m| p.join(m).is_dir())
}

/// A directory that is not itself a symlink. Symlinked directories must never be
/// classified as directories: we neither descend into them nor size their targets.
fn is_real_dir(p: &Path) -> bool {
    p.symlink_metadata().map(|m| m.is_dir()).unwrap_or(false)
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
            .filter(|p| is_real_dir(p))
            .collect();
        dirs.sort();
        for p in dirs {
            if looks_like_claude_home(&p) {
                let name = p
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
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
                is_real_dir(p)
                    && p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("claude-"))
            })
            .collect();
        dirs.sort();
        for p in dirs {
            let name = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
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

/// Recursive size and newest mtime, never following symlinks.
pub fn dir_size_and_mtime(p: &Path) -> (u64, SystemTime) {
    // walkdir always traverses its root argument even with `follow_links(false)`,
    // so a symlinked root would be sized through its target. Handle links here.
    if let Ok(md) = std::fs::symlink_metadata(p)
        && md.file_type().is_symlink()
    {
        return (md.len(), md.modified().unwrap_or(SystemTime::UNIX_EPOCH));
    }
    let mut size = 0u64;
    let mut mtime = SystemTime::UNIX_EPOCH;
    for entry in WalkDir::new(p).follow_links(false).into_iter().flatten() {
        if let Ok(md) = entry.metadata() {
            if md.is_file() {
                size += md.len();
            }
            if let Ok(m) = md.modified()
                && m > mtime
            {
                mtime = m;
            }
        }
    }
    (size, mtime)
}

fn make_item(path: PathBuf, label: String, threshold: Duration, now: SystemTime) -> Item {
    let (size, mtime) = dir_size_and_mtime(&path);
    let age = now.duration_since(mtime).unwrap_or_default();
    let lock = {
        let mut os = path.clone().into_os_string();
        os.push(".lock");
        PathBuf::from(os).exists()
    };
    Item {
        path,
        label,
        size,
        mtime,
        stale: age > threshold,
        protected: age < PROTECT_AGE || lock,
    }
}

fn children(dir: &Path, warnings: &mut Vec<String>) -> Vec<PathBuf> {
    match std::fs::read_dir(dir) {
        Ok(entries) => {
            let mut v: Vec<_> = entries.flatten().map(|e| e.path()).collect();
            v.sort();
            v
        }
        Err(e) => {
            if dir.exists() {
                warnings.push(format!("unreadable {}: {e}", dir.display()));
            }
            Vec::new()
        }
    }
}

/// Claude Code encodes a project's source path as a slug with `/` replaced by
/// `-`, which is ambiguous when directory names themselves contain hyphens.
/// Filesystem-guided DFS: true if ANY decoding of the slug exists on disk.
pub fn slug_decodes_to_existing(slug: &str) -> bool {
    /// Existence/dir lookups are memoized: hyphen-heavy slugs revisit the same
    /// candidate paths across branches, which is what makes the naive DFS
    /// exponential in the number of hyphens.
    struct Memo {
        exists: HashMap<PathBuf, bool>,
        is_dir: HashMap<PathBuf, bool>,
        calls: HashMap<(PathBuf, String, usize), bool>,
    }
    impl Memo {
        fn exists(&mut self, p: &Path) -> bool {
            if let Some(v) = self.exists.get(p) {
                return *v;
            }
            let v = p.exists();
            self.exists.insert(p.to_path_buf(), v);
            v
        }
        fn is_dir(&mut self, p: &Path) -> bool {
            if let Some(v) = self.is_dir.get(p) {
                return *v;
            }
            let v = p.is_dir();
            self.is_dir.insert(p.to_path_buf(), v);
            v
        }
    }
    fn dfs(base: &Path, seg: String, rest: &[&str], memo: &mut Memo) -> bool {
        let key = (base.to_path_buf(), seg.clone(), rest.len());
        if let Some(v) = memo.calls.get(&key) {
            return *v;
        }
        let v = match rest.split_first() {
            None => memo.exists(&base.join(&seg)),
            Some((tok, more)) => {
                if dfs(base, format!("{seg}-{tok}"), more, memo) {
                    true
                } else {
                    let next = base.join(&seg);
                    memo.is_dir(&next) && dfs(&next, tok.to_string(), more, memo)
                }
            }
        };
        memo.calls.insert(key, v);
        v
    }
    let tokens: Vec<&str> = slug.trim_start_matches('-').split('-').collect();
    let mut memo =
        Memo { exists: HashMap::new(), is_dir: HashMap::new(), calls: HashMap::new() };
    match tokens.split_first() {
        Some((first, rest)) => dfs(Path::new("/"), (*first).to_string(), rest, &mut memo),
        None => false,
    }
}

fn scan_home(
    loc: &Location,
    threshold: Duration,
    now: SystemTime,
    warnings: &mut Vec<String>,
) -> Vec<Category> {
    let root = &loc.root;
    let mut cats = Vec::new();

    // Sessions + dead projects
    let mut sessions = Vec::new();
    let mut dead = Vec::new();
    for proj in children(&root.join("projects"), warnings) {
        if !is_real_dir(&proj) {
            continue;
        }
        let slug = proj
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if !slug_decodes_to_existing(&slug) {
            dead.push(make_item(proj.clone(), slug.clone(), threshold, now));
        }
        for f in children(&proj, warnings) {
            if f.extension().is_some_and(|e| e == "jsonl") {
                let name = f
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                sessions.push(make_item(
                    f.clone(),
                    format!("{slug}/{name}"),
                    threshold,
                    now,
                ));
            }
        }
    }
    cats.push(Category {
        kind: CategoryKind::Sessions,
        items: sessions,
    });
    cats.push(Category {
        kind: CategoryKind::DeadProjects,
        items: dead,
    });

    let simple = |dir: &str, kind: CategoryKind, warnings: &mut Vec<String>| Category {
        kind,
        items: children(&root.join(dir), warnings)
            .into_iter()
            .map(|p| {
                let label = p
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                make_item(p, label, threshold, now)
            })
            .collect(),
    };
    cats.push(simple(
        "shell-snapshots",
        CategoryKind::ShellSnapshots,
        warnings,
    ));
    cats.push(simple("todos", CategoryKind::Todos, warnings));

    let mut caches = Vec::new();
    for dir in CACHE_DIRS {
        for p in children(&root.join(dir), warnings) {
            let label = format!(
                "{dir}/{}",
                p.file_name().unwrap_or_default().to_string_lossy()
            );
            caches.push(make_item(p, label, threshold, now));
        }
    }
    cats.push(Category {
        kind: CategoryKind::CachesLogs,
        items: caches,
    });

    // Repos & worktrees: worktrees/* plus shallow .git-containing dirs
    let mut repos: Vec<Item> = children(&root.join("worktrees"), warnings)
        .into_iter()
        .map(|p| {
            let label = format!(
                "worktrees/{}",
                p.file_name().unwrap_or_default().to_string_lossy()
            );
            make_item(p, label, threshold, now)
        })
        .collect();
    let claimed: &[&str] = &[
        "projects",
        "todos",
        "shell-snapshots",
        "worktrees",
        "plugins",
        "cache",
        "logs",
        "debug",
        "file-history",
        "backups",
    ];
    for top in children(root, warnings) {
        let name = top
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if !is_real_dir(&top) || claimed.contains(&name.as_str()) {
            continue;
        }
        if top.join(".git").exists() {
            repos.push(make_item(top, name, threshold, now));
        } else {
            for sub in children(&top, warnings) {
                if is_real_dir(&sub) && sub.join(".git").exists() {
                    let l = format!(
                        "{name}/{}",
                        sub.file_name().unwrap_or_default().to_string_lossy()
                    );
                    repos.push(make_item(sub, l, threshold, now));
                }
            }
        }
    }
    cats.push(Category {
        kind: CategoryKind::ReposWorktrees,
        items: repos,
    });

    cats.retain(|c| !c.items.is_empty());
    cats
}

fn scan_scratch(
    loc: &Location,
    threshold: Duration,
    now: SystemTime,
    warnings: &mut Vec<String>,
) -> Vec<Category> {
    let items: Vec<Item> = children(&loc.root, warnings)
        .into_iter()
        .map(|p| {
            let label = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            make_item(p, label, threshold, now)
        })
        .collect();
    if items.is_empty() {
        Vec::new()
    } else {
        vec![Category {
            kind: CategoryKind::TempScratch,
            items,
        }]
    }
}

pub fn scan(locations: &[Location], threshold: Duration, now: SystemTime) -> ScanResult {
    let mut result = ScanResult::default();
    for loc in locations {
        let mut warnings = Vec::new();
        let categories = match loc.kind {
            LocationKind::ClaudeHome => scan_home(loc, threshold, now, &mut warnings),
            LocationKind::ScratchRoot => scan_scratch(loc, threshold, now, &mut warnings),
        };
        result.warnings.append(&mut warnings);
        result.locations.push(ScannedLocation {
            location: loc.clone(),
            categories,
        });
    }
    result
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
        let locs = discover(std::slice::from_ref(&extra), tmp.path(), tmp.path());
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

    fn touch(p: &Path, contents: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, contents).unwrap();
    }

    fn old_time(p: &Path, days: u64) {
        let t = SystemTime::now() - Duration::from_secs(days * 86400);
        let f = std::fs::OpenOptions::new().append(true).open(p).unwrap();
        f.set_times(std::fs::FileTimes::new().set_modified(t))
            .unwrap();
    }

    #[test]
    fn scans_categories_with_staleness_and_protection() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("home/.claude");
        touch(
            &root.join("projects/-nonexistent-path-xyzzy/old.jsonl"),
            "x",
        );
        old_time(&root.join("projects/-nonexistent-path-xyzzy/old.jsonl"), 40);
        touch(
            &root.join("projects/-nonexistent-path-xyzzy/fresh.jsonl"),
            "y",
        );
        touch(&root.join("shell-snapshots/snap1"), "s");
        touch(&root.join("todos/t1.json"), "t");
        touch(&root.join("plugins/cache/pluginA/f"), "c");
        touch(&root.join("worktrees/wt1/file"), "w");
        let loc = Location {
            name: "t".into(),
            root: root.clone(),
            kind: LocationKind::ClaudeHome,
        };
        let res = scan(&[loc], Duration::from_secs(30 * 86400), SystemTime::now());
        let cats = &res.locations[0].categories;
        let get = |k: CategoryKind| cats.iter().find(|c| c.kind == k).unwrap();

        let sessions = get(CategoryKind::Sessions);
        assert_eq!(sessions.items.len(), 2);
        let old = sessions
            .items
            .iter()
            .find(|i| i.label.contains("old"))
            .unwrap();
        assert!(old.stale && !old.protected);
        let fresh = sessions
            .items
            .iter()
            .find(|i| i.label.contains("fresh"))
            .unwrap();
        assert!(!fresh.stale && fresh.protected);

        assert_eq!(get(CategoryKind::ShellSnapshots).items.len(), 1);
        assert_eq!(get(CategoryKind::Todos).items.len(), 1);
        assert_eq!(get(CategoryKind::CachesLogs).items.len(), 1);
        assert_eq!(get(CategoryKind::ReposWorktrees).items.len(), 1);
        assert_eq!(get(CategoryKind::DeadProjects).items.len(), 1);
    }

    #[test]
    fn scratch_root_scans_children_as_temp_items() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude-1000");
        touch(&root.join("sess-a/scratchpad/notes.md"), "n");
        touch(&root.join("loose.tmp"), "l");
        let loc = Location {
            name: "s".into(),
            root,
            kind: LocationKind::ScratchRoot,
        };
        let res = scan(&[loc], Duration::from_secs(86400), SystemTime::now());
        let cat = &res.locations[0].categories;
        assert_eq!(cat.len(), 1);
        assert_eq!(cat[0].kind, CategoryKind::TempScratch);
        assert_eq!(cat[0].items.len(), 2);
    }

    #[test]
    fn slug_decoding_handles_hyphenated_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("my-proj");
        std::fs::create_dir_all(&real).unwrap();
        let slug = real.display().to_string().replace('/', "-");
        assert!(slug_decodes_to_existing(&slug));
        assert!(!slug_decodes_to_existing("-definitely-not-a-real-path-qqq"));
    }

    #[test]
    fn lockfile_marks_item_protected() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join(".claude");
        touch(&root.join("todos/t1.json"), "t");
        old_time(&root.join("todos/t1.json"), 90);
        touch(&root.join("todos/t1.json.lock"), "");
        let loc = Location {
            name: "t".into(),
            root,
            kind: LocationKind::ClaudeHome,
        };
        let res = scan(&[loc], Duration::from_secs(30 * 86400), SystemTime::now());
        let todos = res.locations[0]
            .categories
            .iter()
            .find(|c| c.kind == CategoryKind::Todos)
            .unwrap();
        let item = todos
            .items
            .iter()
            .find(|i| i.label.contains("t1.json"))
            .unwrap();
        assert!(item.protected);
    }

    #[test]
    fn lockfile_protects_directory_items() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join(".claude");
        touch(&root.join("worktrees/wt1/file"), "w");
        old_time(&root.join("worktrees/wt1/file"), 90);
        touch(&root.join("worktrees/wt1.lock"), "");
        let loc = Location {
            name: "t".into(),
            root,
            kind: LocationKind::ClaudeHome,
        };
        let res = scan(&[loc], Duration::from_secs(30 * 86400), SystemTime::now());
        let repos = res.locations[0]
            .categories
            .iter()
            .find(|c| c.kind == CategoryKind::ReposWorktrees)
            .unwrap();
        let item = repos
            .items
            .iter()
            .find(|i| i.label.ends_with("wt1"))
            .unwrap();
        assert!(item.protected);
    }

    #[test]
    fn deep_hyphenated_bogus_slug_terminates() {
        let slug: String = (0..40).map(|i| format!("-nope{i}")).collect();
        assert!(!slug_decodes_to_existing(&slug));
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_dir_is_not_sized_or_descended() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside");
        touch(&outside.join("big"), &"x".repeat(50_000));
        let root = tmp.path().join(".claude");
        touch(&root.join("todos/t1.json"), "t");
        std::fs::create_dir_all(root.join("worktrees")).unwrap();
        symlink(&outside, root.join("worktrees/linked")).unwrap();
        let link_len = std::fs::symlink_metadata(root.join("worktrees/linked"))
            .unwrap()
            .len();

        let loc = Location {
            name: "t".into(),
            root,
            kind: LocationKind::ClaudeHome,
        };
        let res = scan(&[loc], Duration::from_secs(30 * 86400), SystemTime::now());
        let repos = res.locations[0]
            .categories
            .iter()
            .find(|c| c.kind == CategoryKind::ReposWorktrees)
            .unwrap();
        let item = repos
            .items
            .iter()
            .find(|i| i.label.ends_with("linked"))
            .unwrap();
        assert_eq!(item.size, link_len);
        assert!(item.size < 1000);
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_dir_produces_warning_and_scan_continues() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join(".claude");
        touch(&root.join("todos/t1.json"), "t");
        let blocked = root.join("shell-snapshots");
        touch(&blocked.join("snap1"), "s");
        std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o000)).unwrap();

        let loc = Location {
            name: "t".into(),
            root,
            kind: LocationKind::ClaudeHome,
        };
        let res = scan(&[loc], Duration::from_secs(30 * 86400), SystemTime::now());
        // Restore before any assertion can panic, so tempdir cleanup succeeds.
        std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert!(!res.warnings.is_empty());
        assert!(res.warnings.iter().any(|w| w.contains("shell-snapshots")));
        let cats = &res.locations[0].categories;
        assert!(cats.iter().any(|c| c.kind == CategoryKind::Todos));
    }
}
