mod clean;
mod config;
mod model;
mod scan;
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

fn setup(cli: &Cli) -> (Vec<model::Location>, Duration) {
    let cfg = config::Config::load(None);
    let days = cli.older_than.unwrap_or(cfg.older_than_days);
    let mut extra = cfg.extra_paths;
    extra.extend(cli.paths.clone());
    let home = dirs::home_dir().unwrap_or_default();
    let locations = scan::discover(&extra, &home, std::path::Path::new("/tmp"));
    (locations, Duration::from_secs(days * 86400))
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
            let stale: Vec<model::Item> =
                cat.items.iter().filter(|i| i.stale && !i.protected).cloned().collect();
            if stale.is_empty() {
                continue;
            }
            let outcomes = clean::clean(&stale, &roots, mode, cli.dry_run);
            let bytes: u64 =
                outcomes.iter().filter(|o| o.error.is_none()).map(|o| o.bytes).sum();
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
    let cfg = config::Config::load(None);
    let days = cli.older_than.unwrap_or(cfg.older_than_days);
    let mut extra = cfg.extra_paths;
    extra.extend(cli.paths.clone());
    let settings = tui::Settings {
        threshold: Duration::from_secs(days * 86400),
        extra,
        dry_run: cli.dry_run,
        permanent: cli.permanent,
        home: dirs::home_dir().unwrap_or_default(),
        tmp: PathBuf::from("/tmp"),
    };
    tui::run(settings).await
}
