# claude-cleaner Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Interactive ntui TUI + headless CLI for inspecting Claude Code home directories and trashing stale artifacts.

**Architecture:** Scan-then-browse. Pure `scan` module discovers Claude homes and builds `Location → Category → Item`; pure `clean` module trashes/deletes with a root-containment guard and dry-run; `tui` renders the model with ntui and mutates only through `clean`. Headless `--clean` reuses scan+clean directly.

**Tech Stack:** Rust edition 2024, ntui 0.3, trash, clap (derive), serde+toml, walkdir, dirs, tokio (current_thread), tempfile (dev).

## Global Constraints

- Spec: `docs/superpowers/specs/2026-08-12-claude-cleaner-design.md` — all behavior defined there.
- Never follow symlinks when sizing or walking.
- Deletion guard: refuse any path not strictly inside a discovered location root.
- Protected items (mtime < 1 hour, or `<path>.lock` exists): never markable, never auto-cleaned.
- Trash is the default deletion mode; permanent requires `--permanent` or explicit dialog choice.
- Dry-run (`--dry-run` / `t` key) must touch nothing on disk.
- Default staleness threshold: 30 days.
- Commit after every task with a conventional-commit message.

---

### Task 1: Data model and location discovery

**Files:**
- Modify: `Cargo.toml`
- Create: `src/model.rs`, `src/scan.rs`
- Modify: `src/main.rs` (declare modules)
- Test: inline `#[cfg(test)]` in `src/scan.rs`

**Interfaces:**
- Produces: `model::{CategoryKind, Item, Category, LocationKind, Location, ScannedLocation, ScanResult}`; `scan::discover(extra: &[PathBuf], home: &Path, tmp: &Path) -> Vec<Location>`; `scan::looks_like_claude_home(p: &Path) -> bool`.

- [ ] **Step 1: Add dependencies to Cargo.toml**

```toml
[package]
name = "claude-cleaner"
version = "0.1.0"
edition = "2024"

[dependencies]
ntui = "0.3"
tokio = { version = "1", features = ["rt", "macros", "time"] }
trash = "5"
clap = { version = "4", features = ["derive"] }
serde = { version = "1", features = ["derive"] }
toml = "0.8"
walkdir = "2"
dirs = "6"

[dev-dependencies]
tempfile = "3"
```

- [ ] **Step 2: Write `src/model.rs`**

```rust
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CategoryKind {
    Sessions,
    ShellSnapshots,
    Todos,
    CachesLogs,
    DeadProjects,
    ReposWorktrees,
    TempScratch,
}

impl CategoryKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sessions => "Sessions",
            Self::ShellSnapshots => "Shell snapshots",
            Self::Todos => "Todos",
            Self::CachesLogs => "Caches & logs",
            Self::DeadProjects => "Dead projects",
            Self::ReposWorktrees => "Repos & worktrees",
            Self::TempScratch => "Temp & scratchpad",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Item {
    pub path: PathBuf,
    pub label: String,
    pub size: u64,
    pub mtime: SystemTime,
    pub stale: bool,
    pub protected: bool,
}

#[derive(Debug, Clone)]
pub struct Category {
    pub kind: CategoryKind,
    pub items: Vec<Item>,
}

impl Category {
    pub fn size(&self) -> u64 {
        self.items.iter().map(|i| i.size).sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationKind {
    ClaudeHome,
    ScratchRoot,
}

#[derive(Debug, Clone)]
pub struct Location {
    pub name: String,
    pub root: PathBuf,
    pub kind: LocationKind,
}

#[derive(Debug, Clone)]
pub struct ScannedLocation {
    pub location: Location,
    pub categories: Vec<Category>,
}

impl ScannedLocation {
    pub fn size(&self) -> u64 {
        self.categories.iter().map(|c| c.size()).sum()
    }
}

#[derive(Debug, Clone, Default)]
pub struct ScanResult {
    pub locations: Vec<ScannedLocation>,
    pub warnings: Vec<String>,
}
```

- [ ] **Step 3: Write failing discovery tests in `src/scan.rs`**

```rust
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
```

- [ ] **Step 4: Run `cargo test` — expect compile failure (discover undefined)**

- [ ] **Step 5: Implement discovery in `src/scan.rs`**

```rust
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
        out.push(Location { name: "~/.claude".into(), root: default, kind: LocationKind::ClaudeHome });
    }
    let profiles = home.join(".local/share/claude-profiles");
    if let Ok(entries) = std::fs::read_dir(&profiles) {
        let mut dirs: Vec<_> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for p in dirs {
            if looks_like_claude_home(&p) {
                let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                out.push(Location { name: format!("profile:{name}"), root: p, kind: LocationKind::ClaudeHome });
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
            out.push(Location { name: format!("scratch:{name}"), root: p, kind: LocationKind::ScratchRoot });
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
```

