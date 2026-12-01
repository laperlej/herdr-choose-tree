use std::collections::{HashMap, HashSet};

use crate::herdr::{AgentStatus, Snapshot, Target};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Workspace,
    Tab,
    Pane,
}

/// One node: a workspace, a tab or a pane, drawn as tmux draws a session, window or pane.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub target: Target,
    pub kind: Kind,
    /// What tmux draws before the `: `: the session name, window index, pane index.
    pub name: String,
    /// What tmux draws after it, from its default `choose-tree` format.
    pub text: String,
    pub status: AgentStatus,
    pub agent: Option<String>,
    /// herdr's own order, for sorting by index.
    pub index: u32,
    /// The workspace's current tab, or the tab's focused pane (tmux's `*`).
    pub active: bool,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tree {
    pub items: Vec<Item>,
    pub roots: Vec<usize>,
    /// The item for herdr's focused pane, where `H` jumps back to.
    pub focused: Option<usize>,
}

/// tmux sorts by `index`, `name` or `time` (activity). Activity is not tracked yet;
/// a variant goes here once it is, and `O` cycles through it like the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Index,
    Name,
}

impl Sort {
    pub fn label(self) -> &'static str {
        match self {
            Sort::Index => "index",
            Sort::Name => "name",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Sort::Index => Sort::Name,
            Sort::Name => Sort::Index,
        }
    }
}

/// tmux's `f`: a pane stays when it matches every term, and its tab and workspace
/// stay with it. tmux takes a format; herdr has none, so terms are words matched
/// against the row text, or `status:<state>` and `agent:<name>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub text: String,
    terms: Vec<Term>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Term {
    Text(String),
    Status(String),
    Agent(String),
}

impl Filter {
    pub fn parse(text: &str) -> Option<Self> {
        let terms: Vec<Term> = text
            .split_whitespace()
            .map(|word| {
                let lower = word.to_lowercase();
                if let Some(status) = lower.strip_prefix("status:") {
                    Term::Status(status.to_string())
                } else if let Some(agent) = lower.strip_prefix("agent:") {
                    Term::Agent(agent.to_string())
                } else {
                    Term::Text(lower)
                }
            })
            .collect();
        (!terms.is_empty()).then(|| Self {
            text: text.trim().to_string(),
            terms,
        })
    }

    fn matches_pane(&self, tree: &Tree, pane: usize) -> bool {
        let item = &tree.items[pane];
        let haystack = tree.path_text(pane).to_lowercase();
        self.terms.iter().all(|term| match term {
            Term::Text(word) => haystack.contains(word),
            Term::Status(status) => status_name(item.status) == status,
            Term::Agent(agent) => item
                .agent
                .as_deref()
                .is_some_and(|a| a.to_lowercase().contains(agent)),
        })
    }
}

pub fn status_name(status: AgentStatus) -> &'static str {
    match status {
        AgentStatus::Idle => "idle",
        AgentStatus::Working => "working",
        AgentStatus::Blocked => "blocked",
        AgentStatus::Done => "done",
        AgentStatus::Unknown => "unknown",
    }
}

/// How the tree is looked at: kept by id so it survives the tree being rebuilt.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub expanded: HashSet<Target>,
    pub tagged: HashSet<Target>,
    pub sort: Sort,
    pub reversed: bool,
    pub filter: Option<Filter>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            expanded: HashSet::new(),
            tagged: HashSet::new(),
            sort: Sort::Index,
            reversed: false,
            filter: None,
        }
    }
}

/// tmux's `-s` and `-w`: which level starts folded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Collapse {
    Workspaces,
    Tabs,
    None,
}

/// One drawn line of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub item: usize,
    pub depth: usize,
    /// Whether this row is its parent's last child (`└─>` rather than `├─>`).
    pub last: bool,
    /// For each level between the root and this row, whether that ancestor was the
    /// last child, so its rail is blank rather than `│`.
    pub rails: Vec<bool>,
    pub has_children: bool,
}

/// What a tree row says for a pane: tmux's `pane_title`, when it is not just the command.
fn pane_title(label: Option<&str>, terminal_title: Option<&str>, command: &str) -> Option<String> {
    let title = label
        .filter(|l| !l.is_empty())
        .or(terminal_title)
        .map(str::trim)
        .filter(|t| !t.is_empty() && *t != command)?;
    Some(title.to_string())
}

