pub mod state;

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use ntui::{
    BorderStyle, Color, Dimension, Element, FlexDirection, KeyCode, Weight, component, element,
    render,
};

use crate::model::{ScanResult, human};
use crate::{clean, scan};
use state::{Dialog, Pane, UiState};

const ACCENT: Color = Color::Rgb(0xD9, 0x77, 0x57);

/// Everything the TUI needs from the CLI/config layer. `home` and `tmp` are
/// the discovery roots — real dirs in production, a tempdir in tests.
#[derive(Clone, PartialEq, Default)]
pub struct Settings {
    pub threshold: Duration,
    pub extra: Vec<PathBuf>,
    pub dry_run: bool,
    pub permanent: bool,
    pub home: PathBuf,
    pub tmp: PathBuf,
}

fn do_scan(s: &Settings) -> ScanResult {
    let (locations, warns) = scan::discover(&s.extra, &s.home, &s.tmp);
    let mut result = scan::scan(&locations, s.threshold, SystemTime::now());
    result.warnings.splice(0..0, warns);
    result
}

fn roots(ui: &UiState) -> Vec<PathBuf> {
    ui.scan
        .locations
        .iter()
        .map(|l| l.location.root.clone())
        .collect()
}

fn age_days(mtime: SystemTime) -> u64 {
    SystemTime::now()
        .duration_since(mtime)
        .unwrap_or_default()
        .as_secs()
        / 86400
}

/// Slice a list to a window of `rows` entries keeping `ix` visible.
fn window(len: usize, ix: usize, rows: usize) -> (usize, usize) {
    if len <= rows {
        return (0, len);
    }
    let start = ix.saturating_sub(rows / 2).min(len - rows);
    (start, start + rows)
}

fn row(key: String, content: String, color: Color, weight: Weight, selected: bool) -> Element {
    let bg = if selected {
        Color::Rgb(0x2a, 0x2a, 0x40)
    } else {
        Color::Reset
    };
    element! {
        View(key: key, background: bg, height: Dimension::Cells(1), width: Dimension::Percent(100.0), overflow: ntui::Overflow::Clip) {
            Text(content: content, color: color, weight: weight, wrap: ntui::TextWrap::Truncate)
        }
    }
}

fn confirm_panel(ui: &UiState, permanent: bool) -> Element {
    let n = ui.marked_items().len();
    let bytes = ui.marked_bytes();
    let mode = if permanent {
        "PERMANENTLY DELETE"
    } else {
        "move to trash"
    };
    element! {
        View(flex_direction: FlexDirection::Column, gap: 1, padding: 1) {
            Text(content: format!("Delete {n} marked items ({})?", human(bytes)), weight: Weight::Bold)
            Text(content: format!("y: {mode} · p: delete permanently · esc: cancel"))
            #(ui.dry_run.then(|| element! {
                Text(content: "DRY RUN — nothing will be touched", color: Color::Yellow, weight: Weight::Bold)
            }).into_iter())
        }
    }
}

fn results_panel(outcomes: &[clean::CleanOutcome]) -> Element {
    let ok_bytes: u64 = outcomes
        .iter()
        .filter(|o| o.error.is_none())
        .map(|o| o.bytes)
        .sum();
    let errs = outcomes.iter().filter(|o| o.error.is_some()).count();
    let verb = if outcomes.first().is_some_and(|o| o.dry_run) {
        "would free"
    } else {
        "freed"
    };
    let shown: Vec<Element> = outcomes
        .iter()
        .take(20)
        .enumerate()
        .map(|(i, o)| {
            let (msg, color) = match &o.error {
                Some(e) => (format!("✗ {}: {e}", o.label), Color::Red),
                None => (format!("✓ {}", o.label), Color::Green),
            };
            row(format!("r{i}"), msg, color, Weight::Normal, false)
        })
        .collect();
    let more = outcomes.len().saturating_sub(20);
    element! {
        View(flex_direction: FlexDirection::Column, padding: 1) {
            Text(
                content: format!("{verb} {} · {} ok · {errs} errors", human(ok_bytes), outcomes.len() - errs),
                weight: Weight::Bold,
            )
            Text(content: "esc/enter: close", color: Color::DarkGrey)
            Text(content: "")
            #(shown.into_iter())
            #((more > 0).then(|| element! {
                Text(content: format!("… and {more} more"), color: Color::DarkGrey)
            }).into_iter())
        }
    }
}