`src/main.rs` gains `mod model; mod scan;`.

- [ ] **Step 6: `cargo test` — all pass**
- [ ] **Step 7: Commit** `feat: data model and Claude home discovery`

---

### Task 2: Scanner

**Files:**
- Modify: `src/scan.rs`
- Test: same file

**Interfaces:**
- Consumes: Task 1 model + discover.
- Produces: `scan::scan(locations: &[Location], threshold: Duration, now: SystemTime) -> ScanResult`; helper `scan::slug_decodes_to_existing(slug: &str) -> bool`; `scan::dir_size_and_mtime(p: &Path) -> (u64, SystemTime)`.

- [ ] **Step 1: Write failing tests**

```rust
// in #[cfg(test)] mod tests

fn touch(p: &Path, contents: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, contents).unwrap();
}

fn old_time(p: &Path, days: u64) {
    // backdate mtime using filetime-free approach: set via `std::fs::File::set_times`
    let t = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86400);
    let f = std::fs::OpenOptions::new().append(true).open(p).unwrap();
    f.set_times(std::fs::FileTimes::new().set_modified(t)).unwrap();
}

#[test]
fn scans_categories_with_staleness_and_protection() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("home/.claude");
    // sessions: one stale, one fresh(protected: <1h)
    touch(&root.join("projects/-nonexistent-path-xyzzy/old.jsonl"), "x");
    old_time(&root.join("projects/-nonexistent-path-xyzzy/old.jsonl"), 40);
    touch(&root.join("projects/-nonexistent-path-xyzzy/fresh.jsonl"), "y");
    touch(&root.join("shell-snapshots/snap1"), "s");
    touch(&root.join("todos/t1.json"), "t");
    touch(&root.join("plugins/cache/pluginA/f"), "c");
    touch(&root.join("worktrees/wt1/file"), "w");
    let loc = Location { name: "t".into(), root: root.clone(), kind: LocationKind::ClaudeHome };
    let res = scan(&[loc], std::time::Duration::from_secs(30 * 86400), std::time::SystemTime::now());
    let cats = &res.locations[0].categories;
    let get = |k: CategoryKind| cats.iter().find(|c| c.kind == k).unwrap();

    let sessions = get(CategoryKind::Sessions);
    assert_eq!(sessions.items.len(), 2);
    let old = sessions.items.iter().find(|i| i.label.contains("old")).unwrap();
    assert!(old.stale && !old.protected);
    let fresh = sessions.items.iter().find(|i| i.label.contains("fresh")).unwrap();
    assert!(!fresh.stale && fresh.protected);

    assert_eq!(get(CategoryKind::ShellSnapshots).items.len(), 1);
    assert_eq!(get(CategoryKind::Todos).items.len(), 1);
    assert_eq!(get(CategoryKind::CachesLogs).items.len(), 1);
    assert_eq!(get(CategoryKind::ReposWorktrees).items.len(), 1);
    // dead project: slug "-nonexistent-path-xyzzy" decodes to /nonexistent/... which doesn't exist
    assert_eq!(get(CategoryKind::DeadProjects).items.len(), 1);
}

#[test]
fn scratch_root_scans_children_as_temp_items() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("claude-1000");
    touch(&root.join("sess-a/scratchpad/notes.md"), "n");
    touch(&root.join("loose.tmp"), "l");
    let loc = Location { name: "s".into(), root, kind: LocationKind::ScratchRoot };
    let res = scan(&[loc], std::time::Duration::from_secs(86400), std::time::SystemTime::now());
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
    let loc = Location { name: "t".into(), root, kind: LocationKind::ClaudeHome };
    let res = scan(&[loc], std::time::Duration::from_secs(30 * 86400), std::time::SystemTime::now());
    let todos = res.locations[0].categories.iter().find(|c| c.kind == CategoryKind::Todos).unwrap();
    let item = todos.items.iter().find(|i| i.label.contains("t1.json")).unwrap();
    assert!(item.protected);
}
```

- [ ] **Step 2: `cargo test` — fails (scan undefined)**

- [ ] **Step 3: Implement scanner in `src/scan.rs`**

