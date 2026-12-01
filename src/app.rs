use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::config::{Config, KeySetting, PreviewSetting};
use crate::herdr::Target;
use crate::tree::{self, Filter, Kind, Row, Tree, View};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preview {
    Normal,
    Big,
    Off,
}

impl Preview {
    /// tmux's `v`: off, then big, then normal.
    fn next(self) -> Self {
        match self {
            Preview::Off => Preview::Big,
            Preview::Normal => Preview::Off,
            Preview::Big => Preview::Normal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptKind {
    Search,
    Filter,
    Command,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Prompt {
        kind: PromptKind,
        input: String,
    },
    Confirm {
        question: String,
        targets: Vec<Target>,
    },
}

/// What the caller has to do with herdr after a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    None,
    Quit,
    Choose(Target),
    Close(Vec<Target>),
    /// Move a workspace or tab to this index among its siblings.
    Reorder(Target, usize),
    Run {
        command: String,
        targets: Vec<Target>,
    },
}

pub struct App {
    pub tree: Tree,
    pub view: View,
    pub current: Option<Target>,
    pub mode: Mode,
    pub preview: Preview,
    /// tmux's `<` and `>`: how far the previews are scrolled sideways.
    pub preview_offset: i32,
    /// First row drawn, so the cursor stays in the list.
    pub offset: usize,
    /// Rows the list shows, set when it is drawn; paging moves by it.
    pub page: usize,
    /// A line for the person, drawn where the prompt goes until the next key.
    pub message: Option<String>,
    search: Option<String>,
    start: Option<Target>,
    upper_keys: bool,
    confirm: bool,
}

impl App {
    pub fn new(tree: Tree, config: &Config) -> Self {
        let collapse = config.collapse();
        let view = tree.initial_view(collapse);
        let current = tree.initial_cursor(collapse);
        let start = tree.focused.map(|i| tree.items[i].target.clone());
        Self {
            tree,
            view,
            current,
            mode: Mode::Normal,
            preview: match config.preview {
                PreviewSetting::Normal => Preview::Normal,
                PreviewSetting::Big => Preview::Big,
                PreviewSetting::Off => Preview::Off,
            },
            preview_offset: 0,
            offset: 0,
            page: 10,
            message: None,
            search: None,
            start,
            upper_keys: config.keys == KeySetting::Upper,
            confirm: config.confirm,
        }
    }

    pub fn rows(&self) -> Vec<Row> {
        self.tree.rows(&self.view)
    }

    pub fn upper_keys(&self) -> bool {
        self.upper_keys
    }

    pub fn current_index(&self, rows: &[Row]) -> usize {
        self.current
            .as_ref()
            .and_then(|t| {
                rows.iter()
                    .position(|r| &self.tree.items[r.item].target == t)
            })
            .unwrap_or(0)
    }

    pub fn current_item(&self) -> Option<usize> {
        let rows = self.rows();
        rows.get(self.current_index(&rows)).map(|r| r.item)
    }

    pub fn has_filter_without_matches(&self) -> bool {
        self.view.filter.is_some() && self.tree.kept(self.view.filter.as_ref()).is_none()
    }

    fn select(&mut self, rows: &[Row], index: usize) {
        if let Some(row) = rows.get(index) {
            self.current = Some(self.tree.items[row.item].target.clone());
        }
    }

    /// Keeps the cursor's row inside the drawn list.
    pub fn scroll_into_view(&mut self, rows: &[Row]) {
        let index = self.current_index(rows);
        let page = self.page.max(1);
        if index < self.offset {
            self.offset = index;
        } else if index >= self.offset + page {
            self.offset = index + 1 - page;
        }
        self.offset = self.offset.min(rows.len().saturating_sub(page));
    }

    /// Opens every fold above `item` so its row is drawn.
    fn reveal(&mut self, item: usize) {
        let mut at = self.tree.items[item].parent;
        while let Some(parent) = at {
            self.view
                .expanded
                .insert(self.tree.items[parent].target.clone());
            at = self.tree.items[parent].parent;
        }
        self.current = Some(self.tree.items[item].target.clone());
    }

    /// Swaps in a tree rebuilt after herdr changed, keeping the cursor, folds and tags
    /// on what still exists. A cursor on something now gone lands on its closest
    /// surviving parent.
    pub fn replace_tree(&mut self, tree: Tree) {
        let mut fallback = None;
        if let Some(current) = &self.current {
            if tree.find(current).is_none() {
                let mut at = self
                    .tree
                    .find(current)
                    .and_then(|i| self.tree.items[i].parent);
                while let Some(i) = at {
                    let target = &self.tree.items[i].target;
                    if tree.find(target).is_some() {
                        fallback = Some(target.clone());
                        break;
                    }
                    at = self.tree.items[i].parent;
                }
                self.current = fallback;
            }
        }
        self.view.expanded.retain(|t| tree.find(t).is_some());
        self.view.tagged.retain(|t| tree.find(t).is_some());
        if let Some(start) = &self.start {
            if tree.find(start).is_none() {
                self.start = None;
            }
        }
        self.tree = tree;
    }

    /// A click on line `y` of the list selects that row, as in tmux.
    pub fn click(&mut self, y: usize) {
        let rows = self.rows();
        self.select(&rows, self.offset + y);
    }

    pub fn scroll(&mut self, down: bool) {
        let rows = self.rows();
        if rows.is_empty() {
            return;
        }
        let index = self.current_index(&rows);
        let next = if down {
            (index + 1) % rows.len()
        } else {
            wrap_up(index, rows.len())
        };
        self.select(&rows, next);
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Effect {
        self.message = None;
        match std::mem::replace(&mut self.mode, Mode::Normal) {
            Mode::Normal => self.normal_key(key),
            Mode::Prompt { kind, input } => self.prompt_key(kind, input, key),
            Mode::Confirm { targets, .. } => match key.code {
                KeyCode::Char('y') => Effect::Close(targets),
                _ => Effect::None,
            },
        }
    }

    fn shortcut(&self, key: &KeyEvent) -> Option<String> {
        let KeyCode::Char(c) = key.code else {
            return None;
        };
        if key.modifiers.contains(KeyModifiers::ALT) && !self.upper_keys && c.is_ascii_lowercase() {
            return Some(format!("M-{c}"));
        }
        if key.modifiers.difference(KeyModifiers::SHIFT).is_empty()
            && (c.is_ascii_digit() || (self.upper_keys && c.is_ascii_uppercase()))
        {
            return Some(c.to_string());
        }
        None
    }

    fn normal_key(&mut self, key: KeyEvent) -> Effect {
        let rows = self.rows();
        if rows.is_empty() {
            return match key.code {
                KeyCode::Char('q') | KeyCode::Esc => Effect::Quit,
                _ => Effect::None,
            };
        }
        let index = self.current_index(&rows);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);

        if let Some(label) = self.shortcut(&key) {
            if let Some(row) = tree::key_index(&label, self.upper_keys).and_then(|i| rows.get(i)) {
                return Effect::Choose(self.tree.items[row.item].target.clone());
            }
            if label.chars().all(|c| c.is_ascii_digit()) || label.starts_with("M-") {
                return Effect::None;
            }
        }

        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Effect::Quit,
            KeyCode::Char('g') if ctrl => return Effect::Quit,
            KeyCode::Enter => {
                return Effect::Choose(self.tree.items[rows[index].item].target.clone());
            }
            KeyCode::Up if shift => return self.reorder(rows[index].item, -1),
            KeyCode::Down if shift => return self.reorder(rows[index].item, 1),
            KeyCode::Char('K') => return self.reorder(rows[index].item, -1),
            KeyCode::Char('J') => return self.reorder(rows[index].item, 1),
            KeyCode::Up | KeyCode::Char('k') => self.select(&rows, wrap_up(index, rows.len())),
            KeyCode::Char('p') if ctrl => self.select(&rows, wrap_up(index, rows.len())),
            KeyCode::Down | KeyCode::Char('j') => self.select(&rows, (index + 1) % rows.len()),
            KeyCode::Char('n') if ctrl => self.select(&rows, (index + 1) % rows.len()),
            KeyCode::PageUp => self.select(&rows, index.saturating_sub(self.page)),
            KeyCode::Char('b') if ctrl => self.select(&rows, index.saturating_sub(self.page)),
            KeyCode::PageDown => self.select(&rows, (index + self.page).min(rows.len() - 1)),
            KeyCode::Char('f') if ctrl => {
                self.select(&rows, (index + self.page).min(rows.len() - 1))
            }
            KeyCode::Home | KeyCode::Char('g') => self.select(&rows, 0),
            KeyCode::End | KeyCode::Char('G') => self.select(&rows, rows.len() - 1),
            KeyCode::Char('+') if alt => self.fold_roots(true),
            KeyCode::Char('-') if alt => self.fold_roots(false),
            KeyCode::Left | KeyCode::Char('h') | KeyCode::Char('-') => self.collapse(&rows, index),
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Char('+') => self.expand(&rows, index),
            KeyCode::Char('t') if ctrl => self.tag_all(),
            KeyCode::Char('t') => {
                self.toggle_tag(rows[index].item);
                if index + 1 < rows.len() {
                    self.select(&rows, index + 1);
                }
            }
            KeyCode::Char('T') => self.view.tagged.clear(),
            KeyCode::Char('O') => self.view.sort = self.view.sort.next(),
            KeyCode::Char('r') => self.view.reversed = !self.view.reversed,
            KeyCode::Char('s') if ctrl => self.open_prompt(PromptKind::Search, String::new()),
            KeyCode::Char('?') | KeyCode::Char('/') => {
                self.open_prompt(PromptKind::Search, String::new())
            }
            KeyCode::Char('n') => self.search_next(true),
            KeyCode::Char('N') => self.search_next(false),
            KeyCode::Char('f') => {
                let text = self
                    .view
                    .filter
                    .as_ref()
                    .map(|f| f.text.clone())
                    .unwrap_or_default();
                self.open_prompt(PromptKind::Filter, text);
            }
            KeyCode::Char('v') => self.preview = self.preview.next(),
            KeyCode::Char('<') => self.preview_offset -= 1,
            KeyCode::Char('>') => self.preview_offset += 1,
            KeyCode::Char('x') => return self.kill(vec![rows[index].item], false),
            KeyCode::Char('X') => {
                let tagged = self.tagged_items();
                if !tagged.is_empty() {
                    return self.kill(tagged, true);
                }
            }
            KeyCode::Char(':') => self.open_prompt(PromptKind::Command, String::new()),
            KeyCode::Char('H') => {
                if let Some(start) = self.start.clone().and_then(|t| self.tree.find(&t)) {
                    self.reveal(start);
                }
            }
            _ => {}
        }
        Effect::None
    }

    fn open_prompt(&mut self, kind: PromptKind, input: String) {
        self.mode = Mode::Prompt { kind, input };
    }

    /// The prompt drawn at the bottom, as tmux words it.
    pub fn prompt_label(&self, kind: PromptKind) -> String {
        match kind {
            PromptKind::Search => "(search) ".to_string(),
            PromptKind::Filter => "(filter) ".to_string(),
            PromptKind::Command => match self.tagged_items().len() {
                0 => "(current) ".to_string(),
                n => format!("({n} tagged) "),
            },
        }
    }

    fn prompt_key(&mut self, kind: PromptKind, mut input: String, key: KeyEvent) -> Effect {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => return Effect::None,
            KeyCode::Char('c') | KeyCode::Char('g') if ctrl => return Effect::None,
            KeyCode::Enter => return self.submit(kind, input),
            KeyCode::Backspace => {
                input.pop();
            }
            KeyCode::Char('u') if ctrl => input.clear(),
            KeyCode::Char('w') if ctrl => {
                let trimmed = input.trim_end().len();
                input.truncate(input[..trimmed].rfind(' ').map_or(0, |i| i + 1));
            }
            KeyCode::Char(c) if !ctrl => input.push(c),
            _ => {}
        }
        self.mode = Mode::Prompt { kind, input };
        Effect::None
    }

