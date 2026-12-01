use std::path::Path;

use serde::Deserialize;

use crate::tree::Collapse;

pub const CONFIG_FILE: &str = "config.toml";

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CollapseSetting {
    Workspaces,
    Tabs,
    None,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PreviewSetting {
    Normal,
    Big,
    Off,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum KeySetting {
    Tmux,
    Upper,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// tmux's `-s` (workspaces, the default `prefix s` binding) or `-w` (tabs).
    pub collapse: CollapseSetting,
    /// tmux's `-N`: `off` once, `big` twice.
    pub preview: PreviewSetting,
    /// tmux's `-y` turned around: `false` kills without asking.
    pub confirm: bool,
    /// `tmux` labels rows `0`-`9` then `M-a`-`M-z`; `upper` uses `A`-`Z` after the digits.
    pub keys: KeySetting,
    /// tmux's template: a herdr command run for the chosen row in place of focusing it,
    /// with `%%` replaced by the row's id.
    pub template: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            collapse: CollapseSetting::Workspaces,
            preview: PreviewSetting::Normal,
            confirm: true,
            keys: KeySetting::Tmux,
            template: None,
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    /// Reads `config.toml` from the plugin config directory. A missing file means defaults.
    pub fn load(dir: Option<&Path>) -> Result<Self, String> {
        let Some(dir) = dir else {
            return Ok(Self::default());
        };
        let path = dir.join(CONFIG_FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn collapse(&self) -> Collapse {
        match self.collapse {
            CollapseSetting::Workspaces => Collapse::Workspaces,
            CollapseSetting::Tabs => Collapse::Tabs,
            CollapseSetting::None => Collapse::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_tmux_prefix_s_defaults() {
        let config = Config::parse("").unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(config.collapse(), Collapse::Workspaces);
    }

    #[test]
    fn parses_every_key() {
        let config = Config::parse(
            r#"
            collapse = "none"
            preview = "big"
            confirm = false
            keys = "upper"
            template = "pane zoom %%"
            "#,
        )
        .unwrap();
        assert_eq!(config.collapse(), Collapse::None);
        assert_eq!(config.preview, PreviewSetting::Big);
        assert!(!config.confirm);
        assert_eq!(config.keys, KeySetting::Upper);
        assert_eq!(config.template.as_deref(), Some("pane zoom %%"));
    }

    #[test]
    fn rejects_unknown_keys_and_values() {
        assert!(Config::parse("colapse = \"none\"").is_err());
        assert!(Config::parse("preview = \"huge\"").is_err());
    }

    #[test]
    fn missing_file_gives_defaults() {
        let dir = std::env::temp_dir().join("herdr-choose-tree-test-missing-config");
        assert_eq!(Config::load(Some(&dir)).unwrap(), Config::default());
    }
}
