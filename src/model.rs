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

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub path: PathBuf,
    pub label: String,
    pub size: u64,
    pub mtime: SystemTime,
    pub stale: bool,
    pub protected: bool,
}

#[derive(Debug, Clone, PartialEq)]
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

#[derive(Debug, Clone, PartialEq)]
pub struct Location {
    pub name: String,
    pub root: PathBuf,
    pub kind: LocationKind,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScannedLocation {
    pub location: Location,
    pub categories: Vec<Category>,
}

impl ScannedLocation {
    pub fn size(&self) -> u64 {
        self.categories.iter().map(|c| c.size()).sum()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScanResult {
    pub locations: Vec<ScannedLocation>,
    pub warnings: Vec<String>,
}

impl ScanResult {
    pub fn total_size(&self) -> u64 {
        self.locations.iter().map(|l| l.size()).sum()
    }
}

pub fn human(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}