    fn submit(&mut self, kind: PromptKind, input: String) -> Effect {
        match kind {
            PromptKind::Search => {
                if !input.is_empty() {
                    self.search = Some(input.to_lowercase());
                    self.search_next(true);
                }
                Effect::None
            }
            PromptKind::Filter => {
                self.view.filter = Filter::parse(&input);
                Effect::None
            }
            PromptKind::Command => {
                if input.trim().is_empty() {
                    return Effect::None;
                }
                let mut targets: Vec<Target> = self
                    .tagged_items()
                    .into_iter()
                    .map(|i| self.tree.items[i].target.clone())
                    .collect();
                if targets.is_empty() {
                    targets.extend(
                        self.current_item()
                            .map(|i| self.tree.items[i].target.clone()),
                    );
                }
                Effect::Run {
                    command: input.trim().to_string(),
                    targets,
                }
            }
        }
    }

    /// Every item in the order the fully unfolded tree draws them.
    fn all_items(&self) -> Vec<usize> {
        let mut open = self.view.clone();
        open.filter = None;
        open.expanded = self.tree.items.iter().map(|i| i.target.clone()).collect();
        self.tree.rows(&open).into_iter().map(|r| r.item).collect()
    }

    fn search_next(&mut self, forward: bool) {
        let Some(needle) = self.search.clone() else {
            return;
        };
        let order = self.all_items();
        if order.is_empty() {
            return;
        }
        let here = self
            .current_item()
            .and_then(|c| order.iter().position(|&i| i == c))
            .unwrap_or(0);
        let count = order.len();
        let found = (1..=count)
            .map(|step| {
                if forward {
                    (here + step) % count
                } else {
                    (here + count - step % count) % count
                }
            })
            .map(|i| order[i])
            .find(|&item| {
                let node = &self.tree.items[item];
                node.name.to_lowercase().contains(&needle)
                    || node.text.to_lowercase().contains(&needle)
            });
        if let Some(item) = found {
            self.reveal(item);
        }
    }

