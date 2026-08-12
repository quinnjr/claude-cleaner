mod clean;
mod config;
mod model;
mod scan;
#[cfg(test)]
mod test_util;
mod tui;

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use clap::Parser;

use model::human;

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

/// Resolve the user's home directory, without silently falling back to an
/// empty path (which would make `.claude` resolve against the CWD).
fn resolve_home() -> Result<PathBuf, String> {
    dirs::home_dir().ok_or_else(|| "could not determine home directory ($HOME unset?)".to_string())
}

/// Sanitize untrusted text (e.g. filenames from scan warnings/errors) before
/// printing to a terminal, stripping control/escape characters.
fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { '\u{FFFD}' } else { c })
        .collect()
}

/// Resolve the shared (extra paths, staleness threshold, home dir) config
/// used by both the headless and TUI entry points.
fn resolve_settings(cli: &Cli) -> Result<(Vec<PathBuf>, Duration, PathBuf), String> {
    let cfg = config::Config::load(None);
    let days = cli.older_than.unwrap_or(cfg.older_than_days);
    let mut extra = cfg.extra_paths;
    extra.extend(cli.paths.clone());
    let threshold = Duration::from_secs(days.saturating_mul(86400));
    let home = resolve_home()?;
    Ok((extra, threshold, home))
}

fn setup(cli: &Cli) -> Result<(Vec<model::Location>, Duration, Vec<String>), String> {
    let (extra, threshold, home) = resolve_settings(cli)?;
    let tmp = std::env::temp_dir();
    let (locations, disco_warnings) = scan::discover(&extra, &home, &tmp);
    Ok((locations, threshold, disco_warnings))
}

fn headless_clean(
    locations: &[model::Location],
    threshold: Duration,
    permanent: bool,
    dry_run: bool,
    disco_warnings: Vec<String>,
) -> i32 {
    let mut result = scan::scan(locations, threshold, SystemTime::now());
    result.warnings.splice(0..0, disco_warnings);
    for w in &result.warnings {
        eprintln!("warning: {}", sanitize(w));
    }
    let roots: Vec<PathBuf> = locations.iter().map(|l| l.root.clone()).collect();
    let mode = if permanent {
        clean::Mode::Permanent
    } else {
        clean::Mode::Trash
    };
    let mut failures = 0usize;
    let verb = if dry_run { "would clean" } else { "cleaned" };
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
            let outcomes = clean::clean(&stale, &roots, mode, dry_run);
            let bytes: u64 = outcomes
                .iter()
                .filter(|o| o.error.is_none())
                .map(|o| o.bytes)
                .sum();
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
                eprintln!("error: {}", sanitize(e));
            }
        }
    }
    println!("total {verb}: {}", human(total));
    if failures > 0 { 1 } else { 0 }
}

fn run_headless(cli: &Cli) -> i32 {
    match setup(cli) {
        Ok((locations, threshold, disco_warnings)) => headless_clean(
            &locations,
            threshold,
            cli.permanent,
            cli.dry_run,
            disco_warnings,
        ),
        Err(e) => {
            eprintln!("error: {}", sanitize(&e));
            2
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), ntui::Error> {
    let cli = Cli::parse();
    if cli.clean {
        std::process::exit(run_headless(&cli));
    }
    let (extra, threshold, home) = match resolve_settings(&cli) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {}", sanitize(&e));
            return Ok(());
        }
    };
    let settings = tui::Settings {
        threshold,
        extra,
        dry_run: cli.dry_run,
        permanent: cli.permanent,
        home,
        tmp: std::env::temp_dir(),
    };
    tui::run(settings).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{old_time, touch};

    #[test]
    fn dry_run_leaves_stale_item_in_place_and_exits_zero() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("home/.claude");
        let stale_path = root.join("shell-snapshots/snap1");
        touch(&stale_path, "s");
        old_time(&stale_path, 40);

        let loc = model::Location {
            name: "t".into(),
            root: root.clone(),
            kind: model::LocationKind::ClaudeHome,
        };
        let code = headless_clean(
            &[loc],
            Duration::from_secs(30 * 86400),
            false,
            true,
            Vec::new(),
        );
        assert_eq!(code, 0);
        assert!(stale_path.exists());
    }

    #[test]
    fn permanent_delete_failure_returns_nonzero() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("home/.claude");
        let stale_dir = root.join("shell-snapshots");
        let stale_path = stale_dir.join("snap1");
        touch(&stale_path, "s");
        old_time(&stale_path, 40);

        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&stale_dir).unwrap().permissions();
        perms.set_mode(0o555);
        std::fs::set_permissions(&stale_dir, perms).unwrap();

        let loc = model::Location {
            name: "t".into(),
            root: root.clone(),
            kind: model::LocationKind::ClaudeHome,
        };
        let code = headless_clean(
            &[loc],
            Duration::from_secs(30 * 86400),
            true,
            false,
            Vec::new(),
        );

        let mut restored = std::fs::metadata(&stale_dir).unwrap().permissions();
        restored.set_mode(0o755);
        std::fs::set_permissions(&stale_dir, restored).unwrap();

        assert_eq!(code, 1);
    }
}
