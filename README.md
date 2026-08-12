# claude-cleaner

Interactive terminal application for inspecting Claude Code home directories and
cleaning up stale artifacts and sessions. Built with [ntui](https://crates.io/crates/ntui).

Claude Code accumulates session transcripts, shell snapshots, todos, plugin
caches, dead project directories, repo worktrees, and scratchpad files across
`~/.claude`, profile directories, and `/tmp`. `claude-cleaner` scans all of
them, shows you what is taking up space and what has gone stale, and lets you
reclaim it — moving items to the trash by default so nothing is lost by accident.

## Install

```sh
cargo install claude-cleaner
```

## Usage

Launch the interactive TUI:

```sh
claude-cleaner
```

A two-pane browser lists each discovered location and its categories on the
left, and the items of the selected category on the right, with size, age, and
stale-highlighting. Protected items (touched within the last hour, or holding a
lockfile) are marked and cannot be selected.

| Key | Action |
|---|---|
| arrows / `hjkl`, `tab` | navigate panes and lists |
| `space` | mark / unmark the current item |
| `a` | mark every stale item in the current view |
| `d` | delete marked items (opens a confirm dialog) |
| `t` | toggle dry-run |
| `r` | rescan |
| `q` / `esc` | quit, or close an open dialog |

In the confirm dialog: `y` moves to trash (or deletes permanently if
`--permanent` was passed), `p` deletes permanently, `esc` / `q` / `n` cancels.

### Headless

Clean stale items without the TUI — suitable for cron:

```sh
claude-cleaner --clean                 # move all stale items to trash
claude-cleaner --clean --dry-run       # report what would be cleaned, touch nothing
claude-cleaner --clean --older-than 60 # only items older than 60 days
claude-cleaner --clean --permanent     # delete permanently instead of trashing
```

### Options

```
--clean                  Headless: clean all stale, unprotected items and exit (no TUI)
--dry-run                Report what would be cleaned without touching anything
--older-than <DAYS>      Staleness threshold in days (overrides config)
--permanent              Delete permanently instead of moving to trash
--path <DIR>             Additional Claude home directories to scan (repeatable)
```

## Configuration

Optional config at `~/.config/claude-cleaner/config.toml`:

```toml
older_than_days = 30
extra_paths = ["/some/other/claude-home"]
```

CLI `--older-than` / `--permanent` / `--dry-run` override the config; `--path`
is additive to `extra_paths`.

## Safety

- **Trash first.** Deletions move to the XDG trash by default; permanent removal
  requires `--permanent` or an explicit choice in the confirm dialog.
- **Containment guard.** Only paths inside a discovered Claude location can be
  deleted; the target is re-checked against canonicalized roots at delete time.
- **Symlink-safe.** Symlinks are never followed when sizing or scanning, and are
  removed as links rather than through their targets.
- **Active-session protection.** Items modified within the last hour, or with an
  associated lockfile, cannot be marked or auto-cleaned.
- **Dry-run.** `--dry-run` and the `t` toggle report actions without touching disk.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
