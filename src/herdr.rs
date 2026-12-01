use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use serde::Deserialize;
use serde_json::{json, Value};

pub struct Client {
    socket: PathBuf,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Idle,
    Working,
    Blocked,
    Done,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Workspace {
    pub workspace_id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub number: u32,
    #[serde(default)]
    pub active_tab_id: Option<String>,
    #[serde(default)]
    pub agent_status: AgentStatus,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Tab {
    pub tab_id: String,
    pub workspace_id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub number: u32,
    #[serde(default)]
    pub agent_status: AgentStatus,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Pane {
    pub pane_id: String,
    pub tab_id: String,
    pub workspace_id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub terminal_title_stripped: Option<String>,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub agent_status: AgentStatus,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Layout {
    pub tab_id: String,
    #[serde(default)]
    pub focused_pane_id: Option<String>,
    #[serde(default)]
    pub zoomed: bool,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct Snapshot {
    #[serde(default)]
    pub workspaces: Vec<Workspace>,
    #[serde(default)]
    pub tabs: Vec<Tab>,
    #[serde(default)]
    pub panes: Vec<Pane>,
    #[serde(default)]
    pub layouts: Vec<Layout>,
    #[serde(default)]
    pub focused_workspace_id: Option<String>,
    #[serde(default)]
    pub focused_tab_id: Option<String>,
    #[serde(default)]
    pub focused_pane_id: Option<String>,
}

/// What a tree row stands for, by its herdr id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Target {
    Workspace(String),
    Tab(String),
    Pane(String),
}

impl Target {
    pub fn id(&self) -> &str {
        match self {
            Target::Workspace(id) | Target::Tab(id) | Target::Pane(id) => id,
        }
    }
}

/// Every session-wide event that can change what the tree shows.
const WATCHED: [&str; 20] = [
    "workspace.created",
    "workspace.updated",
    "workspace.renamed",
    "workspace.moved",
    "workspace.reordered",
    "workspace.closed",
    "workspace.focused",
    "tab.created",
    "tab.closed",
    "tab.focused",
    "tab.renamed",
    "tab.moved",
    "pane.created",
    "pane.closed",
    "pane.updated",
    "pane.focused",
    "pane.moved",
    "pane.exited",
    "pane.agent_detected",
    "layout.updated",
];

impl Client {
    /// The socket of the session that launched the plugin; herdr sets it for every
    /// plugin command and pane.
    pub fn from_env() -> Result<Self, String> {
        std::env::var_os("HERDR_SOCKET_PATH")
            .map(|socket| Self {
                socket: socket.into(),
            })
            .ok_or_else(|| "HERDR_SOCKET_PATH is not set: run this from herdr".to_string())
    }

    pub fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        let line = json!({"id": method, "method": method, "params": params}).to_string() + "\n";
        let reply = transport::round_trip(&self.socket, line.as_bytes())
            .map_err(|e| format!("{}: {e}", self.socket.display()))?;
        let reply: Value =
            serde_json::from_str(&reply).map_err(|e| format!("bad reply to {method}: {e}"))?;
        if let Some(error) = reply.get("error") {
            let message = error["message"].as_str().unwrap_or("unknown error");
            return Err(format!("{method}: {message}"));
        }
        Ok(reply["result"].clone())
    }

    pub fn snapshot(&self) -> Result<Snapshot, String> {
        let result = self.request("session.snapshot", json!({}))?;
        serde_json::from_value(result["snapshot"].clone()).map_err(|e| e.to_string())
    }

    /// The program in the pane's foreground, as tmux's `pane_current_command`.
    pub fn foreground_command(&self, pane_id: &str) -> Option<String> {
        let result = self
            .request("pane.process_info", json!({"pane_id": pane_id}))
            .ok()?;
        let processes = result["process_info"]["foreground_processes"].as_array()?;
        processes
            .last()
            .and_then(|p| p["name"].as_str())
            .map(str::to_string)
    }

    /// The pane's screen as drawn, with its colours.
    pub fn screen(&self, pane_id: &str) -> Result<String, String> {
        let result = self.request(
            "pane.read",
            json!({"pane_id": pane_id, "source": "visible", "format": "ansi", "strip_ansi": false}),
        )?;
        Ok(result["read"]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string())
    }

    pub fn focus(&self, target: &Target) -> Result<(), String> {
        match target {
            Target::Workspace(id) => self.request("workspace.focus", json!({"workspace_id": id})),
            Target::Tab(id) => self.request("tab.focus", json!({"tab_id": id})),
            Target::Pane(id) => self.request("pane.focus", json!({"pane_id": id})),
        }
        .map(drop)
    }

    pub fn close(&self, target: &Target) -> Result<(), String> {
        match target {
            Target::Workspace(id) => self.request("workspace.close", json!({"workspace_id": id})),
            Target::Tab(id) => self.request("tab.close", json!({"tab_id": id})),
            Target::Pane(id) => self.request("pane.close", json!({"pane_id": id})),
        }
        .map(drop)
    }

    /// Moves a workspace or tab to `index` among its siblings; panes have no order to move.
    pub fn reorder(&self, target: &Target, index: usize) -> Result<(), String> {
        match target {
            Target::Workspace(id) => self.request(
                "workspace.move",
                json!({"workspace_id": id, "insert_index": index}),
            ),
            Target::Tab(id) => {
                self.request("tab.move", json!({"tab_id": id, "insert_index": index}))
            }
            Target::Pane(_) => return Ok(()),
        }
        .map(drop)
    }

    pub fn open_popup(&self, plugin_id: &str, entrypoint: &str) -> Result<(), String> {
        self.request(
            "plugin.pane.open",
            json!({"plugin_id": plugin_id, "entrypoint": entrypoint}),
        )
        .map(drop)
    }

    /// A message for every event that can change the tree, until the connection drops.
    /// herdr reports agent state per pane, so each of `panes` is watched by name.
    pub fn watch(&self, panes: &[String]) -> Result<Receiver<()>, String> {
        let mut subscriptions: Vec<Value> = WATCHED.iter().map(|t| json!({"type": t})).collect();
        subscriptions.extend(
            panes
                .iter()
                .map(|p| json!({"type": "pane.agent_status_changed", "pane_id": p})),
        );
        let line = json!({
            "id": "watch",
            "method": "events.subscribe",
            "params": {"subscriptions": subscriptions},
        })
        .to_string()
            + "\n";
        let mut lines = transport::stream(&self.socket, line.as_bytes())
            .map_err(|e| format!("{}: {e}", self.socket.display()))?;
        let first = lines
            .next()
            .ok_or("herdr closed the event stream")?
            .map_err(|e| e.to_string())?;
        let reply: Value = serde_json::from_str(&first).map_err(|e| e.to_string())?;
        if let Some(error) = reply.get("error") {
            return Err(format!(
                "events.subscribe: {}",
                error["message"].as_str().unwrap_or("refused")
            ));
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            for line in lines {
                if line.is_err() || sender.send(()).is_err() {
                    return;
                }
            }
        });
        Ok(receiver)
    }
}

#[cfg(unix)]
mod transport {
    use super::*;
    use std::os::unix::net::UnixStream;

    pub fn round_trip(socket: &Path, request: &[u8]) -> std::io::Result<String> {
        let mut stream = UnixStream::connect(socket)?;
        stream.write_all(request)?;
        let mut reply = String::new();
        BufReader::new(stream).read_line(&mut reply)?;
        Ok(reply)
    }

    pub fn stream(
        socket: &Path,
        request: &[u8],
    ) -> std::io::Result<std::io::Lines<BufReader<UnixStream>>> {
        let mut stream = UnixStream::connect(socket)?;
        stream.write_all(request)?;
        Ok(BufReader::new(stream).lines())
    }
}

#[cfg(windows)]
mod transport {
    use super::*;
    use std::fs::File;

    fn open(socket: &Path) -> std::io::Result<File> {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(socket)
    }

    pub fn round_trip(socket: &Path, request: &[u8]) -> std::io::Result<String> {
        let mut pipe = open(socket)?;
        pipe.write_all(request)?;
        let mut reply = String::new();
        BufReader::new(pipe).read_line(&mut reply)?;
        Ok(reply)
    }

    pub fn stream(
        socket: &Path,
        request: &[u8],
    ) -> std::io::Result<std::io::Lines<BufReader<File>>> {
        let mut pipe = open(socket)?;
        pipe.write_all(request)?;
        Ok(BufReader::new(pipe).lines())
    }
}

#[cfg(test)]
impl Client {
    pub fn with_socket(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_snapshot_with_unknown_fields_and_statuses() {
        let snapshot: Snapshot = serde_json::from_value(json!({
            "workspaces": [{"workspace_id": "w1", "label": "api", "number": 1,
                "active_tab_id": "w1:t1", "agent_status": "blocked", "extra": 1}],
            "tabs": [{"tab_id": "w1:t1", "workspace_id": "w1", "label": "1", "number": 1}],
            "panes": [{"pane_id": "w1:p1", "tab_id": "w1:t1", "workspace_id": "w1",
                "agent": "claude", "agent_status": "brand_new"}],
            "layouts": [{"tab_id": "w1:t1", "focused_pane_id": "w1:p1", "zoomed": true}],
            "focused_workspace_id": "w1",
        }))
        .unwrap();
        assert_eq!(snapshot.workspaces[0].agent_status, AgentStatus::Blocked);
        assert_eq!(snapshot.panes[0].agent_status, AgentStatus::Unknown);
        assert!(snapshot.layouts[0].zoomed);
        assert_eq!(snapshot.focused_pane_id, None);
    }

    /// Runs against a throwaway herdr server: `HERDR_TEST_SOCKET=<sock> cargo test -- --ignored`.
    /// Never point it at the session you work in; it creates and closes a workspace.
    #[test]
    #[ignore]
    fn live_server_round_trip() {
        let client =
            Client::with_socket(std::env::var("HERDR_TEST_SOCKET").expect("HERDR_TEST_SOCKET"));
        let label = format!("it-{}", std::process::id());
        let created = client
            .request("workspace.create", json!({"label": label, "focus": false}))
            .unwrap();
        let workspace = created["workspace"]["workspace_id"]
            .as_str()
            .unwrap()
            .to_string();
        let first = created["tab"]["tab_id"].as_str().unwrap().to_string();
        let second = client
            .request(
                "tab.create",
                json!({"workspace_id": workspace, "focus": false}),
            )
            .unwrap()["tab"]["tab_id"]
            .as_str()
            .unwrap()
            .to_string();
        let order = |client: &Client| -> Vec<String> {
            client
                .snapshot()
                .unwrap()
                .tabs
                .into_iter()
                .filter(|t| t.workspace_id == workspace)
                .map(|t| t.tab_id)
                .collect()
        };
        assert_eq!(order(&client), [first.clone(), second.clone()]);

        client.reorder(&Target::Tab(first.clone()), 2).unwrap();
        assert_eq!(order(&client), [second.clone(), first.clone()]);

        client.focus(&Target::Tab(second.clone())).unwrap();
        let snapshot = client.snapshot().unwrap();
        assert_eq!(snapshot.focused_tab_id.as_deref(), Some(second.as_str()));
        let pane = snapshot
            .panes
            .iter()
            .find(|p| p.tab_id == second)
            .unwrap()
            .pane_id
            .clone();
        assert!(client.foreground_command(&pane).is_some());
        assert!(client.screen(&pane).is_ok());

        let events = client.watch(std::slice::from_ref(&pane)).unwrap();
        client.close(&Target::Workspace(workspace.clone())).unwrap();
        assert!(events
            .recv_timeout(std::time::Duration::from_secs(2))
            .is_ok());
        assert!(client
            .snapshot()
            .unwrap()
            .workspaces
            .iter()
            .all(|w| w.workspace_id != workspace));
    }

    #[test]
    fn target_exposes_its_id() {
        assert_eq!(Target::Tab("w1:t2".into()).id(), "w1:t2");
    }
}
