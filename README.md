# herdr-choose-tree

![showcase](https://github.com/user-attachments/assets/c251cd7f-a7ef-4ad6-9b08-d39a43985c5a)

herdr-choose-tree is a plugin for [herdr](https://herdr.dev) that allows users to quickly switch between workspaces, tabs and panes.

It is the herdr version of [zellij-choose-tree](https://github.com/laperlej/zellij-choose-tree), and like it, it follows tmux's [choose-tree](https://man7.org/linux/man-pages/man1/tmux.1.html#WINDOWS_AND_PANES), accessible with `Ctrl+b s` by default: a workspace in herdr is a session in tmux, a tab is a window.

On top of tmux's tree, rows show the state of the coding agents herdr knows about, with the same dots as herdr's sidebar: working, blocked, done or idle.

## Usage

Each workspace, tab or pane is one line. A shortcut key is shown on the left in brackets for immediate choice, or the tree can be navigated and a line chosen with Enter. The preview under the list shows the workspace's tabs side by side, the tab's panes side by side, or the pane itself, live.

Choosing a line switches every client attached to the herdr session, not only the one you are in, because that is what herdr does when a plugin switches.

| Key | Function |
| --- | --- |
| `Enter` | Choose selected line |
| `0`-`9`, `M-a`-`M-z` | Choose the line with that shortcut |
| `Up`/`k`/`C-p`, `Down`/`j`/`C-n` | Select previous/next line |
| `PgUp`/`C-b`, `PgDn`/`C-f` | Move a page up/down |
| `g`/`Home`, `G`/`End` | Select first/last line |
| `Left`/`h`/`-` | Collapse selected line |
| `Right`/`l`/`+` | Expand selected line |
| `M--`, `M-+` | Collapse/expand all workspaces |
| `S-Up`/`K`, `S-Down`/`J` | Move the selected tab or workspace up/down |
| `x` | Kill selected line |
| `X` | Kill tagged lines |
| `t` | Toggle if the line is tagged |
| `T` | Tag no lines |
| `C-t` | Tag all workspaces |
| `:` | Run a herdr command for each tagged line, `%%` replaced by its id |
| `/`, `?`, `C-s` | Search by name |
| `n`, `N` | Repeat last search forwards/backwards |
| `f` | Filter lines |
| `H` | Jump to the pane you started from |
| `O` | Change sort field |
| `r` | Reverse sort order |
| `v` | Toggle preview |
| `<`, `>` | Scroll the list of previews left/right |
| `q`, `Esc`, `C-g` | Exit |

The mouse wheel moves the selection and a click selects a line.

A filter keeps the panes that match every word you type. A word is matched against the line and the lines above it; `status:blocked` (or `working`, `done`, `idle`) and `agent:claude` match a pane's agent instead.

## Installation

```bash
herdr plugin install laperlej/herdr-choose-tree
```

The install downloads the prebuilt binary for your platform (Linux or macOS, x86_64 or arm64). When there is none, it builds the plugin with `cargo`, which needs [Rust](https://rustup.rs).

## Configuration

Add the plugin to a keybinding in `~/.config/herdr/config.toml`.

In this example, the keybinding is bound to `s` in prefix mode, as in tmux:

```toml
[[keys.command]]
key = "prefix+s"
type = "plugin_action"
command = "herdr-choose-tree.open"
description = "choose-tree"
```

Then run `herdr server reload-config`.

The plugin reads its own `config.toml`, in the folder printed by:

```bash
herdr plugin config-dir herdr-choose-tree
```

Optional arguments:

- `collapse = "workspaces" | "tabs" | "none"`: what starts collapsed, default is `"workspaces"`, as tmux's `prefix s` (`choose-tree -s`). `"tabs"` is tmux's `prefix w` (`choose-tree -w`).
- `preview = "normal" | "big" | "off"`: the preview's size, default is `"normal"`.
- `confirm = true | false`: ask before killing, default is `true`.
- `keys = "tmux" | "upper"`: shortcut keys after `0`-`9`, default is `"tmux"` (`M-a` to `M-z`). `"upper"` uses the capital letters no command uses.
- `template = "<herdr command>"`: run this herdr command on the chosen line instead of switching to it, with `%%` replaced by its id, as tmux's template.

## Use as a picker

Run from a terminal inside herdr, the tree prints the id of the chosen line instead of switching to it:

```bash
herdr-choose-tree --pick
```

The binary is `bin/herdr-choose-tree` in the plugin folder that `herdr plugin list` shows. Other plugins and scripts can call it the same way.

## Contributing

Contributions are welcome. Please open an issue or a pull request.

To work on the plugin, build it and link your checkout:

```bash
HERDR_CHOOSE_TREE_BUILD=source sh scripts/install.sh
herdr plugin link "$PWD"
```

## License

This project is licensed under the MIT License - see the [LICENSE](LICENSE) file for details.
