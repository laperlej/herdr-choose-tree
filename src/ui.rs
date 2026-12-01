use std::collections::HashMap;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Widget};
use ratatui::Frame;

use crate::app::{App, Mode, Preview};
use crate::herdr::AgentStatus;
use crate::tree::{self, Kind, Row};

/// tmux's `mode-style` (the selected line) and `display-panes-colour` /
/// `display-panes-active-colour` (the preview labels), at their defaults.
const SELECTED: Style = Style::new().bg(Color::Yellow).fg(Color::Black);
const LABEL: Color = Color::Blue;
const ACTIVE_LABEL: Color = Color::Red;
/// Narrowest preview tmux puts side by side before scrolling them.
const MIN_PREVIEW_WIDTH: u16 = 24;

/// Screens of the panes the preview shows, by pane id, already parsed from ANSI.
pub type Screens = HashMap<String, Text<'static>>;

/// The panes the preview of the current row needs, so the caller can read them.
pub fn wanted_screens(app: &App) -> Vec<String> {
    if app.preview == Preview::Off {
        return Vec::new();
    }
    let Some(item) = app.current_item() else {
        return Vec::new();
    };
    previews(app, item)
        .into_iter()
        .map(|p| app.tree.items[p.pane].target.id().to_string())
        .collect()
}

/// How tall the list is, as tmux's mode tree sizes it.
fn list_height(preview: Preview, height: u16, lines: usize) -> u16 {
    let lines = lines as u16;
    let mut list = match preview {
        Preview::Normal => {
            let mut h = height / 3 * 2;
            if h > lines {
                h = height / 2;
            }
            if h < 10 {
                h = height;
            }
            h
        }
        Preview::Big => (height / 4).min(lines).max(2),
        Preview::Off => height,
    };
    if height.saturating_sub(list) < 2 {
        list = height;
    }
    list
}

pub fn render(frame: &mut Frame, app: &mut App, screens: &Screens) {
    let area = frame.area();
    let rows = app.rows();
    let height = list_height(app.preview, area.height, rows.len());
    app.page = height as usize;
    app.scroll_into_view(&rows);
    let list = Rect::new(area.x, area.y, area.width, height);
    render_list(frame.buffer_mut(), list, app, &rows);
    let preview_room = area.height - height;
    if preview_room > 4 && area.width > 4 {
        let box_area = Rect::new(area.x, area.y + height, area.width, preview_room);
        render_preview(frame.buffer_mut(), box_area, app, screens);
    }
    render_prompt(frame, area, app);
}

fn badge(status: AgentStatus) -> Option<(&'static str, &'static str, Color)> {
    match status {
        AgentStatus::Blocked => Some(("●", "blocked", Color::Red)),
        AgentStatus::Working => Some(("●", "working", Color::Yellow)),
        AgentStatus::Done => Some(("●", "done", Color::Cyan)),
        AgentStatus::Idle => Some(("○", "idle", Color::Green)),
        AgentStatus::Unknown => None,
    }
}

/// The tree drawing in front of a name: rails, the `├─>`/`└─>` branch, and the
/// `+`/`-` fold marker, as tmux's mode tree draws them.
fn prefix(row: &Row, expanded: bool) -> String {
    let mut start = String::new();
    if row.depth > 0 {
        for &ancestor_last in &row.rails {
            start.push_str(if ancestor_last { "    " } else { "│   " });
        }
        start.push_str(if row.last { "└─> " } else { "├─> " });
    }
    start.push_str(match (row.has_children, expanded) {
        (false, _) => "  ",
        (true, true) => "- ",
        (true, false) => "+ ",
    });
    start
}