```rust
use std::time::{Duration, SystemTime};
use walkdir::WalkDir;

const CACHE_DIRS: &[&str] = &["plugins/cache", "cache", "logs", "debug", "file-history", "backups"];
const PROTECT_AGE: Duration = Duration::from_secs(3600);

/// Recursive size and newest mtime, never following symlinks.
pub fn dir_size_and_mtime(p: &Path) -> (u64, SystemTime) {
    let mut size = 0u64;
    let mut mtime = SystemTime::UNIX_EPOCH;
    for entry in WalkDir::new(p).follow_links(false).into_iter().flatten() {
        if let Ok(md) = entry.metadata() {
            if md.is_file() {
                size += md.len();
            }
            if let Ok(m) = md.modified() {
                if m > mtime {
                    mtime = m;
                }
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
    Item { path, label, size, mtime, stale: age > threshold, protected: age < PROTECT_AGE || lock }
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

pub fn slug_decodes_to_existing(slug: &str) -> bool {
    fn dfs(base: &Path, seg: String, rest: &[&str]) -> bool {
        match rest.split_first() {
            None => base.join(&seg).exists(),
            Some((tok, more)) => {
                if dfs(base, format!("{seg}-{tok}"), more) {
                    return true;
                }
                let next = base.join(&seg);
                next.is_dir() && dfs(&next, tok.to_string(), more)
            }
        }
    }
    let tokens: Vec<&str> = slug.trim_start_matches('-').split('-').collect();
    match tokens.split_first() {
        Some((first, rest)) => dfs(Path::new("/"), (*first).to_string(), rest),
        None => false,
    }
}

fn scan_home(loc: &Location, threshold: Duration, now: SystemTime, warnings: &mut Vec<String>) -> Vec<Category> {
    let root = &loc.root;
    let mut cats = Vec::new();

    // Sessions + dead projects
    let mut sessions = Vec::new();
    let mut dead = Vec::new();
    for proj in children(&root.join("projects"), warnings) {
        if !proj.is_dir() {
            continue;
        }
        let slug = proj.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if !slug_decodes_to_existing(&slug) {
            dead.push(make_item(proj.clone(), slug.clone(), threshold, now));
        }
        for f in children(&proj, warnings) {
            if f.extension().is_some_and(|e| e == "jsonl") {
                let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
                sessions.push(make_item(f.clone(), format!("{slug}/{name}"), threshold, now));
            }
        }
    }
    cats.push(Category { kind: CategoryKind::Sessions, items: sessions });
    cats.push(Category { kind: CategoryKind::DeadProjects, items: dead });

    let simple = |dir: &str, kind: CategoryKind, warnings: &mut Vec<String>| Category {
        kind,
        items: children(&root.join(dir), warnings)
            .into_iter()
            .map(|p| {
                let label = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                make_item(p, label, threshold, now)
            })
            .collect(),
    };
    cats.push(simple("shell-snapshots", CategoryKind::ShellSnapshots, warnings));
    cats.push(simple("todos", CategoryKind::Todos, warnings));

    let mut caches = Vec::new();
    for dir in CACHE_DIRS {
        for p in children(&root.join(dir), warnings) {
            let label = format!("{dir}/{}", p.file_name().unwrap_or_default().to_string_lossy());
            caches.push(make_item(p, label, threshold, now));
        }
    }
    cats.push(Category { kind: CategoryKind::CachesLogs, items: caches });

    // Repos & worktrees: worktrees/* plus shallow .git-containing dirs
    let mut repos: Vec<Item> = children(&root.join("worktrees"), warnings)
        .into_iter()
        .map(|p| {
            let label = format!("worktrees/{}", p.file_name().unwrap_or_default().to_string_lossy());
            make_item(p, label, threshold, now)
        })
        .collect();
    let claimed: &[&str] = &["projects", "todos", "shell-snapshots", "worktrees", "plugins",
                             "cache", "logs", "debug", "file-history", "backups"];
    for top in children(root, warnings) {
        let name = top.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if !top.is_dir() || claimed.contains(&name.as_str()) {
            continue;
        }
        if top.join(".git").exists() {
            repos.push(make_item(top, name, threshold, now));
        } else {
            for sub in children(&top, warnings) {
                if sub.is_dir() && sub.join(".git").exists() {
                    let l = format!("{name}/{}", sub.file_name().unwrap_or_default().to_string_lossy());
                    repos.push(make_item(sub, l, threshold, now));
                }
            }
        }
    }
    cats.push(Category { kind: CategoryKind::ReposWorktrees, items: repos });

    cats.retain(|c| !c.items.is_empty());
    cats
}

fn scan_scratch(loc: &Location, threshold: Duration, now: SystemTime, warnings: &mut Vec<String>) -> Vec<Category> {
    let items: Vec<Item> = children(&loc.root, warnings)
        .into_iter()
        .map(|p| {
            let label = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            make_item(p, label, threshold, now)
        })
        .collect();
    if items.is_empty() {
        Vec::new()
    } else {
        vec![Category { kind: CategoryKind::TempScratch, items }]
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
        result.locations.push(ScannedLocation { location: loc.clone(), categories });
    }
    result
}
```

- [ ] **Step 4: `cargo test` — all pass**
- [ ] **Step 5: Commit** `feat: category scanner with staleness and protection`

---

### Task 3: Cleaner

**Files:**
- Create: `src/clean.rs`
- Modify: `src/main.rs` (`mod clean;`)
- Test: inline