impl Tree {
    /// `commands` maps a pane id to its foreground program; a pane without one shows
    /// its agent, or `?`.
    pub fn build(snapshot: &Snapshot, commands: &HashMap<String, String>) -> Self {
        // herdr lists workspaces and tabs in the order it shows them. A tab keeps its
        // `number` when it moves, so the order comes from the lists, not the numbers.
        let mut tree = Tree::default();
        for (position, workspace) in snapshot.workspaces.iter().enumerate() {
            let tabs: Vec<_> = snapshot
                .tabs
                .iter()
                .filter(|t| t.workspace_id == workspace.workspace_id)
                .collect();
            let attached =
                snapshot.focused_workspace_id.as_deref() == Some(&workspace.workspace_id);
            let workspace_item = tree.push(Item {
                target: Target::Workspace(workspace.workspace_id.clone()),
                kind: Kind::Workspace,
                name: workspace.label.clone(),
                text: format!(
                    "{} tabs{}",
                    tabs.len(),
                    if attached { " (attached)" } else { "" }
                ),
                status: workspace.agent_status,
                agent: None,
                index: position as u32,
                active: attached,
                parent: None,
                children: Vec::new(),
            });
            tree.roots.push(workspace_item);
            for (position, tab) in tabs.into_iter().enumerate() {
                tree.add_tab(snapshot, commands, workspace, tab, position, workspace_item);
            }
        }
        tree.focused = snapshot
            .focused_pane_id
            .as_deref()
            .and_then(|id| tree.find(&Target::Pane(id.to_string())));
        tree
    }

    fn add_tab(
        &mut self,
        snapshot: &Snapshot,
        commands: &HashMap<String, String>,
        workspace: &crate::herdr::Workspace,
        tab: &crate::herdr::Tab,
        position: usize,
        parent: usize,
    ) {
        let panes: Vec<_> = snapshot
            .panes
            .iter()
            .filter(|p| p.tab_id == tab.tab_id)
            .collect();
        let layout = snapshot.layouts.iter().find(|l| l.tab_id == tab.tab_id);
        let active_pane = layout.and_then(|l| l.focused_pane_id.as_deref());
        let command_of = |pane: &crate::herdr::Pane| {
            commands
                .get(&pane.pane_id)
                .cloned()
                .or_else(|| pane.agent.clone())
                .unwrap_or_else(|| "?".to_string())
        };
        // tmux's window_name follows the running program unless the window was named;
        // a herdr tab nobody named is labelled with its number.
        let window_name = if tab.label.is_empty() || tab.label == tab.number.to_string() {
            panes
                .iter()
                .find(|p| Some(p.pane_id.as_str()) == active_pane)
                .or(panes.first())
                .map(|p| command_of(p))
                .unwrap_or_else(|| tab.label.clone())
        } else {
            tab.label.clone()
        };
        let mut flags = String::new();
        let tab_active = workspace.active_tab_id.as_deref() == Some(&tab.tab_id);
        if tab_active {
            flags.push('*');
        }
        if layout.is_some_and(|l| l.zoomed) {
            flags.push('Z');
        }
        let single_title = match panes.as_slice() {
            [only] => pane_title(
                only.label.as_deref(),
                only.terminal_title_stripped.as_deref(),
                &command_of(only),
            ),
            _ => None,
        };
        let text = match single_title {
            Some(title) => format!("{window_name}{flags}: \"{title}\""),
            None => format!("{window_name}{flags}"),
        };
        let tab_item = self.push(Item {
            target: Target::Tab(tab.tab_id.clone()),
            kind: Kind::Tab,
            name: (position + 1).to_string(),
            text,
            status: tab.agent_status,
            agent: None,
            index: position as u32,
            active: tab_active,
            parent: Some(parent),
            children: Vec::new(),
        });
        for (index, pane) in panes.iter().enumerate() {
            let command = command_of(pane);
            let is_active = Some(pane.pane_id.as_str()) == active_pane;
            let active = if is_active { "*" } else { "" };
            let text = match pane_title(
                pane.label.as_deref(),
                pane.terminal_title_stripped.as_deref(),
                &command,
            ) {
                Some(title) => format!("{command}{active}: \"{title}\""),
                None => format!("{command}{active}"),
            };
            self.push(Item {
                target: Target::Pane(pane.pane_id.clone()),
                kind: Kind::Pane,
                name: index.to_string(),
                text,
                status: pane.agent_status,
                agent: pane.agent.clone(),
                index: index as u32,
                active: is_active,
                parent: Some(tab_item),
                children: Vec::new(),
            });
        }
    }

    fn push(&mut self, item: Item) -> usize {
        let index = self.items.len();
        if let Some(parent) = item.parent {
            self.items[parent].children.push(index);
        }
        self.items.push(item);
        index
    }

    pub fn find(&self, target: &Target) -> Option<usize> {
        self.items.iter().position(|item| &item.target == target)
    }