fn render_list(buf: &mut Buffer, area: Rect, app: &App, rows: &[Row]) {
    let current = app.current_index(rows);
    let upper = app.upper_keys();
    let key_width = rows
        .iter()
        .enumerate()
        .filter_map(|(i, _)| tree::key_label(i, upper))
        .map(|k| k.len())
        .max()
        .unwrap_or(0)
        + 3;
    let mut align: HashMap<usize, usize> = HashMap::new();
    for row in rows {
        if row.depth > 0 {
            let width = app.tree.items[row.item].name.chars().count();
            let entry = align.entry(row.depth).or_insert(0);
            *entry = (*entry).max(width);
        }
    }
    for (line, (index, row)) in rows
        .iter()
        .enumerate()
        .skip(app.offset)
        .take(area.height as usize)
        .enumerate()
    {
        let item = &app.tree.items[row.item];
        let key = tree::key_label(index, upper)
            .map(|k| format!("({k})"))
            .unwrap_or_default();
        let expanded = app.view.filter.is_some() && !app.has_filter_without_matches()
            || app.view.expanded.contains(&item.target);
        let start = prefix(row, expanded);
        let width = align.get(&row.depth).copied().unwrap_or(0);
        let tagged = app.is_tagged(row.item);
        let head = format!(
            "{key:<key_width$}{start}{name:<width$}{tag}: ",
            name = item.name,
            tag = if tagged { "*" } else { "" },
        );
        let selected = index == current;
        let mut base = if selected { SELECTED } else { Style::new() };
        if tagged {
            base = base.add_modifier(Modifier::BOLD);
        }
        let mut spans = vec![
            Span::styled(head, base),
            Span::styled(item.text.clone(), base),
        ];
        if let Some((glyph, word, color)) = badge(item.status) {
            let used: usize = spans.iter().map(Span::width).sum();
            let tail = format!("{glyph} {word} ");
            let gap = (area.width as usize).saturating_sub(used + tail.chars().count());
            if gap > 0 {
                spans.push(Span::styled(" ".repeat(gap), base));
                let dot = if selected {
                    base.fg(color)
                } else {
                    Style::new().fg(color)
                };
                spans.push(Span::styled(format!("{glyph} "), dot));
                let dim = if selected {
                    base
                } else {
                    Style::new().fg(Color::DarkGray)
                };
                spans.push(Span::styled(format!("{word} "), dim));
            }
        }
        let row_area = Rect::new(area.x, area.y + line as u16, area.width, 1);
        let line = Line::from(spans);
        let line = if selected { line.style(SELECTED) } else { line };
        line.render(row_area, buf);
    }
}

struct PreviewPane {
    pane: usize,
    label: Option<String>,
    active: bool,
}

/// What tmux previews for a row: every window of a session (each showing its
/// active pane), every pane of a window, or the pane itself.
fn previews(app: &App, item: usize) -> Vec<PreviewPane> {
    let tree = &app.tree;
    let node = &tree.items[item];
    match node.kind {
        Kind::Workspace => node
            .children
            .iter()
            .filter_map(|&tab| {
                let pane = tree.shown_pane(tab)?;
                let tab_node = &tree.items[tab];
                let name = tab_node
                    .text
                    .split(['*', 'Z', ':'])
                    .next()
                    .unwrap_or_default();
                Some(PreviewPane {
                    pane,
                    label: Some(format!(" {}:{} ", tab_node.name, name)),
                    active: tab_node.active,
                })
            })
            .collect(),
        Kind::Tab => node
            .children
            .iter()
            .map(|&pane| PreviewPane {
                pane,
                label: Some(format!(" {} ", tree.items[pane].name)),
                active: tree.items[pane].active,
            })
            .collect(),
        Kind::Pane => vec![PreviewPane {
            pane: item,
            label: None,
            active: true,
        }],
    }
}

fn render_preview(buf: &mut Buffer, area: Rect, app: &mut App, screens: &Screens) {
    let Some(item) = app.current_item() else {
        return;
    };
    let node = &app.tree.items[item];
    let mut title = format!(
        " {} (sort: {}{})",
        node.name,
        app.view.sort.label(),
        if app.view.reversed { ", reversed" } else { "" }
    );
    if app.view.filter.is_some() {
        title.push_str(if app.has_filter_without_matches() {
            " (filter: no matches) "
        } else {
            " (filter: active) "
        });
    } else {
        title.push(' ');
    }
    let block = Block::default().borders(Borders::ALL).title(title);
    let inner = block.inner(area);
    block.render(area, buf);
    let panes = previews(app, item);
    draw_side_by_side(buf, inner, &panes, app, screens);
}