    fn collapse(&mut self, rows: &[Row], index: usize) {
        let item = rows[index].item;
        let target = self.tree.items[item].target.clone();
        if rows[index].has_children && self.view.expanded.contains(&target) {
            self.view.expanded.remove(&target);
            return;
        }
        match self.tree.items[item].parent {
            Some(parent) => {
                let parent_target = self.tree.items[parent].target.clone();
                self.view.expanded.remove(&parent_target);
                self.current = Some(parent_target);
            }
            None => self.select(rows, index.saturating_sub(1)),
        }
    }

    fn expand(&mut self, rows: &[Row], index: usize) {
        let target = self.tree.items[rows[index].item].target.clone();
        if rows[index].has_children && !self.view.expanded.contains(&target) {
            self.view.expanded.insert(target);
        } else if index + 1 < rows.len() {
            self.select(rows, index + 1);
        }
    }

    fn fold_roots(&mut self, open: bool) {
        for &root in &self.tree.roots {
            let target = self.tree.items[root].target.clone();
            if open {
                self.view.expanded.insert(target);
            } else {
                self.view.expanded.remove(&target);
            }
        }
    }

    /// tmux never tags an item together with its parents or children.
    fn toggle_tag(&mut self, item: usize) {
        let target = self.tree.items[item].target.clone();
        if self.view.tagged.remove(&target) {
            return;
        }
        let mut at = self.tree.items[item].parent;
        while let Some(parent) = at {
            self.view.tagged.remove(&self.tree.items[parent].target);
            at = self.tree.items[parent].parent;
        }
        let mut below = self.tree.items[item].children.clone();
        while let Some(child) = below.pop() {
            self.view.tagged.remove(&self.tree.items[child].target);
            below.extend(self.tree.items[child].children.iter().copied());
        }
        self.view.tagged.insert(target);
    }