    /// The workspace, tab and pane text of an item, for search and filter.
    pub fn path_text(&self, item: usize) -> String {
        let mut parts = Vec::new();
        let mut at = Some(item);
        while let Some(i) = at {
            let node = &self.items[i];
            parts.push(format!("{} {}", node.name, node.text));
            at = node.parent;
        }
        parts.reverse();
        parts.join(" ")
    }

    /// The items `filter` keeps, or `None` when it would keep nothing, which tmux
    /// treats as no filter at all.
    pub fn kept(&self, filter: Option<&Filter>) -> Option<HashSet<usize>> {
        let filter = filter?;
        let mut kept = HashSet::new();
        for (i, item) in self.items.iter().enumerate() {
            if item.kind == Kind::Pane && filter.matches_pane(self, i) {
                let mut at = Some(i);
                while let Some(a) = at {
                    kept.insert(a);
                    at = self.items[a].parent;
                }
            }
        }
        (!kept.is_empty()).then_some(kept)
    }

    pub fn initial_view(&self, collapse: Collapse) -> View {
        let mut view = View::default();
        for item in &self.items {
            let open = match (collapse, item.kind) {
                (_, Kind::Pane) => false,
                (Collapse::Workspaces, _) => false,
                (Collapse::Tabs, Kind::Workspace) => true,
                (Collapse::Tabs, Kind::Tab) => false,
                (Collapse::None, _) => true,
            };
            if open {
                view.expanded.insert(item.target.clone());
            }
        }
        view
    }

    /// Where the cursor starts: the focused workspace, tab or pane, at the level the
    /// collapse leaves showing, as tmux starts on the current session, window or pane.
    pub fn initial_cursor(&self, collapse: Collapse) -> Option<Target> {
        let pane = self.focused?;
        let tab = self.items[pane].parent?;
        let workspace = self.items[tab].parent?;
        let item = match collapse {
            Collapse::Workspaces => workspace,
            Collapse::Tabs => tab,
            Collapse::None => pane,
        };
        Some(self.items[item].target.clone())
    }

    fn sorted(&self, children: &[usize], view: &View) -> Vec<usize> {
        let mut sorted = children.to_vec();
        match view.sort {
            Sort::Index => sorted.sort_by_key(|&c| self.items[c].index),
            Sort::Name => sorted.sort_by(|&a, &b| {
                self.items[a]
                    .name
                    .to_lowercase()
                    .cmp(&self.items[b].name.to_lowercase())
                    .then(self.items[a].index.cmp(&self.items[b].index))
            }),
        }
        if view.reversed {
            sorted.reverse();
        }
        sorted
    }

    /// The lines to draw, in order. A filter that keeps something shows every match
    /// unfolded, as tmux does.
    pub fn rows(&self, view: &View) -> Vec<Row> {
        let kept = self.kept(view.filter.as_ref());
        let mut rows = Vec::new();
        let roots: Vec<usize> = self
            .sorted(&self.roots, view)
            .into_iter()
            .filter(|r| kept.as_ref().is_none_or(|k| k.contains(r)))
            .collect();
        let count = roots.len();
        for (i, root) in roots.into_iter().enumerate() {
            self.push_rows(root, 0, i + 1 == count, &[], view, kept.as_ref(), &mut rows);
        }
        rows
    }

    #[allow(clippy::too_many_arguments)]
    fn push_rows(
        &self,
        item: usize,
        depth: usize,
        last: bool,
        rails: &[bool],
        view: &View,
        kept: Option<&HashSet<usize>>,
        rows: &mut Vec<Row>,
    ) {
        let children: Vec<usize> = self
            .sorted(&self.items[item].children, view)
            .into_iter()
            .filter(|c| kept.is_none_or(|k| k.contains(c)))
            .collect();
        rows.push(Row {
            item,
            depth,
            last,
            rails: rails.to_vec(),
            has_children: !children.is_empty(),
        });
        let open = kept.is_some() || view.expanded.contains(&self.items[item].target);
        if !open {
            return;
        }
        let mut child_rails = rails.to_vec();
        if depth > 0 {
            child_rails.push(last);
        }
        let count = children.len();
        for (i, child) in children.into_iter().enumerate() {
            self.push_rows(
                child,
                depth + 1,
                i + 1 == count,
                &child_rails,
                view,
                kept,
                rows,
            );
        }
    }

    pub fn pane_ids(&self) -> Vec<String> {
        self.items
            .iter()
            .filter(|i| i.kind == Kind::Pane)
            .map(|i| i.target.id().to_string())
            .collect()
    }