fn items_panel(ui: &UiState, rows: usize) -> Element {
    let items = ui.current_items();
    if items.is_empty() {
        return element! {
            View(padding: 1) {
                Text(content: "select a category on the left", color: Color::DarkGrey)
            }
        };
    }
    let (start, end) = window(items.len(), ui.item_ix, rows);
    let rendered: Vec<Element> = items[start..end]
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let ix = start + i;
            let mark = if it.protected {
                "🔒"
            } else if ui.marked.contains(&it.path) {
                "[x]"
            } else {
                "[ ]"
            };
            let mut label = it.label.clone();
            if label.chars().count() > 38 {
                label = label.chars().take(37).collect::<String>();
                label.push('…');
            }
            let text = format!(
                "{mark:<3} {label:<38} {:>10} {:>5}",
                human(it.size),
                format!("{}d", age_days(it.mtime)),
            );
            let color = if it.protected {
                Color::DarkGrey
            } else if it.stale {
                Color::Yellow
            } else {
                Color::Reset
            };
            let selected = ui.pane == Pane::Items && ix == ui.item_ix;
            row(
                it.path.display().to_string(),
                text,
                color,
                Weight::Normal,
                selected,
            )
        })
        .collect();
    element! {
        View(flex_direction: FlexDirection::Column) {
            #(rendered.into_iter())
        }
    }
}

fn tree_panel(ui: &UiState, rows: usize) -> Element {
    let nodes = ui.tree_nodes();
    let (start, end) = window(nodes.len(), ui.tree_ix, rows);
    let rendered: Vec<Element> = nodes[start..end]
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let ix = start + i;
            let indent = if n.cat.is_some() { "  " } else { "" };
            let mut label = n.label.clone();
            if label.chars().count() > 22 {
                label = label.chars().take(21).collect::<String>();
                label.push('…');
            }
            let text = format!("{indent}{label:<22} {:>10}", human(n.size));
            let weight = if n.cat.is_none() {
                Weight::Bold
            } else {
                Weight::Normal
            };
            let color = if n.cat.is_none() {
                ACCENT
            } else {
                Color::Reset
            };
            row(
                format!("t{ix}"),
                text,
                color,
                weight,
                ix == ui.tree_ix && ui.pane == Pane::Tree,
            )
        })
        .collect();
    element! {
        View(flex_direction: FlexDirection::Column) {
            #(rendered.into_iter())
        }
    }
}

#[derive(Clone, PartialEq, Default)]
pub struct AppProps {
    pub settings: Settings,
}

#[component]
fn App(props: &AppProps, hooks: &mut ntui::Hooks) -> Element {
    let settings = props.settings.clone();
    let ui = hooks.use_state({
        let s = settings.clone();
        move || UiState::new(do_scan(&s), s.dry_run)
    });
    let app = hooks.use_app();
    let (h_cols, h_rows) = hooks.use_terminal_size();
    let _ = h_cols;

    let (u, s) = (ui.clone(), settings.clone());
    hooks.use_input(move |ev, _| {
        u.update(|st| {
            if let Some(dialog) = &st.dialog {
                match (dialog, ev.code) {
                    (Dialog::Confirm, KeyCode::Char('y'))
                    | (Dialog::Confirm, KeyCode::Char('p')) => {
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
                    (
                        _,
                        KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') | KeyCode::Char('n'),
                    ) => {
                        st.dialog = None;
                    }
                    _ => {}
                }
                return;
            }
            match ev.code {
                KeyCode::Char('q') | KeyCode::Esc => app.exit(),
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
                    st.pane = if st.pane == Pane::Tree {
                        Pane::Items
                    } else {
                        Pane::Tree
                    };
                }
                KeyCode::Char(' ') => st.toggle_mark(),
                KeyCode::Char('a') => st.mark_all_stale(),
                KeyCode::Char('d') if !st.marked.is_empty() => st.dialog = Some(Dialog::Confirm),
                KeyCode::Char('t') => st.dry_run = !st.dry_run,
                KeyCode::Char('r') => {
                    let fresh = do_scan(&s);
                    let dry = st.dry_run;
                    *st = UiState::new(fresh, dry);
                }
                _ => {}
            }
        });
    });

    // Render from a snapshot of the state.
    let snap = ui.get();
    let body_rows = (h_rows as usize).saturating_sub(6).max(3);
    let tree = tree_panel(&snap, body_rows);
    let items_or_dialog = match &snap.dialog {
        Some(Dialog::Confirm) => confirm_panel(&snap, settings.permanent),
        Some(Dialog::Results(outcomes)) => results_panel(outcomes),
        None => items_panel(&snap, body_rows),
    };
    let dry = if snap.dry_run { " · DRY-RUN" } else { "" };
    let status = format!(
        "total {} · marked {} ({}){dry} · space:mark a:all-stale d:delete t:dry-run r:rescan q:quit",
        human(snap.scan.total_size()),
        snap.marked.len(),
        human(snap.marked_bytes()),
    );
    let warn_line = if snap.scan.warnings.is_empty() {
        String::new()
    } else {
        format!(
            "⚠ {} warnings (first: {})",
            snap.scan.warnings.len(),
            snap.scan.warnings[0]
        )
    };

    element! {
        View(flex_direction: FlexDirection::Column, width: Dimension::Percent(100.0), height: Dimension::Percent(100.0), padding: 1) {
            View(flex_direction: FlexDirection::Row, gap: 1) {
                Text(content: "✻", color: ACCENT)
                Text(content: "claude-cleaner", weight: Weight::Bold)
            }
            View(flex_direction: FlexDirection::Row, flex_grow: 1.0_f32, gap: 1) {
                View(
                    flex_direction: FlexDirection::Column,
                    width: Dimension::Percent(38.0),
                    border_style: BorderStyle::Round,
                    border_color: Color::DarkGrey,
                ) {
                    #(std::iter::once(tree))
                }
                View(
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0_f32,
                    border_style: BorderStyle::Round,
                    border_color: Color::DarkGrey,
                ) {
                    #(std::iter::once(items_or_dialog))
                }
            }
            #((!warn_line.is_empty()).then(|| element! {
                Text(content: warn_line.clone(), color: Color::Yellow)
            }).into_iter())
            Text(content: status, color: Color::DarkGrey)
        }
    }
}

