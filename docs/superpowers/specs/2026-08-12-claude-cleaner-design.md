# claude-cleaner — Design Spec

Date: 2026-08-12
Status: Approved

## Purpose

An interactive terminal application (built with the `ntui` crate) for inspecting
Claude Code home directories and cleaning up stale artifacts: sessions, caches,
scratchpads, worktrees, and other disk-consuming state. Also runs headless for
cron-style automated cleanup.

## Scope

### Locations discovered automatically

- `~/.claude` (default Claude Code home)
- `~/.local/share/claude-profiles/<name>` (each profile is a separate location)
- `/tmp/claude-<uid>` (scratchpad/temp root)
- Extra paths from config file or repeated `--path <dir>` CLI flag

A **location** is any directory that looks like a Claude home (contains at least
one of: `projects/`, `todos/`, `shell-snapshots/`, `plugins/`, `session-env/`)
or the scratchpad root.

### Categories scanned per location

| Category | What it matches |
|---|---|
| Sessions/transcripts | `projects/<slug>/*.jsonl` per-session transcript files only; other files and subdirectories under a live project dir are not cleanable items |
| Shell snapshots | `shell-snapshots/*` |
| Todos | `todos/*` |
| Caches & logs | `plugins/cache/`, `cache/`, `logs/`, `debug/`, `file-history/`, `backups/` |
| Dead project dirs | `projects/<slug>/` whose decoded source path no longer exists on disk |
| Repo clones & worktrees | `worktrees/*`, plus any directory inside the location that contains a `.git` entry (clone checkouts) |
| Temp & scratchpad | everything under `/tmp/claude-<uid>/` (session scratchpads, temp files) |

An **item** is the unit of selection/deletion: a file or directory with
`path`, `size` (recursive), `mtime` (newest file within), and `stale` flag.

### Staleness

`stale = now - mtime > threshold`. Threshold default 30 days; configurable via
config file and `--older-than <days>`. Staleness highlights items and powers
bulk selection and headless clean — it never deletes on its own in the TUI.

### Active-session guard

Items are **protected** (cannot be marked or auto-cleaned) when:

- mtime is less than 1 hour old, or
- an associated lockfile / running-session marker is present.

A hard guard in the cleaner rejects any path that is not inside a discovered
location (defense against bugs, symlink tricks, and bad config).
Symlinks are never followed during scanning or deletion-size accounting.

## Architecture (Approach A: scan-then-browse)

Single binary, three modules with one-way dependencies: `tui → scan, clean`;
`scan` and `clean` are pure (no UI imports).

### `scan` module

- `discover(config, cli_paths) -> Vec<Location>`
- `scan(locations, threshold) -> ScanResult` — walks each location, builds
  `Location → Category → Vec<Item>` with sizes/mtimes/staleness computed.
- Full scan upfront (data volume is small — at most a few GB / tens of
  thousands of files). Rescan is on-demand.

### `clean` module

- `clean(items, mode, dry_run) -> Vec<CleanOutcome>`
- `mode`: `Trash` (default, via the `trash` crate → XDG trash) or `Permanent`.
- `dry_run: true` logs/records intended actions, touches nothing.
- Outcome per item: freed bytes or error; never aborts the batch on one failure.

### `tui` module (ntui)

- ntui `#[component]` functions + hooks (`use_state`, `use_input`); flexbox layout.
- Renders the `ScanResult` model only; all mutation goes through `clean`.

## CLI

```
claude-cleaner                     # interactive TUI
claude-cleaner --clean             # headless: trash all stale items
claude-cleaner --clean --dry-run   # headless: report what would be trashed
```

Flags: `--clean`, `--dry-run`, `--older-than <days>`, `--permanent`,
`--path <dir>` (repeatable). Config file `~/.config/claude-cleaner/config.toml`:

```toml
older_than_days = 30
extra_paths = ["/some/other/claude-home"]
```

CLI `--older-than`/`--permanent`/`--dry-run` override config; `--path` is additive
to `extra_paths`. Headless mode prints a per-category summary (items, bytes) and
exits nonzero on any deletion error.

## TUI design

Two-pane fullscreen layout:

- **Left pane:** tree of Location → Category with aggregate size per node.
- **Right pane:** items of the selected node — name, size bar, age; stale
  items highlighted; marked items checked.
- **Status bar:** total scanned size, marked count + bytes, DRY-RUN indicator,
  key hints.
- **Confirm dialog** on delete: item count, total bytes, trash vs permanent,
  dry-run state. Permanent deletion always requires an explicit choice here
  unless `--permanent` was passed.

Keybindings:

| Key | Action |
|---|---|
| arrows / hjkl, tab | navigate panes/lists |
| space | mark/unmark item |
| a | mark all stale in current view |
| d | delete marked (opens confirm dialog) |
| t | toggle dry-run |
| r | rescan |
| q / esc | quit / close dialog |

**Confirm/results dialog:**

| Key | Action |
|---|---|
| y | trash marked items (or delete permanently if `--permanent` was passed) |
| p | delete marked items permanently |
| esc / q / n | cancel and close dialog |
| enter | close results dialog (after deletion) |

Protected items render dimmed with a lock marker and ignore `space`/`a`.

## Error handling

- Unreadable directories: skipped with a warning collected into the scan
  result and shown in the TUI (not fatal).
- Deletion errors: reported per item in a results dialog; batch continues.
- Trash unavailable (no XDG trash daemon/dir): error with a hint to use
  permanent mode; never silently falls back to permanent deletion.

## Testing

- `scan` and `clean` unit tests against fixture trees built in `tempfile`
  sandboxes: discovery, category matching, staleness, protection, dry-run
  no-op, trash vs permanent, out-of-location guard.
- TUI state transitions (marking, bulk-mark, dialog flow) implemented as plain
  functions on the model and unit-tested without a terminal.
- No TUI snapshot/integration tests (YAGNI at this size).

## Dependencies

`ntui` (TUI), `trash` (XDG trash), `clap` (CLI), `serde`/`toml` (config),
`walkdir` (scanning), `tempfile` (dev).
