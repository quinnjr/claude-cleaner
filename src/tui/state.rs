use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use crate::clean::CleanOutcome;
use crate::model::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Tree,
    Items,
}

#[derive(Debug, Clone)]
pub enum Dialog {
    Confirm,
    Results(Vec<CleanOutcome>),
}

#[derive(Debug, Clone)]
pub struct TreeNode {
    pub loc: usize,
    pub cat: Option<usize>,
    pub label: String,
    pub size: u64,
}

#[derive(Clone)]
pub struct UiState {
    pub scan: Rc<ScanResult>,
    pub tree_ix: usize,
    pub item_ix: usize,
    pub pane: Pane,
    pub marked: HashSet<PathBuf>,
    pub dry_run: bool,
    pub dialog: Option<Dialog>,
}

impl UiState {
    pub fn new(scan: ScanResult, dry_run: bool) -> Self {
        Self {
            scan: Rc::new(scan),
            tree_ix: 0,
            item_ix: 0,
            pane: Pane::Tree,
            marked: HashSet::new(),
            dry_run,
            dialog: None,
        }
    }

    pub fn tree_nodes(&self) -> Vec<TreeNode> {
        let mut out = Vec::new();
        for (li, sl) in self.scan.locations.iter().enumerate() {
            out.push(TreeNode {
                loc: li,
                cat: None,
                label: sl.location.name.clone(),
                size: sl.size(),
            });
            for (ci, cat) in sl.categories.iter().enumerate() {
                out.push(TreeNode {
                    loc: li,
                    cat: Some(ci),
                    label: cat.kind.label().into(),
                    size: cat.size(),
                });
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
        if len == 0 {
            return;
        }
        let ix = (self.tree_ix as i64 + delta).clamp(0, len as i64 - 1);
        self.tree_ix = ix as usize;
        self.item_ix = 0;
    }

    pub fn move_item(&mut self, delta: i64) {
        let len = self.current_items().len();
        if len == 0 {
            return;
        }
        let ix = (self.item_ix as i64 + delta).clamp(0, len as i64 - 1);
        self.item_ix = ix as usize;
    }

    pub fn toggle_mark(&mut self) {
        let Some(item) = self.current_items().get(self.item_ix) else {
            return;
        };
        if item.protected {
            return;
        }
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
        for sl in &mut Rc::make_mut(&mut self.scan).locations {
            for cat in &mut sl.categories {
                cat.items.retain(|i| !gone.contains(&i.path));
            }
            sl.categories.retain(|c| !c.items.is_empty());
        }
        self.marked.retain(|p| !gone.contains(p));
        let len = self.tree_nodes().len();
        self.tree_ix = self.tree_ix.min(len.saturating_sub(1));
        self.item_ix = self
            .item_ix
            .min(self.current_items().len().saturating_sub(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn fixture() -> ScanResult {
        let mk = |name: &str, stale: bool, protected: bool| Item {
            path: PathBuf::from(format!("/x/{name}")),
            label: name.into(),
            size: 10,
            mtime: SystemTime::now(),
            stale,
            protected,
        };
        ScanResult {
            locations: vec![ScannedLocation {
                location: Location {
                    name: "L".into(),
                    root: "/x".into(),
                    kind: LocationKind::ClaudeHome,
                },
                categories: vec![
                    Category {
                        kind: CategoryKind::Sessions,
                        items: vec![
                            mk("a", true, false),
                            mk("b", false, false),
                            mk("c", true, true),
                        ],
                    },
                    Category {
                        kind: CategoryKind::Todos,
                        items: vec![mk("d", true, false)],
                    },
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
        let outcomes = vec![CleanOutcome {
            path: "/x/a".into(),
            label: "a".into(),
            bytes: 10,
            error: None,
            dry_run: false,
        }];
        s.apply_outcomes(&outcomes);
        assert_eq!(s.current_items().len(), 2);
        assert!(s.marked.is_empty());
    }

    #[test]
    fn dry_run_outcomes_keep_items() {
        let mut s = UiState::new(fixture(), false);
        let outcomes = vec![CleanOutcome {
            path: "/x/a".into(),
            label: "a".into(),
            bytes: 10,
            error: None,
            dry_run: true,
        }];
        s.apply_outcomes(&outcomes);
        s.move_tree(1);
        assert_eq!(s.current_items().len(), 3);
    }
}