pub async fn run(settings: Settings) -> Result<(), ntui::Error> {
    render(element!(App(settings: settings))).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use ntui::testing::TestTerminal;

    /// Grab the status line (the one with the keymap hints) out of a full
    /// frame dump, so `marked N` assertions can't be satisfied by stray text
    /// elsewhere in the frame.
    fn status_line(frame: &str) -> &str {
        frame
            .lines()
            .find(|l| l.contains("space:mark"))
            .unwrap_or_else(|| panic!("status line missing:\n{frame}"))
    }

    fn fake_home() -> (tempfile::TempDir, Settings) {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let todo = home.join(".claude/todos/old-todo.json");
        crate::test_util::touch(&todo, "x");
        crate::test_util::old_time(&todo, 90);
        let scratch = tmp.path().join("tmp");
        std::fs::create_dir_all(&scratch).unwrap();
        let settings = Settings {
            threshold: Duration::from_secs(30 * 86400),
            extra: vec![],
            dry_run: true,
            permanent: false,
            home,
            tmp: scratch,
        };
        (tmp, settings)
    }

    #[tokio::test]
    async fn mark_and_dry_run_clean_flow() {
        let (_guard, settings) = fake_home();
        let mut term = TestTerminal::new(100, 30, element!(App(settings: settings))).unwrap();
        let frame = term.frame_text();
        assert!(
            frame.contains("~/.claude"),
            "location row missing:\n{frame}"
        );
        assert!(frame.contains("Todos"), "category row missing:\n{frame}");
        assert!(
            frame.contains("DRY-RUN"),
            "dry-run indicator missing:\n{frame}"
        );

        term.send_key(KeyCode::Char('j')).unwrap(); // select Todos category
        term.send_key(KeyCode::Tab).unwrap(); // focus items pane
        let frame = term.frame_text();
        assert!(
            frame.contains("old-todo.json"),
            "item row missing:\n{frame}"
        );

        term.send_key(KeyCode::Char(' ')).unwrap(); // mark
        assert!(term.frame_text().contains("[x]"));

        term.send_key(KeyCode::Char('d')).unwrap(); // confirm dialog
        let frame = term.frame_text();
        assert!(
            frame.contains("Delete 1 marked"),
            "confirm dialog missing:\n{frame}"
        );
        assert!(frame.contains("nothing will be touched"));

        term.send_key(KeyCode::Char('y')).unwrap(); // execute (dry run)
        let frame = term.frame_text();
        assert!(
            frame.contains("would free"),
            "results dialog missing:\n{frame}"
        );
        // dry run: item survives on disk and in the model
        term.send_key(KeyCode::Enter).unwrap();
        assert!(term.frame_text().contains("old-todo.json"));
    }

    #[tokio::test]
    async fn rescan_picks_up_new_items_clears_marks_keeps_dry_run() {
        let (_guard, settings) = fake_home();
        let home = settings.home.clone();
        let mut settings = settings;
        settings.dry_run = false;
        let mut term = TestTerminal::new(100, 30, element!(App(settings: settings))).unwrap();

        let frame = term.frame_text();
        assert!(
            !frame.contains("DRY-RUN"),
            "dry-run should start off:\n{frame}"
        );

        // select Todos category, focus items pane, mark the existing item
        term.send_key(KeyCode::Char('j')).unwrap();
        term.send_key(KeyCode::Tab).unwrap();
        term.send_key(KeyCode::Char(' ')).unwrap();
        let frame = term.frame_text();
        assert!(
            status_line(&frame).contains("marked 1"),
            "expected 1 marked:\n{frame}"
        );

        // toggle dry-run on
        term.send_key(KeyCode::Char('t')).unwrap();
        assert!(
            term.frame_text().contains("DRY-RUN"),
            "dry-run should be on after toggle"
        );

        // add a new stale file to the fixture home between frames
        let new_todo = home.join(".claude/todos/new-stale-todo.json");
        std::fs::write(&new_todo, "y").unwrap();
        let t = SystemTime::now() - Duration::from_secs(90 * 86400);
        let f = std::fs::OpenOptions::new()
            .append(true)
            .open(&new_todo)
            .unwrap();
        f.set_times(std::fs::FileTimes::new().set_modified(t))
            .unwrap();

        term.send_key(KeyCode::Char('r')).unwrap(); // rescan

        let frame = term.frame_text();
        assert!(
            status_line(&frame).contains("marked 0"),
            "marks should be cleared by rescan:\n{frame}"
        );
        assert!(
            frame.contains("DRY-RUN"),
            "dry-run should survive rescan:\n{frame}"
        );

        // navigate back to Todos items to see the freshly discovered item
        term.send_key(KeyCode::Char('j')).unwrap();
        term.send_key(KeyCode::Tab).unwrap();
        let frame = term.frame_text();
        assert!(
            frame.contains("new-stale-todo.json"),
            "new item missing after rescan:\n{frame}"
        );
        assert!(
            frame.contains("old-todo.json"),
            "previously scanned item missing after rescan:\n{frame}"
        );
    }

    #[tokio::test]
    async fn live_delete_through_ui_removes_file() {
        let (_guard, settings) = fake_home();
        let home = settings.home.clone();
        let mut settings = settings;
        settings.dry_run = false;
        // The sandbox has no guaranteed trash backend, so use permanent
        // delete here: 'y' would otherwise route through `trash::delete`
        // and could error out depending on the host's desktop environment.
        settings.permanent = true;
        let target = home.join(".claude/todos/old-todo.json");
        assert!(target.exists(), "fixture file should exist before delete");

        let mut term = TestTerminal::new(100, 30, element!(App(settings: settings))).unwrap();

        term.send_key(KeyCode::Char('j')).unwrap(); // select Todos category
        term.send_key(KeyCode::Tab).unwrap(); // focus items pane
        term.send_key(KeyCode::Char(' ')).unwrap(); // mark
        term.send_key(KeyCode::Char('d')).unwrap(); // open confirm dialog
        term.send_key(KeyCode::Char('y')).unwrap(); // execute for real

        let frame = term.frame_text();
        assert!(
            frame.contains("freed") && !frame.contains("would free"),
            "results dialog should report a real delete, not a dry run:\n{frame}"
        );

        term.send_key(KeyCode::Enter).unwrap(); // close results dialog

        assert!(
            !target.exists(),
            "marked file should have been permanently removed from disk"
        );
    }

    #[tokio::test]
    async fn esc_cancels_confirm_dialog() {
        let (_guard, settings) = fake_home();
        let mut term = TestTerminal::new(100, 30, element!(App(settings: settings))).unwrap();

        term.send_key(KeyCode::Char('j')).unwrap(); // select Todos category
        term.send_key(KeyCode::Tab).unwrap(); // focus items pane
        term.send_key(KeyCode::Char(' ')).unwrap(); // mark
        let frame = term.frame_text();
        assert!(
            status_line(&frame).contains("marked 1"),
            "expected 1 marked before dialog:\n{frame}"
        );

        term.send_key(KeyCode::Char('d')).unwrap(); // open confirm dialog
        assert!(term.frame_text().contains("Delete 1 marked"));

        term.send_key(KeyCode::Esc).unwrap(); // cancel

        let frame = term.frame_text();
        assert!(
            !frame.contains("Delete 1 marked"),
            "confirm dialog should be closed after esc:\n{frame}"
        );
        assert!(
            frame.contains("[x]"),
            "item should still be marked:\n{frame}"
        );
        assert!(
            status_line(&frame).contains("marked 1"),
            "mark count should be unchanged after esc:\n{frame}"
        );
    }
}