    /// The pane a tab shows: its focused one, else its first.
    pub fn shown_pane(&self, tab: usize) -> Option<usize> {
        let children = &self.items[tab].children;
        children
            .iter()
            .copied()
            .find(|&c| self.items[c].active)
            .or(children.first().copied())
    }
}

/// Capitals that are tree commands (`G`, `H`, `J`, `K`, `N`, `O`, `T`, `X`), so the
/// `upper` labels skip them.
const UPPER_LABELS: &str = "ABCDEFILMPQRSUVWYZ";

/// tmux's default key for line `index`: `0`-`9`, then `M-a` to `M-z`. With `upper`,
/// the letters are the capitals no command uses.
pub fn key_label(index: usize, upper: bool) -> Option<String> {
    if index <= 9 {
        return Some(index.to_string());
    }
    let letter = index - 10;
    if upper {
        UPPER_LABELS.chars().nth(letter).map(String::from)
    } else {
        (letter < 26).then(|| format!("M-{}", (b'a' + letter as u8) as char))
    }
}

/// The row a shortcut key picks, the inverse of `key_label`.
pub fn key_index(key: &str, upper: bool) -> Option<usize> {
    (0..10 + 26).find(|&i| key_label(i, upper).as_deref() == Some(key))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::herdr::{Layout, Pane, Tab, Workspace};

    pub fn snapshot() -> Snapshot {
        let workspace = |id: &str, label: &str, number, active: &str| Workspace {
            workspace_id: id.into(),
            label: label.into(),
            number,
            active_tab_id: Some(active.into()),
            agent_status: AgentStatus::Unknown,
        };
        let tab = |id: &str, ws: &str, label: &str, number| Tab {
            tab_id: id.into(),
            workspace_id: ws.into(),
            label: label.into(),
            number,
            agent_status: AgentStatus::Unknown,
        };
        let pane = |id: &str, tab: &str, ws: &str, title: &str| Pane {
            pane_id: id.into(),
            tab_id: tab.into(),
            workspace_id: ws.into(),
            label: None,
            terminal_title_stripped: Some(title.into()),
            agent: None,
            agent_status: AgentStatus::Unknown,
        };
        let mut agent = pane("w2:p2", "w2:t1", "w2", "Claude Code");
        agent.agent = Some("claude".into());
        agent.agent_status = AgentStatus::Blocked;
        // herdr rolls an agent's state up to its tab and workspace.
        let mut api = workspace("w2", "api", 2, "w2:t1");
        api.agent_status = AgentStatus::Blocked;
        let mut api_tab = tab("w2:t1", "w2", "1", 1);
        api_tab.agent_status = AgentStatus::Blocked;
        Snapshot {
            workspaces: vec![workspace("w1", "blog", 1, "w1:t2"), api],
            tabs: vec![
                tab("w1:t1", "w1", "1", 1),
                tab("w1:t2", "w1", "server", 2),
                api_tab,
            ],
            panes: vec![
                pane("w1:p1", "w1:t1", "w1", "~/blog"),
                pane("w1:p2", "w1:t2", "w1", "npm run dev"),
                pane("w2:p1", "w2:t1", "w2", "zsh"),
                agent,
            ],
            layouts: vec![
                Layout {
                    tab_id: "w1:t2".into(),
                    focused_pane_id: Some("w1:p2".into()),
                    zoomed: false,
                },
                Layout {
                    tab_id: "w2:t1".into(),
                    focused_pane_id: Some("w2:p2".into()),
                    zoomed: true,
                },
            ],
            focused_workspace_id: Some("w2".into()),
            focused_tab_id: Some("w2:t1".into()),
            focused_pane_id: Some("w2:p2".into()),
        }
    }

    pub fn commands() -> HashMap<String, String> {
        [
            ("w1:p1", "zsh"),
            ("w1:p2", "node"),
            ("w2:p1", "zsh"),
            ("w2:p2", "claude"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    fn lines(tree: &Tree, view: &View) -> Vec<String> {
        tree.rows(view)
            .iter()
            .map(|r| {
                let item = &tree.items[r.item];
                format!("{}{}: {}", "  ".repeat(r.depth), item.name, item.text)
            })
            .collect()
    }

    #[test]
    fn formats_rows_like_tmux() {
        let tree = Tree::build(&snapshot(), &commands());
        let view = tree.initial_view(Collapse::None);
        assert_eq!(
            lines(&tree, &view),
            vec![
                "blog: 2 tabs",
                "  1: zsh: \"~/blog\"",
                "    0: zsh: \"~/blog\"",
                "  2: server*: \"npm run dev\"",
                "    0: node*: \"npm run dev\"",
                "api: 1 tabs (attached)",
                "  1: claude*Z",
                "    0: zsh",
                "    1: claude*: \"Claude Code\"",
            ]
        );
    }

    #[test]
    fn collapse_levels_and_starting_row() {
        let tree = Tree::build(&snapshot(), &commands());
        assert_eq!(tree.rows(&tree.initial_view(Collapse::Workspaces)).len(), 2);
        assert_eq!(tree.rows(&tree.initial_view(Collapse::Tabs)).len(), 5);
        assert_eq!(
            tree.initial_cursor(Collapse::Workspaces),
            Some(Target::Workspace("w2".into()))
        );
        assert_eq!(
            tree.initial_cursor(Collapse::Tabs),
            Some(Target::Tab("w2:t1".into()))
        );
        assert_eq!(
            tree.initial_cursor(Collapse::None),
            Some(Target::Pane("w2:p2".into()))
        );
    }

    #[test]
    fn rails_and_last_child() {
        let tree = Tree::build(&snapshot(), &commands());
        let rows = tree.rows(&tree.initial_view(Collapse::None));
        let row = |i: usize| {
            (
                rows[i].depth,
                rows[i].last,
                rows[i].rails.clone(),
                rows[i].has_children,
            )
        };
        assert_eq!(row(0), (0, false, vec![], true));
        assert_eq!(row(1), (1, false, vec![], true));
        assert_eq!(row(2), (2, true, vec![false], false));
        assert_eq!(row(4), (2, true, vec![true], false));
    }

    #[test]
    fn sorts_by_name_and_reverses() {
        let tree = Tree::build(&snapshot(), &commands());
        let mut view = tree.initial_view(Collapse::Workspaces);
        view.sort = Sort::Name;
        assert_eq!(
            lines(&tree, &view),
            vec!["api: 1 tabs (attached)", "blog: 2 tabs"]
        );
        view.reversed = true;
        assert_eq!(
            lines(&tree, &view),
            vec!["blog: 2 tabs", "api: 1 tabs (attached)"]
        );
    }

    #[test]
    fn filter_keeps_matching_panes_unfolded() {
        let tree = Tree::build(&snapshot(), &commands());
        let mut view = tree.initial_view(Collapse::Workspaces);
        view.filter = Filter::parse("status:blocked");
        assert_eq!(
            lines(&tree, &view),
            vec![
                "api: 1 tabs (attached)",
                "  1: claude*Z",
                "    1: claude*: \"Claude Code\""
            ]
        );
        view.filter = Filter::parse("blog npm");
        assert_eq!(lines(&tree, &view).len(), 3);
        view.filter = Filter::parse("agent:claude");
        assert_eq!(lines(&tree, &view).len(), 3);
    }

    #[test]
    fn filter_matching_nothing_is_ignored() {
        let tree = Tree::build(&snapshot(), &commands());
        let mut view = tree.initial_view(Collapse::Workspaces);
        view.filter = Filter::parse("nothing-matches-this");
        assert_eq!(lines(&tree, &view).len(), 2);
        assert!(tree.kept(view.filter.as_ref()).is_none());
        assert!(Filter::parse("   ").is_none());
    }

    #[test]
    fn key_labels_follow_tmux() {
        assert_eq!(key_label(0, false).as_deref(), Some("0"));
        assert_eq!(key_label(9, false).as_deref(), Some("9"));
        assert_eq!(key_label(10, false).as_deref(), Some("M-a"));
        assert_eq!(key_label(35, false).as_deref(), Some("M-z"));
        assert_eq!(key_label(10, true).as_deref(), Some("A"));
        assert_eq!(key_label(16, true).as_deref(), Some("I"));
        assert_eq!(key_label(27, true).as_deref(), Some("Z"));
        assert_eq!(key_label(28, true), None);
        assert_eq!(key_label(36, false), None);
        assert_eq!(key_index("M-c", false), Some(12));
        assert_eq!(key_index("G", true), None);
        assert_eq!(key_index("7", true), Some(7));
    }

    #[test]
    fn lists_pane_ids_in_tree_order() {
        let tree = Tree::build(&snapshot(), &commands());
        assert_eq!(tree.pane_ids(), ["w1:p1", "w1:p2", "w2:p1", "w2:p2"]);
    }

    #[test]
    fn pane_title_skips_empty_and_command() {
        assert_eq!(pane_title(None, Some("zsh"), "zsh"), None);
        assert_eq!(
            pane_title(Some(""), Some(" vim "), "zsh").as_deref(),
            Some("vim")
        );
        assert_eq!(
            pane_title(Some("logs"), Some("x"), "zsh").as_deref(),
            Some("logs")
        );
    }
}
