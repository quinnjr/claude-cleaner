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
    while v >= 1023.95 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn fixture() -> ScanResult {
        let mk = |path: &str, size: u64| Item {
            path: PathBuf::from(path),
            label: path.split('/').next_back().unwrap_or("item").into(),
            size,
            mtime: SystemTime::now(),
            stale: false,
            protected: false,
        };

        ScanResult {
            locations: vec![
                ScannedLocation {
                    location: Location {
                        name: "Location1".into(),
                        root: "/home/user".into(),
                        kind: LocationKind::ClaudeHome,
                    },
                    categories: vec![
                        Category {
                            kind: CategoryKind::Sessions,
                            items: vec![
                                mk("/home/user/sessions/a", 100),
                                mk("/home/user/sessions/b", 200),
                            ],
                        },
                        Category {
                            kind: CategoryKind::Todos,
                            items: vec![mk("/home/user/todos/c", 300)],
                        },
                    ],
                },
                ScannedLocation {
                    location: Location {
                        name: "Location2".into(),
                        root: "/tmp/scratch".into(),
                        kind: LocationKind::ScratchRoot,
                    },
                    categories: vec![
                        Category {
                            kind: CategoryKind::CachesLogs,
                            items: vec![
                                mk("/tmp/scratch/cache/d", 400),
                                mk("/tmp/scratch/cache/e", 500),
                            ],
                        },
                        Category {
                            kind: CategoryKind::TempScratch,
                            items: vec![mk("/tmp/scratch/temp/f", 600)],
                        },
                    ],
                },
            ],
            warnings: vec![],
        }
    }

    #[test]
    fn category_size_sums_items() {
        let scan = fixture();
        let cat1 = &scan.locations[0].categories[0]; // Sessions: 100 + 200
        assert_eq!(cat1.size(), 300);

        let cat2 = &scan.locations[0].categories[1]; // Todos: 300
        assert_eq!(cat2.size(), 300);

        let cat3 = &scan.locations[1].categories[0]; // CachesLogs: 400 + 500
        assert_eq!(cat3.size(), 900);

        let cat4 = &scan.locations[1].categories[1]; // TempScratch: 600
        assert_eq!(cat4.size(), 600);
    }

    #[test]
    fn scanned_location_size_sums_categories() {
        let scan = fixture();
        let loc1 = &scan.locations[0]; // Sessions(300) + Todos(300)
        assert_eq!(loc1.size(), 600);

        let loc2 = &scan.locations[1]; // CachesLogs(900) + TempScratch(600)
        assert_eq!(loc2.size(), 1500);
    }

    #[test]
    fn scan_result_total_size_sums_locations() {
        let scan = fixture();
        // Location1: 600, Location2: 1500
        assert_eq!(scan.total_size(), 2100);
    }

    #[test]
    fn human_bytes_boundary() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(1), "1 B");
        assert_eq!(human(512), "512 B");
        assert_eq!(human(1023), "1023 B");
    }

    #[test]
    fn human_kibibytes_boundary() {
        assert_eq!(human(1024), "1.0 KiB");
        assert_eq!(human(2048), "2.0 KiB");
        assert_eq!(human(1536), "1.5 KiB");
        assert_eq!(human(1024 * 1023), "1023.0 KiB");
    }

    #[test]
    fn human_mebibytes_boundary() {
        assert_eq!(human(1024 * 1024), "1.0 MiB");
        assert_eq!(human(5 * 1024 * 1024), "5.0 MiB");
        assert_eq!(human(1536 * 1024), "1.5 MiB");
    }

    #[test]
    fn human_gibibytes_boundary() {
        assert_eq!(human(1024 * 1024 * 1024), "1.0 GiB");
        assert_eq!(human(2 * 1024 * 1024 * 1024), "2.0 GiB");
    }

    #[test]
    fn human_tebibytes_boundary() {
        assert_eq!(human(1024u64 * 1024 * 1024 * 1024), "1.0 TiB");
        assert_eq!(human(5 * 1024u64 * 1024 * 1024 * 1024), "5.0 TiB");
    }

    #[test]
    fn human_rollover_boundary() {
        // Test that 1023.95 KiB (which rounds to 1024.0) rolls over to MiB
        assert_eq!(human(1024 * 1024 - 1), "1.0 MiB");

        // Test that 1023.5 KiB still shows as KiB (doesn't round to 1024)
        assert_eq!(human(1048064), "1023.5 KiB");
    }
}