**Interfaces:**
- Consumes: `model::Item`.
- Produces: `clean::{Mode, CleanOutcome, clean}`:
  - `pub enum Mode { Trash, Permanent }`
  - `pub struct CleanOutcome { pub path: PathBuf, pub label: String, pub bytes: u64, pub error: Option<String>, pub dry_run: bool }`
  - `pub fn clean(items: &[Item], roots: &[PathBuf], mode: Mode, dry_run: bool) -> Vec<CleanOutcome>`

- [ ] **Step 1: Write failing tests**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Item;
    use std::time::SystemTime;

    fn item(path: std::path::PathBuf) -> Item {
        Item { label: path.display().to_string(), size: 1, mtime: SystemTime::now(),
               stale: true, protected: false, path }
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
        let out = clean(&[item(tmp.path().to_path_buf())], &[tmp.path().to_path_buf()], Mode::Permanent, false);
        assert!(tmp.path().exists());
        assert!(out[0].error.is_some());
    }

    #[test]
    fn batch_continues_after_error() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("missing");
        let real = tmp.path().join("real");
        std::fs::write(&real, "x").unwrap();
        let out = clean(&[item(missing), item(real.clone())], &[tmp.path().to_path_buf()], Mode::Permanent, false);
        assert!(out[0].error.is_some());
        assert!(out[1].error.is_none());
        assert!(!real.exists());
    }
}
```

- [ ] **Step 2: `cargo test` — fails**

- [ ] **Step 3: Implement `src/clean.rs`**

```rust
use std::path::{Path, PathBuf};

use crate::model::Item;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Trash,
    Permanent,
}

#[derive(Debug, Clone)]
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
        .map_err(|e| format!("cannot resolve parent: {e}"))?;
    for root in roots {
        if let Ok(root) = root.canonicalize() {
            if parent.starts_with(&root) {
                return Ok(());
            }
        }
    }
    Err(format!("refusing: {} is outside all scanned locations", path.display()))
}