/// tmux's `window_tree_draw_session` / `_window`: previews side by side, at least 24
/// columns each, scrolled with `<` and `>` around the current one.
fn draw_side_by_side(
    buf: &mut Buffer,
    area: Rect,
    panes: &[PreviewPane],
    app: &mut App,
    screens: &Screens,
) {
    let total = panes.len() as i32;
    if total == 0 || area.width == 0 || area.height == 0 {
        return;
    }
    let visible = if area.width / total as u16 >= MIN_PREVIEW_WIDTH {
        total
    } else {
        (area.width / MIN_PREVIEW_WIDTH).max(1) as i32
    };
    let current = panes.iter().position(|p| p.active).unwrap_or(0) as i32;
    let mut start = if current < visible {
        0
    } else if current >= total - visible {
        total - visible
    } else {
        current - visible / 2
    };
    app.preview_offset = app.preview_offset.clamp(-start, total - (start + visible));
    start += app.preview_offset;
    let end = start + visible;
    let (mut left, mut right) = (start != 0, end != total);
    if (left && right && area.width <= 6) || ((left || right) && area.width <= 3) {
        left = false;
        right = false;
    }
    let arrows = (left as u16 + right as u16) * 3;
    let each = (area.width - arrows) / visible as u16;
    let remaining = (area.width - arrows) - each * visible as u16;
    if each == 0 {
        return;
    }
    let mid = area.y + area.height / 2;
    if left {
        buf.set_string(area.x, mid, "<", Style::new());
        vline(buf, area.x + 2, area.y, area.height);
    }
    if right {
        buf.set_string(area.x + area.width - 1, mid, ">", Style::new());
        vline(buf, area.x + area.width - 3, area.y, area.height);
    }
    let base = area.x + if left { 3 } else { 0 };
    for (i, pane) in panes[start as usize..end as usize].iter().enumerate() {
        let last = i as i32 == visible - 1;
        let width = if last { each + remaining } else { each - 1 };
        let x = base + i as u16 * each;
        let cell = Rect::new(x, area.y, width, area.height);
        let id = app.tree.items[pane.pane].target.id();
        draw_screen(buf, cell, screens.get(id));
        if let Some(label) = &pane.label {
            draw_label(
                buf,
                cell,
                label,
                if pane.active { ACTIVE_LABEL } else { LABEL },
            );
        }
        if !last {
            vline(buf, x + width, area.y, area.height);
        }
    }
}

fn vline(buf: &mut Buffer, x: u16, y: u16, height: u16) {
    for dy in 0..height {
        buf.set_string(x, y + dy, "│", Style::new());
    }
}

/// tmux's preview shows the part of a screen where its cursor is; herdr does not
/// report the cursor, so this shows the bottom of what the screen holds, where the
/// prompt usually is.
fn draw_screen(buf: &mut Buffer, area: Rect, screen: Option<&Text<'static>>) {
    let Some(screen) = screen else {
        return;
    };
    let mut lines: Vec<Line> = screen.lines.clone();
    while lines.last().is_some_and(|l| l.width() == 0) {
        lines.pop();
    }
    let skip = lines.len().saturating_sub(area.height as usize);
    let shown: Vec<Line> = lines.into_iter().skip(skip).collect();
    Clear.render(area, buf);
    Paragraph::new(Text::from(shown)).render(area, buf);
}

/// tmux's `window_tree_draw_label`: the label in a small box in the middle.
fn draw_label(buf: &mut Buffer, area: Rect, label: &str, color: Color) {
    let len = label.chars().count() as u16;
    if area.width == 0 || area.height == 1 || len > area.width {
        return;
    }
    let ox = (area.width - len).div_ceil(2);
    let oy = area.height.div_ceil(2);
    if ox > 1 && ox + len < area.width - 1 && area.height >= 3 {
        let frame = Rect::new(area.x + ox - 1, area.y + oy - 1, len + 2, 3);
        Clear.render(frame, buf);
        Block::default().borders(Borders::ALL).render(frame, buf);
    }
    buf.set_string(area.x + ox, area.y + oy, label, Style::new().fg(color));
}