    /// tmux's `C-t` tags every top-level item.
    fn tag_all(&mut self) {
        self.view.tagged = self
            .tree
            .roots
            .iter()
            .map(|&r| self.tree.items[r].target.clone())
            .collect();
    }

    pub fn is_tagged(&self, item: usize) -> bool {
        self.view.tagged.contains(&self.tree.items[item].target)
    }

    fn tagged_items(&self) -> Vec<usize> {
        self.all_items()
            .into_iter()
            .filter(|&i| self.is_tagged(i))
            .collect()
    }

    fn kill(&mut self, items: Vec<usize>, tagged: bool) -> Effect {
        let targets: Vec<Target> = items
            .iter()
            .map(|&i| self.tree.items[i].target.clone())
            .collect();
        if !self.confirm {
            return Effect::Close(targets);
        }
        let question = match items.as_slice() {
            [one] if !tagged => {
                let node = &self.tree.items[*one];
                let kind = match node.kind {
                    Kind::Workspace => "workspace",
                    Kind::Tab => "tab",
                    Kind::Pane => "pane",
                };
                format!("Kill {kind} {}? (y/n)", node.name)
            }
            all => format!("Kill {} tagged? (y/n)", all.len()),
        };
        self.mode = Mode::Confirm { question, targets };
        Effect::None
    }

