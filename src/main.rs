mod app;
mod config;
mod herdr;
mod tree;
mod ui;

use std::collections::HashMap;
use std::fs::File;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use ansi_to_tui::IntoText;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind, MouseButton, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::Terminal;

use app::{App, Effect};
use config::Config;
use herdr::{Client, Target};
use tree::Tree;
use ui::Screens;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const TREE_ENTRYPOINT: &str = "tree";
/// How often the previews read their panes again; herdr has no event for new output.
const PREVIEW_REFRESH: Duration = Duration::from_millis(300);
const TICK: Duration = Duration::from_millis(50);
/// How often the tree reads herdr again when herdr refuses the event stream.
const POLL: Duration = Duration::from_secs(1);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        None => tree_ui(false),
        Some("--pick") => tree_ui(true),
        Some("--open") => open_popup(),
        Some("--version" | "-V") => {
            println!("herdr-choose-tree {VERSION}");
            Ok(())
        }
        Some(other) => Err(format!(
            "unknown argument {other}\nusage: herdr-choose-tree [--pick | --open | --version]"
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("herdr-choose-tree: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Keybindings can only invoke plugin actions, so the action asks herdr for the popup.
fn open_popup() -> Result<(), String> {
    let plugin_id = std::env::var("HERDR_PLUGIN_ID")
        .map_err(|_| "HERDR_PLUGIN_ID is not set: run this as a herdr plugin action")?;
    Client::from_env()?.open_popup(&plugin_id, TREE_ENTRYPOINT)
}

fn load_tree(client: &Client) -> Result<Tree, String> {
    let snapshot = client.snapshot()?;
    let commands: HashMap<String, String> = snapshot
        .panes
        .iter()
        .filter_map(|p| {
            client
                .foreground_command(&p.pane_id)
                .map(|c| (p.pane_id.clone(), c))
        })
        .collect();
    Ok(Tree::build(&snapshot, &commands))
}

/// `pick` prints the chosen row's id instead of acting on it, for scripts, as the
/// zellij version's `sessionpicker` pipe did.
fn tree_ui(pick: bool) -> Result<(), String> {
    let config_dir = std::env::var_os("HERDR_PLUGIN_CONFIG_DIR").map(PathBuf::from);
    let (config, config_error) = match Config::load(config_dir.as_deref()) {
        Ok(config) => (config, None),
        Err(error) => (Config::default(), Some(error)),
    };
    let client = Client::from_env()?;
    let mut app = App::new(load_tree(&client)?, &config);
    app.message = config_error;
    let mut watcher = Watcher::new(&client, &app.tree);

    let mut terminal = enter_terminal()?;
    let chosen = run(
        &mut terminal,
        &mut app,
        &client,
        &config,
        &mut watcher,
        pick,
    );
    leave_terminal(&mut terminal);
    if let Some(target) = chosen? {
        println!("{}", target.id());
    }
    Ok(())
}

type Screen = Terminal<CrosstermBackend<File>>;

/// The tree draws on the terminal itself rather than stdout, so `--pick` can print
/// the choice to stdout for `$(herdr-choose-tree --pick)`, as fzf does.
#[cfg(unix)]
const TTY: &str = "/dev/tty";
#[cfg(windows)]
const TTY: &str = "CONOUT$";

fn enter_terminal() -> Result<Screen, String> {
    let mut tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(TTY)
        .map_err(|e| format!("{TTY}: {e}"))?;
    enable_raw_mode().map_err(|e| e.to_string())?;
    execute!(tty, EnterAlternateScreen, EnableMouseCapture).map_err(|e| e.to_string())?;
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        if let Ok(mut tty) = std::fs::OpenOptions::new().write(true).open(TTY) {
            let _ = execute!(tty, DisableMouseCapture, LeaveAlternateScreen);
        }
        hook(info);
    }));
    Terminal::new(CrosstermBackend::new(tty)).map_err(|e| e.to_string())
}

fn leave_terminal(terminal: &mut Screen) {
    let _ = disable_raw_mode();
    let _ = execute!(
        terminal.backend_mut(),
        DisableMouseCapture,
        LeaveAlternateScreen
    );
    let _ = terminal.show_cursor();
}

fn read_screens(client: &Client, app: &App) -> Screens {
    ui::wanted_screens(app)
        .into_iter()
        .filter_map(|id| {
            let raw = client.screen(&id).ok()?;
            let text = raw.into_text().ok()?;
            Some((id, text))
        })
        .collect()
}