fn render_prompt(frame: &mut Frame, area: Rect, app: &App) {
    let text = match &app.mode {
        Mode::Normal => match &app.message {
            Some(message) => message.clone(),
            None => return,
        },
        Mode::Prompt { kind, input } => format!("{}{}", app.prompt_label(*kind), input),
        Mode::Confirm { question, .. } => question.clone(),
    };
    let row = Rect::new(
        area.x,
        area.y + area.height.saturating_sub(1),
        area.width,
        1,
    );
    let line = Line::from(text.clone()).style(SELECTED);
    frame.render_widget(Clear, row);
    frame.render_widget(line, row);
    if matches!(app.mode, Mode::Prompt { .. }) {
        let x = (text.chars().count() as u16).min(area.width.saturating_sub(1));
        frame.set_cursor_position((area.x + x, row.y));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{CollapseSetting, Config};
    use crate::tree::tests::{commands, snapshot};
    use crate::tree::Tree;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn draw(app: &mut App, screens: &Screens, width: u16, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| render(frame, app, screens)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    fn app(collapse: CollapseSetting) -> App {
        App::new(
            Tree::build(&snapshot(), &commands()),
            &Config {
                collapse,
                ..Config::default()
            },
        )
    }

    #[test]
    fn list_lines_read_like_tmux() {
        let mut app = app(CollapseSetting::None);
        app.preview = Preview::Off;
        let lines = draw(&mut app, &Screens::new(), 70, 9);
        assert_eq!(lines[0], "(0) - blog: 2 tabs");
        assert_eq!(lines[1], "(1) ├─> - 1: zsh: \"~/blog\"");
        assert_eq!(lines[2], "(2) │   └─>   0: zsh: \"~/blog\"");
        assert_eq!(lines[3], "(3) └─> - 2: server*: \"npm run dev\"");
        assert_eq!(lines[4], "(4)     └─>   0: node*: \"npm run dev\"");
        for (line, start) in [
            (5, "(5) - api: 1 tabs (attached) "),
            (8, "(8)     └─>   1: claude*: \"Claude Code\" "),
        ] {
            assert!(lines[line].starts_with(start), "{:?}", lines[line]);
            assert!(lines[line].ends_with("● blocked"), "{:?}", lines[line]);
            assert_eq!(lines[line].chars().count(), 69);
        }
        assert!(
            lines[6].starts_with("(6) └─> - 1: claude*Z "),
            "{:?}",
            lines[6]
        );
        assert!(
            lines[7].starts_with("(7)     ├─>   0: zsh"),
            "{:?}",
            lines[7]
        );
    }

    #[test]
    fn folded_rows_show_plus() {
        let mut app = app(CollapseSetting::Workspaces);
        app.preview = Preview::Off;
        let lines = draw(&mut app, &Screens::new(), 40, 4);
        assert_eq!(lines[0], "(0) + blog: 2 tabs");
    }

    #[test]
    fn preview_box_titles_the_row_and_labels_each_tab() {
        let mut app = app(CollapseSetting::Workspaces);
        let mut screens = Screens::new();
        screens.insert("w2:p2".into(), Text::from("claude prompt here"));
        let lines = draw(&mut app, &screens, 60, 20);
        let title = lines
            .iter()
            .position(|l| l.contains(" api (sort: index) "))
            .expect("preview title");
        assert!(lines[title].starts_with('┌'));
        assert!(lines.iter().any(|l| l.contains("claude prompt here")));
        assert!(lines.iter().any(|l| l.contains(" 1:claude ")));
    }

    #[test]
    fn many_previews_scroll_with_arrows() {
        let mut app = app(CollapseSetting::Tabs);
        app.current = Some(crate::herdr::Target::Tab("w2:t1".into()));
        let lines = draw(&mut app, &Screens::new(), 40, 24);
        assert!(lines.iter().any(|l| l.contains(">")), "{lines:#?}");
    }

    #[test]
    fn confirm_and_prompt_draw_on_the_last_line() {
        let mut app = app(CollapseSetting::Workspaces);
        app.handle_key(ratatui::crossterm::event::KeyEvent::from(
            ratatui::crossterm::event::KeyCode::Char('x'),
        ));
        let lines = draw(&mut app, &Screens::new(), 40, 12);
        assert_eq!(lines[11], "Kill workspace api? (y/n)");
    }

    #[test]
    fn list_height_follows_tmux() {
        assert_eq!(list_height(Preview::Normal, 30, 50), 20);
        assert_eq!(list_height(Preview::Normal, 30, 5), 15);
        assert_eq!(list_height(Preview::Normal, 12, 5), 12);
        assert_eq!(list_height(Preview::Big, 40, 50), 10);
        assert_eq!(list_height(Preview::Off, 40, 50), 40);
    }
}