fn remove(path: &Path, mode: Mode) -> Result<(), String> {
    match mode {
        Mode::Trash => trash::delete(path).map_err(|e| e.to_string()),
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
            let checked = guard(&it.path, roots).and_then(|()| {
                if dry_run { Ok(()) } else { remove(&it.path, mode) }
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
```

Note: `guard_rejects_root_itself` passes because the root's *parent* is outside all roots — `parent.starts_with(root)` fails. Verify in Step 4; if canonicalized tempdir equality makes it flaky on macOS `/private` prefixes, this project is Linux-only per spec.

- [ ] **Step 4: `cargo test` — all pass**
- [ ] **Step 5: Commit** `feat: trash/permanent cleaner with containment guard and dry-run`

---

### Task 4: Config, CLI, headless mode

**Files:**
- Create: `src/config.rs`
- Modify: `src/main.rs`
- Test: inline in `src/config.rs`

**Interfaces:**
- Produces: `config::Config { older_than_days: u64, extra_paths: Vec<PathBuf> }`, `config::Config::load(path: Option<&Path>) -> Config` (missing file → defaults); `Cli` clap struct in main; `run_headless(cli: &Cli) -> i32`.

- [ ] **Step 1: Failing config tests**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gives_defaults() {
        let c = Config::load(Some(std::path::Path::new("/nonexistent/nope.toml")));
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
        assert_eq!(c.extra_paths, vec![std::path::PathBuf::from("/a/b")]);
    }
}
```

- [ ] **Step 2: Implement `src/config.rs`**

```rust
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
        Self { older_than_days: 30, extra_paths: Vec::new() }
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
```

- [ ] **Step 3: Wire CLI + headless in `src/main.rs`**

```rust
mod clean;
mod config;
mod model;
mod scan;
mod tui; // added in Task 6; omit until then

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use clap::Parser;

/// Inspect Claude Code home directories and clean up stale artifacts.
#[derive(Parser, Debug)]
#[command(version, about)]
struct Cli {
    /// Headless: clean all stale, unprotected items and exit (no TUI).
    #[arg(long)]
    clean: bool,
    /// Report what would be cleaned without touching anything.
    #[arg(long)]
    dry_run: bool,
    /// Staleness threshold in days (overrides config).
    #[arg(long)]
    older_than: Option<u64>,
    /// Delete permanently instead of moving to trash.
    #[arg(long)]
    permanent: bool,
    /// Additional Claude home directories to scan (repeatable).
    #[arg(long = "path")]
    paths: Vec<PathBuf>,
}

fn setup(cli: &Cli) -> (Vec<model::Location>, Duration) {
    let cfg = config::Config::load(None);
    let days = cli.older_than.unwrap_or(cfg.older_than_days);
    let mut extra = cfg.extra_paths;
    extra.extend(cli.paths.clone());
    let home = dirs::home_dir().unwrap_or_default();
    let locations = scan::discover(&extra, &home, std::path::Path::new("/tmp"));
    (locations, Duration::from_secs(days * 86400))
}

fn human(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 { format!("{bytes} B") } else { format!("{v:.1} {UNITS[u]}") }
}

fn run_headless(cli: &Cli) -> i32 {
    let (locations, threshold) = setup(cli);
    let result = scan::scan(&locations, threshold, SystemTime::now());
    for w in &result.warnings {
        eprintln!("warning: {w}");
    }
    let roots: Vec<PathBuf> = locations.iter().map(|l| l.root.clone()).collect();
    let mode = if cli.permanent { clean::Mode::Permanent } else { clean::Mode::Trash };
    let mut failures = 0usize;
    let verb = if cli.dry_run { "would clean" } else { "cleaned" };
    let mut total = 0u64;
    for sl in &result.locations {
        for cat in &sl.categories {
            let stale: Vec<model::Item> = cat
                .items
                .iter()
                .filter(|i| i.stale && !i.protected)
                .cloned()
                .collect();
            if stale.is_empty() {
                continue;
            }
            let outcomes = clean::clean(&stale, &roots, mode, cli.dry_run);
            let bytes: u64 = outcomes.iter().filter(|o| o.error.is_none()).map(|o| o.bytes).sum();
            total += bytes;
            let errs: Vec<_> = outcomes.iter().filter_map(|o| o.error.as_deref()).collect();
            failures += errs.len();
            println!(
                "{} [{}] {}: {} items, {}",
                sl.location.name,
                cat.kind.label(),
                verb,
                outcomes.len() - errs.len(),
                human(bytes)
            );
            for e in errs {
                eprintln!("error: {e}");
            }
        }
    }
    println!("total {verb}: {}", human(total));
    if failures > 0 { 1 } else { 0 }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), ntui::Error> {
    let cli = Cli::parse();
    if cli.clean {
        std::process::exit(run_headless(&cli));
    }
    tui::run(&cli).await // Task 6; until then: unimplemented stub printing a message
}
```

Until Task 6, `main` ends with `println!("TUI not yet implemented"); Ok(())` in place of `tui::run` and no `mod tui;`.

- [ ] **Step 4: `cargo test` + `cargo run -- --clean --dry-run` (verify sane output on the real machine, nothing deleted)**
- [ ] **Step 5: Commit** `feat: config, CLI, headless clean mode`

---

### Task 5: TUI state model (pure)

**Files:**
- Create: `src/tui/mod.rs` (just `pub mod state;` for now), `src/tui/state.rs`
- Modify: `src/main.rs` (`mod tui;`)
- Test: inline in `state.rs`

**Interfaces:**
- Consumes: `model::*`, `clean::CleanOutcome`.
- Produces:

```rust
pub enum Pane { Tree, Items }
pub enum Dialog { Confirm, Results(Vec<CleanOutcome>) }
pub struct TreeNode { pub loc: usize, pub cat: Option<usize>, pub label: String, pub size: u64 }
pub struct UiState {
    pub scan: ScanResult, pub tree_ix: usize, pub item_ix: usize,
    pub pane: Pane, pub marked: HashSet<PathBuf>, pub dry_run: bool, pub dialog: Option<Dialog>,
}
impl UiState {
    pub fn new(scan: ScanResult, dry_run: bool) -> Self;
    pub fn tree_nodes(&self) -> Vec<TreeNode>;          // loc rows + cat rows, in order
    pub fn current_items(&self) -> &[Item];              // items of selected cat node ([] on loc rows)
    pub fn move_tree(&mut self, delta: i64);             // clamps, resets item_ix, prunes marks? no
    pub fn move_item(&mut self, delta: i64);
    pub fn toggle_mark(&mut self);                       // no-op on protected
    pub fn mark_all_stale(&mut self);                    // current view only
    pub fn marked_items(&self) -> Vec<Item>;             // across all categories
    pub fn marked_bytes(&self) -> u64;
    pub fn apply_outcomes(&mut self, outcomes: &[CleanOutcome]); // drop succeeded (non-dry-run) items from scan + marks
}
```

- [ ] **Step 1: Failing tests** (build a small `ScanResult` fixture in-memory; no filesystem)

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use std::path::PathBuf;
    use std::time::SystemTime;

    fn fixture() -> ScanResult {
        let mk = |name: &str, stale: bool, protected: bool| Item {
            path: PathBuf::from(format!("/x/{name}")), label: name.into(), size: 10,
            mtime: SystemTime::now(), stale, protected,
        };
        ScanResult {
            locations: vec![ScannedLocation {
                location: Location { name: "L".into(), root: "/x".into(), kind: LocationKind::ClaudeHome },
                categories: vec![
                    Category { kind: CategoryKind::Sessions,
                               items: vec![mk("a", true, false), mk("b", false, false), mk("c", true, true)] },
                    Category { kind: CategoryKind::Todos, items: vec![mk("d", true, false)] },
                ],
            }],
            warnings: vec![],
        }
    }

    #[test]
    fn tree_has_location_and_category_rows() {
        let s = UiState::new(fixture(), false);
        let nodes = s.tree_nodes();
        assert_eq!(nodes.len(), 3); // L, Sessions, Todos
        assert!(nodes[0].cat.is_none());
        assert_eq!(nodes[0].size, 40);
    }

    #[test]
    fn navigation_clamps_and_selects_items() {
        let mut s = UiState::new(fixture(), false);
        s.move_tree(1); // Sessions
        assert_eq!(s.current_items().len(), 3);
        s.move_tree(-10);
        assert_eq!(s.tree_ix, 0);
        assert!(s.current_items().is_empty()); // location row
        s.move_tree(100);
        assert_eq!(s.tree_ix, 2);
    }

    #[test]
    fn marking_skips_protected_and_mark_all_stale() {
        let mut s = UiState::new(fixture(), false);
        s.move_tree(1);
        s.move_item(2); // item "c" (protected)
        s.toggle_mark();
        assert!(s.marked.is_empty());
        s.mark_all_stale(); // only "a" (stale+unprotected) in view
        assert_eq!(s.marked_items().len(), 1);
        assert_eq!(s.marked_bytes(), 10);
    }

    #[test]
    fn apply_outcomes_removes_cleaned_items() {
        let mut s = UiState::new(fixture(), false);
        s.move_tree(1);
        s.mark_all_stale();
        let outcomes = vec![crate::clean::CleanOutcome {
            path: "/x/a".into(), label: "a".into(), bytes: 10, error: None, dry_run: false,
        }];
        s.apply_outcomes(&outcomes);
        assert_eq!(s.current_items().len(), 2);
        assert!(s.marked.is_empty());
    }

    #[test]
    fn dry_run_outcomes_keep_items() {
        let mut s = UiState::new(fixture(), false);
        let outcomes = vec![crate::clean::CleanOutcome {
            path: "/x/a".into(), label: "a".into(), bytes: 10, error: None, dry_run: true,
        }];
        s.apply_outcomes(&outcomes);
        s.move_tree(1);
        assert_eq!(s.current_items().len(), 3);
    }
}
```

- [ ] **Step 2: Implement `state.rs`** — straightforward realization of the interface above; `move_*` clamp with `saturating` arithmetic on a signed temp; `apply_outcomes` removes items whose outcome has `error.is_none() && !dry_run`, drops now-empty categories, clamps indices, and removes those paths from `marked`.

```rust
use std::collections::HashSet;
use std::path::PathBuf;

use crate::clean::CleanOutcome;
use crate::model::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane { Tree, Items }

#[derive(Debug, Clone)]
pub enum Dialog { Confirm, Results(Vec<CleanOutcome>) }

#[derive(Debug, Clone)]
pub struct TreeNode { pub loc: usize, pub cat: Option<usize>, pub label: String, pub size: u64 }

pub struct UiState {
    pub scan: ScanResult,
    pub tree_ix: usize,
    pub item_ix: usize,
    pub pane: Pane,
    pub marked: HashSet<PathBuf>,
    pub dry_run: bool,
    pub dialog: Option<Dialog>,
}

impl UiState {
    pub fn new(scan: ScanResult, dry_run: bool) -> Self {
        Self { scan, tree_ix: 0, item_ix: 0, pane: Pane::Tree, marked: HashSet::new(), dry_run, dialog: None }
    }

    pub fn tree_nodes(&self) -> Vec<TreeNode> {
        let mut out = Vec::new();
        for (li, sl) in self.scan.locations.iter().enumerate() {
            out.push(TreeNode { loc: li, cat: None, label: sl.location.name.clone(), size: sl.size() });
            for (ci, cat) in sl.categories.iter().enumerate() {
                out.push(TreeNode { loc: li, cat: Some(ci), label: cat.kind.label().into(), size: cat.size() });
            }
        }
        out
    }

    fn selected_cat(&self) -> Option<(usize, usize)> {
        let nodes = self.tree_nodes();
        let n = nodes.get(self.tree_ix)?;
        Some((n.loc, n.cat?))
    }

    pub fn current_items(&self) -> &[Item] {
        match self.selected_cat() {
            Some((li, ci)) => &self.scan.locations[li].categories[ci].items,
            None => &[],
        }
    }

    pub fn move_tree(&mut self, delta: i64) {
        let len = self.tree_nodes().len();
        if len == 0 { return; }
        let ix = (self.tree_ix as i64 + delta).clamp(0, len as i64 - 1);
        self.tree_ix = ix as usize;
        self.item_ix = 0;
    }

    pub fn move_item(&mut self, delta: i64) {
        let len = self.current_items().len();
        if len == 0 { return; }
        let ix = (self.item_ix as i64 + delta).clamp(0, len as i64 - 1);
        self.item_ix = ix as usize;
    }

    pub fn toggle_mark(&mut self) {
        let Some(item) = self.current_items().get(self.item_ix) else { return };
        if item.protected { return; }
        let p = item.path.clone();
        if !self.marked.remove(&p) {
            self.marked.insert(p);
        }
    }

    pub fn mark_all_stale(&mut self) {
        let paths: Vec<PathBuf> = self
            .current_items()
            .iter()
            .filter(|i| i.stale && !i.protected)
            .map(|i| i.path.clone())
            .collect();
        self.marked.extend(paths);
    }

    pub fn marked_items(&self) -> Vec<Item> {
        self.scan
            .locations
            .iter()
            .flat_map(|sl| sl.categories.iter())
            .flat_map(|c| c.items.iter())
            .filter(|i| self.marked.contains(&i.path))
            .cloned()
            .collect()
    }

    pub fn marked_bytes(&self) -> u64 {
        self.marked_items().iter().map(|i| i.size).sum()
    }

    pub fn apply_outcomes(&mut self, outcomes: &[CleanOutcome]) {
        let gone: HashSet<&PathBuf> = outcomes
            .iter()
            .filter(|o| o.error.is_none() && !o.dry_run)
            .map(|o| &o.path)
            .collect();
        for sl in &mut self.scan.locations {
            for cat in &mut sl.categories {
                cat.items.retain(|i| !gone.contains(&i.path));
            }
            sl.categories.retain(|c| !c.items.is_empty());
        }
        self.marked.retain(|p| !gone.contains(p));
        let len = self.tree_nodes().len();
        self.tree_ix = self.tree_ix.min(len.saturating_sub(1));
        self.item_ix = self.item_ix.min(self.current_items().len().saturating_sub(1));
    }
}
```

- [ ] **Step 3: `cargo test` — all pass**
- [ ] **Step 4: Commit** `feat: pure TUI state model`

---

### Task 6: ntui components and wiring

**Files:**
- Modify: `src/tui/mod.rs` (App component + `run`), `src/main.rs` (call `tui::run`)
- Test: `cargo build` + manual smoke run (`cargo run` in a terminal); state logic already unit-tested.

**Interfaces:**
- Consumes: everything above.
- Produces: `pub async fn run(threshold: Duration, extra: Vec<PathBuf>, dry_run: bool, permanent: bool) -> Result<(), ntui::Error>` — main passes resolved settings, not `Cli`, to keep tui decoupled from clap.

- [ ] **Step 1: Implement the App component** (single component; ntui patterns from `ntui/examples/list.rs` and `widgets_gallery.rs`)

Layout:

```text
┌ claude-cleaner ────────────────────────────────────────┐
│ tree pane (30%)         │ items pane (70%)             │
│ > ~/.claude    1.2 GiB  │ [x] slug/aaa.jsonl 200 MiB 45d│
│   Sessions     900 MiB  │ [ ] slug/bbb.jsonl  12 MiB  2d│
│   ...                   │  🔒 slug/ccc.jsonl   1 MiB  0d│
├─────────────────────────┴──────────────────────────────┤
│ total 2.1 GiB · marked 3 (212 MiB) · DRY-RUN · keys…   │
└────────────────────────────────────────────────────────┘
```

Implementation sketch (real code in the task, adjusted to compile):

```rust
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use ntui::{BorderStyle, Color, FlexDirection, KeyCode, Weight, component, element, render};

pub mod state;
use state::{Dialog, Pane, UiState};

use crate::{clean, scan};

// settings passed from main, stored in statics-free way via component props
#[derive(Clone, PartialEq)]
pub struct Settings {
    pub threshold: Duration,
    pub extra: Vec<PathBuf>,
    pub dry_run: bool,
    pub permanent: bool,
}

fn do_scan(s: &Settings) -> crate::model::ScanResult {
    let home = dirs::home_dir().unwrap_or_default();
    let locations = scan::discover(&s.extra, &home, std::path::Path::new("/tmp"));
    scan::scan(&locations, s.threshold, SystemTime::now())
}

fn roots(ui: &UiState) -> Vec<PathBuf> {
    ui.scan.locations.iter().map(|l| l.location.root.clone()).collect()
}

fn human(bytes: u64) -> String { /* same helper as main; move to model.rs as pub fn */ }

#[derive(Default, PartialEq)]
pub struct AppProps { pub settings: Option<Settings> }

#[component]
fn App(props: &AppProps, hooks: &mut ntui::Hooks) -> ntui::Element {
    let settings = props.settings.clone().expect("settings provided by run()");
    let ui = hooks.use_state({
        let s = settings.clone();
        move || UiState::new(do_scan(&s), s.dry_run)
    });
    let app = hooks.use_app();

    let (u, s) = (ui.clone(), settings.clone());
    hooks.use_input(move |ev, _| {
        u.update(|st| {
            if st.dialog.is_some() {
                match ev.code {
                    // confirm dialog: y = trash, p = permanent, esc/q/n = close
                    KeyCode::Char('y') | KeyCode::Char('p') if matches!(st.dialog, Some(Dialog::Confirm)) => {
                        let mode = if ev.code == KeyCode::Char('p') || s.permanent {
                            clean::Mode::Permanent
                        } else {
                            clean::Mode::Trash
                        };
                        let items = st.marked_items();
                        let outcomes = clean::clean(&items, &roots(st), mode, st.dry_run);
                        st.apply_outcomes(&outcomes);
                        st.dialog = Some(Dialog::Results(outcomes));
                    }
                    KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('n') | KeyCode::Enter => st.dialog = None,
                    _ => {}
                }
                return;
            }
            match ev.code {
                KeyCode::Char('q') => app.exit(),
                KeyCode::Up | KeyCode::Char('k') => match st.pane {
                    Pane::Tree => st.move_tree(-1),
                    Pane::Items => st.move_item(-1),
                },
                KeyCode::Down | KeyCode::Char('j') => match st.pane {
                    Pane::Tree => st.move_tree(1),
                    Pane::Items => st.move_item(1),
                },
                KeyCode::Left | KeyCode::Char('h') => st.pane = Pane::Tree,
                KeyCode::Right | KeyCode::Char('l') | KeyCode::Tab => {
                    st.pane = if st.pane == Pane::Tree { Pane::Items } else { Pane::Tree }
                }
                KeyCode::Char(' ') => st.toggle_mark(),
                KeyCode::Char('a') => st.mark_all_stale(),
                KeyCode::Char('d') if !st.marked.is_empty() => st.dialog = Some(Dialog::Confirm),
                KeyCode::Char('t') => st.dry_run = !st.dry_run,
                KeyCode::Char('r') => {
                    let fresh = do_scan(&s);
                    *st = UiState::new(fresh, st.dry_run);
                }
                _ => {}
            }
        });
    });

    // Rendering reads a snapshot of state each render.
    // Tree pane rows, items pane rows, status bar, dialog panel — see layout.
    // (full element! tree in the actual implementation)
    todo!("see step 2 render code")
}

pub async fn run(settings: Settings) -> Result<(), ntui::Error> {
    render(element!(App(settings: Some(settings)))).await
}
```

- [ ] **Step 2: Render code** — inside `App`, after the input hook, build the element tree. Rules:
  - Tree rows: `Text` per node; selected row `background: Color::DarkBlue` (or `weight: Weight::Bold` + `color: Color::Cyan` if row background is unavailable on Text — check `Text` props; fall back to a `View(background: ...)` wrapper).
  - Category rows indented two spaces; sizes right-padded via `format!("{:<28} {:>9}", label, human(size))`.
  - Item rows: `[x]`/`[ ]` mark, `🔒` for protected (rendered dim `Color::DarkGrey`), stale rows `Color::Yellow`, label, size, age in days.
  - Only render a window of items around `item_ix` (use `use_terminal_size` height minus chrome) so long lists don't overflow; simple `skip(offset).take(rows)` windowing.
  - Status bar: `total {human(total)} · marked {n} ({human(bytes)}) · {DRY-RUN?} · space:mark a:all-stale d:delete t:dry-run r:rescan q:quit`.
  - Dialog::Confirm panel replaces items pane: item count, total bytes, `y: move to trash · p: delete permanently · esc: cancel`, plus a red `DRY RUN — nothing will be touched` banner when `dry_run`.
  - Dialog::Results panel: per-item ok/error lines (cap at ~20 with `… and N more`), freed total, `esc/enter: close`.
  - Warnings from scan shown as a single dim line above status bar when non-empty.

- [ ] **Step 3: Update `main.rs`** to build `tui::Settings` from `setup(&cli)` outputs and `cli` flags, and call `tui::run(settings).await`.

- [ ] **Step 4: `cargo build` clean; `cargo test` all pass; `cargo clippy` no warnings**

- [ ] **Step 5: Manual smoke test** — run `cargo run` in a real terminal: navigate, mark, `t` toggle, `d` dialog with dry-run active, confirm `y`, verify results dialog reports dry-run and nothing deleted. Then `q`.

- [ ] **Step 6: Commit** `feat: ntui interactive TUI`

---

## Self-review notes

- Spec coverage: discovery (T1), categories/staleness/protection (T2), guard/trash/permanent/dry-run (T3), config/CLI/headless (T4), TUI model + keys + dialog (T5–T6), error surfacing (warnings in scan result → TUI + headless stderr). Trash-unavailable error path surfaces through `CleanOutcome.error` naturally.
- Types consistent across tasks (`Item`, `CleanOutcome`, `UiState` signatures repeated verbatim where consumed).
- No placeholders except Task 6 Step 2, which is a rendering spec by rule rather than verbatim code — acceptable because it lists exact behaviors and props to use; implementer discretion is layout-only.