/// Runs until the person quits or chooses; returns the choice only in `pick` mode.
fn run(
    terminal: &mut Screen,
    app: &mut App,
    client: &Client,
    config: &Config,
    watcher: &mut Watcher,
    pick: bool,
) -> Result<Option<Target>, String> {
    let mut screens = read_screens(client, app);
    let mut read_at = Instant::now();
    let mut shown_item = app.current_item();
    loop {
        if watcher.changed() {
            if let Ok(tree) = load_tree(client) {
                app.replace_tree(tree);
                watcher.follow(client, &app.tree);
            }
        }
        if read_at.elapsed() >= PREVIEW_REFRESH || app.current_item() != shown_item {
            screens = read_screens(client, app);
            read_at = Instant::now();
            shown_item = app.current_item();
        }
        terminal
            .draw(|frame| ui::render(frame, app, &screens))
            .map_err(|e| e.to_string())?;
        if !event::poll(TICK).map_err(|e| e.to_string())? {
            continue;
        }
        let effect = match event::read().map_err(|e| e.to_string())? {
            Event::Key(key) if key.kind == KeyEventKind::Press => app.handle_key(key),
            Event::Mouse(mouse) => {
                match mouse.kind {
                    MouseEventKind::ScrollDown => app.scroll(true),
                    MouseEventKind::ScrollUp => app.scroll(false),
                    MouseEventKind::Down(MouseButton::Left) if (mouse.row as usize) < app.page => {
                        app.click(mouse.row as usize);
                    }
                    _ => {}
                }
                Effect::None
            }
            _ => Effect::None,
        };
        match effect {
            Effect::None => {}
            Effect::Quit => return Ok(None),
            Effect::Choose(target) if pick => return Ok(Some(target)),
            Effect::Choose(target) => {
                let result = match &config.template {
                    Some(template) => run_herdr(template, &target),
                    None => client.focus(&target),
                };
                match result {
                    Ok(()) => return Ok(None),
                    Err(error) => app.message = Some(error),
                }
            }
            Effect::Close(targets) => {
                for target in &targets {
                    if let Err(error) = client.close(target) {
                        app.message = Some(error);
                        break;
                    }
                }
                refresh(app, client);
            }
            Effect::Reorder(target, index) => {
                if let Err(error) = client.reorder(&target, index) {
                    app.message = Some(error);
                }
                refresh(app, client);
            }
            Effect::Run { command, targets } => {
                for target in &targets {
                    if let Err(error) = run_herdr(&command, target) {
                        app.message = Some(error);
                        break;
                    }
                }
                refresh(app, client);
            }
        }
    }
}

/// Keeps the tree in step with herdr: events when herdr streams them, a poll when it
/// refuses. Agent state is streamed per pane, so a new set of panes needs a new stream.
struct Watcher {
    events: Option<Receiver<()>>,
    panes: Vec<String>,
    polled: Instant,
}

impl Watcher {
    fn new(client: &Client, tree: &Tree) -> Self {
        let panes = tree.pane_ids();
        Self {
            events: client.watch(&panes).ok(),
            panes,
            polled: Instant::now(),
        }
    }

    fn changed(&mut self) -> bool {
        match &self.events {
            Some(events) => events.try_iter().count() > 0,
            None if self.polled.elapsed() >= POLL => {
                self.polled = Instant::now();
                true
            }
            None => false,
        }
    }

    fn follow(&mut self, client: &Client, tree: &Tree) {
        let panes = tree.pane_ids();
        if panes != self.panes {
            self.events = client.watch(&panes).ok();
            self.panes = panes;
        }
    }
}

fn refresh(app: &mut App, client: &Client) {
    match load_tree(client) {
        Ok(tree) => app.replace_tree(tree),
        Err(error) => app.message = Some(error),
    }
}

/// Runs a herdr command line with `%%` replaced by the row's id, as tmux runs a
/// template with `%%` replaced by its target.
fn run_herdr(command: &str, target: &Target) -> Result<(), String> {
    let herdr = std::env::var("HERDR_BIN_PATH").unwrap_or_else(|_| "herdr".to_string());
    let line = command.replace("%%", target.id());
    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("\"$0\" {line}"))
        .arg(&herdr)
        .output()
        .map_err(|e| format!("{herdr}: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(stderr
        .lines()
        .last()
        .unwrap_or("herdr command failed")
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_herdr_substitutes_the_id_and_reports_failure() {
        std::env::set_var("HERDR_BIN_PATH", "echo");
        assert!(run_herdr("tab focus %%", &Target::Tab("w1:t2".into())).is_ok());
        std::env::set_var("HERDR_BIN_PATH", "false");
        assert!(run_herdr("tab focus %%", &Target::Tab("w1:t2".into())).is_err());
    }
}