    /// tmux's `K`/`J` swap a window with its neighbour; here a workspace or a tab
    /// moves one place among its siblings in herdr's own order. herdr inserts before
    /// the given position of the list as it was, so one place down is two ahead.
    fn reorder(&mut self, item: usize, by: i32) -> Effect {
        let node = &self.tree.items[item];
        if node.kind == Kind::Pane {
            return Effect::None;
        }
        let mut siblings = match node.parent {
            Some(parent) => self.tree.items[parent].children.clone(),
            None => self.tree.roots.clone(),
        };
        siblings.sort_by_key(|&s| self.tree.items[s].index);
        let Some(position) = siblings.iter().position(|&s| s == item) else {
            return Effect::None;
        };
        let to = position as i32 + by;
        if to < 0 || to as usize >= siblings.len() {
            return Effect::None;
        }
        let insert_before = if by > 0 { to + 1 } else { to };
        Effect::Reorder(node.target.clone(), insert_before as usize)
    }
}

fn wrap_up(index: usize, len: usize) -> usize {
    if index == 0 {
        len - 1
    } else {
        index - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::tests::{commands, snapshot};
    use crate::tree::Sort;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn with(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    fn app(config: Config) -> App {
        App::new(Tree::build(&snapshot(), &commands()), &config)
    }

    fn current_line(app: &App) -> String {
        let item = &app.tree.items[app.current_item().unwrap()];
        format!("{}: {}", item.name, item.text)
    }

    fn press(app: &mut App, codes: &[KeyCode]) {
        for &code in codes {
            app.handle_key(key(code));
        }
    }

    #[test]
    fn starts_on_the_attached_workspace_folded() {
        let app = app(Config::default());
        assert_eq!(app.rows().len(), 2);
        assert_eq!(current_line(&app), "api: 1 tabs (attached)");
    }

    #[test]
    fn up_and_down_wrap() {
        let mut app = app(Config::default());
        press(&mut app, &[KeyCode::Down]);
        assert_eq!(current_line(&app), "blog: 2 tabs");
        press(&mut app, &[KeyCode::Char('k'), KeyCode::Char('k')]);
        assert_eq!(current_line(&app), "blog: 2 tabs");
    }

    #[test]
    fn right_unfolds_then_moves_down_and_left_folds_back() {
        let mut app = app(Config::default());
        press(&mut app, &[KeyCode::Right]);
        assert_eq!(app.rows().len(), 3);
        press(&mut app, &[KeyCode::Char('l')]);
        assert_eq!(current_line(&app), "1: claude*Z");
        press(&mut app, &[KeyCode::Char('h')]);
        assert_eq!(current_line(&app), "api: 1 tabs (attached)");
        assert_eq!(app.rows().len(), 2);
    }

    #[test]
    fn alt_plus_and_minus_fold_the_top_level() {
        let mut app = app(Config::default());
        app.handle_key(with(KeyCode::Char('+'), KeyModifiers::ALT));
        assert_eq!(app.rows().len(), 5);
        app.handle_key(with(KeyCode::Char('-'), KeyModifiers::ALT));
        assert_eq!(app.rows().len(), 2);
    }

    #[test]
    fn enter_and_shortcuts_choose() {
        let mut app = app(Config::default());
        assert_eq!(
            app.handle_key(key(KeyCode::Enter)),
            Effect::Choose(Target::Workspace("w2".into()))
        );
        assert_eq!(
            app.handle_key(key(KeyCode::Char('0'))),
            Effect::Choose(Target::Workspace("w1".into()))
        );
        assert_eq!(app.handle_key(key(KeyCode::Char('9'))), Effect::None);
        assert_eq!(
            app.handle_key(with(KeyCode::Char('a'), KeyModifiers::ALT)),
            Effect::None
        );
        app.handle_key(with(KeyCode::Char('+'), KeyModifiers::ALT));
        assert_eq!(
            app.handle_key(key(KeyCode::Char('4'))),
            Effect::Choose(Target::Tab("w2:t1".into()))
        );
    }

    #[test]
    fn upper_shortcuts_leave_commands_alone() {
        let config = Config {
            keys: KeySetting::Upper,
            collapse: crate::config::CollapseSetting::None,
            ..Config::default()
        };
        let mut app = app(config);
        assert_eq!(
            app.handle_key(key(KeyCode::Char('8'))),
            Effect::Choose(Target::Pane("w2:p2".into()))
        );
        assert_eq!(app.handle_key(key(KeyCode::Char('A'))), Effect::None);
        press(&mut app, &[KeyCode::Char('g'), KeyCode::Char('G')]);
        assert_eq!(current_line(&app), "1: claude*: \"Claude Code\"");
    }

    #[test]
    fn kill_asks_first_unless_confirm_is_off() {
        let mut app = app(Config::default());
        assert_eq!(app.handle_key(key(KeyCode::Char('x'))), Effect::None);
        assert_eq!(
            app.mode,
            Mode::Confirm {
                question: "Kill workspace api? (y/n)".into(),
                targets: vec![Target::Workspace("w2".into())],
            }
        );
        assert_eq!(app.handle_key(key(KeyCode::Char('n'))), Effect::None);
        assert_eq!(app.mode, Mode::Normal);
        app.handle_key(key(KeyCode::Char('x')));
        assert_eq!(
            app.handle_key(key(KeyCode::Char('y'))),
            Effect::Close(vec![Target::Workspace("w2".into())])
        );

        let mut quick = super::tests::app(Config {
            confirm: false,
            ..Config::default()
        });
        assert_eq!(
            quick.handle_key(key(KeyCode::Char('x'))),
            Effect::Close(vec![Target::Workspace("w2".into())])
        );
    }

    #[test]
    fn tagging_excludes_parents_and_children() {
        let mut app = app(Config {
            collapse: crate::config::CollapseSetting::None,
            ..Config::default()
        });
        press(&mut app, &[KeyCode::Char('g'), KeyCode::Char('t')]);
        assert!(app.is_tagged(app.tree.find(&Target::Workspace("w1".into())).unwrap()));
        press(&mut app, &[KeyCode::Char('t')]);
        assert!(!app.is_tagged(app.tree.find(&Target::Workspace("w1".into())).unwrap()));
        assert!(app.is_tagged(app.tree.find(&Target::Tab("w1:t1".into())).unwrap()));
        press(&mut app, &[KeyCode::Char('t')]);
        assert!(!app.is_tagged(app.tree.find(&Target::Tab("w1:t1".into())).unwrap()));
        assert!(app.is_tagged(app.tree.find(&Target::Pane("w1:p1".into())).unwrap()));
        assert_eq!(app.handle_key(key(KeyCode::Char('X'))), Effect::None);
        assert!(
            matches!(&app.mode, Mode::Confirm { question, .. } if question == "Kill 1 tagged? (y/n)")
        );
        app.handle_key(key(KeyCode::Esc));
        app.handle_key(with(KeyCode::Char('t'), KeyModifiers::CONTROL));
        assert_eq!(app.view.tagged.len(), 2);
        press(&mut app, &[KeyCode::Char('T')]);
        assert!(app.view.tagged.is_empty());
    }

    #[test]
    fn search_reveals_and_repeats() {
        let mut app = app(Config::default());
        press(&mut app, &[KeyCode::Char('/')]);
        for c in "npm".chars() {
            app.handle_key(key(KeyCode::Char(c)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(current_line(&app), "2: server*: \"npm run dev\"");
        press(&mut app, &[KeyCode::Char('n')]);
        assert_eq!(current_line(&app), "0: node*: \"npm run dev\"");
        press(&mut app, &[KeyCode::Char('N')]);
        assert_eq!(current_line(&app), "2: server*: \"npm run dev\"");
    }

    #[test]
    fn filter_prompt_sets_and_clears() {
        let mut app = app(Config::default());
        press(&mut app, &[KeyCode::Char('f')]);
        for c in "status:blocked".chars() {
            app.handle_key(key(KeyCode::Char(c)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.rows().len(), 3);
        press(&mut app, &[KeyCode::Char('f')]);
        app.handle_key(with(KeyCode::Char('u'), KeyModifiers::CONTROL));
        app.handle_key(key(KeyCode::Enter));
        assert!(app.view.filter.is_none());
        assert_eq!(app.rows().len(), 2);
    }

    #[test]
    fn command_runs_for_tagged_or_current() {
        let mut app = app(Config::default());
        press(&mut app, &[KeyCode::Char(':')]);
        assert_eq!(app.prompt_label(PromptKind::Command), "(current) ");
        for c in "workspace rename %% x".chars() {
            app.handle_key(key(KeyCode::Char(c)));
        }
        assert_eq!(
            app.handle_key(key(KeyCode::Enter)),
            Effect::Run {
                command: "workspace rename %% x".into(),
                targets: vec![Target::Workspace("w2".into())],
            }
        );
    }

    #[test]
    fn sort_cycles_and_preview_toggles_like_tmux() {
        let mut app = app(Config::default());
        press(&mut app, &[KeyCode::Char('O')]);
        assert_eq!(app.view.sort, Sort::Name);
        press(&mut app, &[KeyCode::Char('O'), KeyCode::Char('r')]);
        assert_eq!(app.view.sort, Sort::Index);
        assert!(app.view.reversed);
        press(&mut app, &[KeyCode::Char('v')]);
        assert_eq!(app.preview, Preview::Off);
        press(&mut app, &[KeyCode::Char('v')]);
        assert_eq!(app.preview, Preview::Big);
        press(&mut app, &[KeyCode::Char('v')]);
        assert_eq!(app.preview, Preview::Normal);
    }

    #[test]
    fn reorder_moves_tabs_and_workspaces_not_panes() {
        let mut app = app(Config::default());
        assert_eq!(
            app.handle_key(key(KeyCode::Char('K'))),
            Effect::Reorder(Target::Workspace("w2".into()), 0)
        );
        assert_eq!(app.handle_key(key(KeyCode::Char('J'))), Effect::None);
        press(&mut app, &[KeyCode::Char('g')]);
        assert_eq!(
            app.handle_key(key(KeyCode::Char('J'))),
            Effect::Reorder(Target::Workspace("w1".into()), 2)
        );
        press(&mut app, &[KeyCode::Char('H')]);
        assert_eq!(current_line(&app), "1: claude*: \"Claude Code\"");
        assert_eq!(app.handle_key(key(KeyCode::Char('J'))), Effect::None);
    }

    #[test]
    fn rebuilt_tree_keeps_cursor_or_falls_back_to_parent() {
        let mut app = app(Config {
            collapse: crate::config::CollapseSetting::None,
            ..Config::default()
        });
        app.current = Some(Target::Pane("w2:p2".into()));
        let mut smaller = snapshot();
        smaller.panes.retain(|p| p.pane_id != "w2:p2");
        app.replace_tree(Tree::build(&smaller, &commands()));
        assert_eq!(app.current, Some(Target::Tab("w2:t1".into())));
        app.replace_tree(Tree::build(&snapshot(), &commands()));
        assert_eq!(app.current, Some(Target::Tab("w2:t1".into())));
    }

    #[test]
    fn click_selects_and_wheel_moves() {
        let mut app = app(Config::default());
        app.click(0);
        assert_eq!(current_line(&app), "blog: 2 tabs");
        app.scroll(true);
        assert_eq!(current_line(&app), "api: 1 tabs (attached)");
        app.scroll(true);
        assert_eq!(current_line(&app), "blog: 2 tabs");
        app.message = Some("x".into());
        app.handle_key(key(KeyCode::Down));
        assert!(app.message.is_none());
    }

    #[test]
    fn quit_keys() {
        for k in [
            key(KeyCode::Char('q')),
            key(KeyCode::Esc),
            with(KeyCode::Char('g'), KeyModifiers::CONTROL),
        ] {
            assert_eq!(app(Config::default()).handle_key(k), Effect::Quit);
        }
    }
}
