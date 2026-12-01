#!/bin/sh
# Records the README showcase video with tui-test (https://github.com/microsoft/tui-test).
#
# Everything runs in a throwaway HOME with its own herdr server, so the recording never
# shows your real workspaces, hostname or shell prompt, and never touches your session.
#
#   sh scripts/record-demo.sh [output.gif|output.mp4]
#
# The extension picks the format; mp4 needs ffmpeg on PATH, gif does not.
set -eu

ROOT=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
OUT=$(realpath -m "${1:-$ROOT/showcase.gif}")
FORMAT=${OUT##*.}
DEMO=$(mktemp -d)
SESSION="herdr-choose-tree-demo-$$"
SOCKET="$DEMO/.config/herdr/herdr.sock"

herdr_env() {
    env -u HERDR_SOCKET_PATH -u HERDR_PANE_ID -u HERDR_TAB_ID -u HERDR_WORKSPACE_ID \
        -u HERDR_ENV -u HERDR_SESSION -u HERDR_BIN_PATH \
        HOME="$DEMO" XDG_CONFIG_HOME="$DEMO/.config" XDG_DATA_HOME="$DEMO/.local/share" \
        XDG_STATE_HOME="$DEMO/.local/state" ZDOTDIR="$DEMO" TERM=xterm-256color "$@"
}
h() { herdr_env HERDR_SOCKET_PATH="$SOCKET" herdr "$@"; }
tt() { tui-test --session "$SESSION" "$@"; }
pause() { sleep "${1:-0.8}"; }
key() { tt key press "$@" >/dev/null; }
typed() { tt type "$1" >/dev/null; }
field() { # json-key -> value of the first "key":"value" in stdin
    sed -n "s/.*\"$1\":\"\([^\"]*\)\".*/\1/p" | head -n 1
}

cleanup() {
    tt close >/dev/null 2>&1 || true
    h server stop >/dev/null 2>&1 || true
    rm -rf "$DEMO"
}
trap cleanup EXIT

mkdir -p "$DEMO/.config/herdr"
for dir in notes api blog web-app; do mkdir -p "$DEMO/projects/$dir"; done
printf 'PS1="%%F{blue}%%1~%%f %%# "\n' > "$DEMO/.zshrc"
cat > "$DEMO/.config/herdr/config.toml" <<'EOF'
onboarding = false

[ui]
window_title = "herdr: {workspace}"

[[keys.command]]
key = "prefix+s"
type = "plugin_action"
command = "herdr-choose-tree.open"
EOF

herdr_env herdr server >/dev/null 2>&1 &
for _ in 1 2 3 4 5 6 7 8 9 10; do [ -S "$SOCKET" ] && break; pause 0.5; done
h plugin link "$ROOT" >/dev/null

workspace() { # label -> root pane id
    h workspace create --cwd "$DEMO/projects/$1" --label "$1" | sed 's/"tab":.*//' | field pane_id
}
tab() { # workspace-label tab-label -> root pane id
    ws=$(h workspace list | tr '{' '\n' | grep "\"label\":\"$1\"" | field workspace_id)
    h tab create --workspace "$ws" --cwd "$DEMO/projects/$1" --label "$2" | sed 's/"tab":.*//' | field pane_id
}
# The shell echoes what it runs; clearing first leaves only the output on screen.
show() { # pane command
    h pane run "$1" "clear; $2" >/dev/null
}
split() { # pane -> new pane id
    h pane split "$1" --direction right --no-focus | field pane_id
}

notes=$(workspace notes)
api=$(workspace api)
server=$(tab api server)
tests=$(tab api tests)
tests_watch=$(split "$tests")
blog=$(workspace blog)
web=$(workspace web-app)
h tab rename "$(h tab list | tr '{' '\n' | grep "\"pane_count\"" | grep -m1 "$(echo "$api" | cut -d: -f1):" | field tab_id)" code >/dev/null 2>&1 || true

show "$server" 'while :; do printf "\033[32mGET\033[0m /api/health \033[2m200 %sms\033[0m\n" $((RANDOM % 40 + 3)); sleep 0.6; done'
show "$tests" 'printf "\033[1mtest result:\033[0m \033[32m41 passed\033[0m, \033[31m1 failed\033[0m\n\n  \033[31m✗\033[0m billing rounds half cents\n"'
show "$tests_watch" 'printf "watching src/ for changes...\n"'
show "$blog" 'printf "\033[1mClaude\033[0m wants to edit posts/herdr.md\n\n  \033[33m❯ 1. Yes\033[0m\n    2. No, tell Claude what to do\n"'
show "$web" 'printf "  \033[36mVITE\033[0m ready in 412 ms\n\n  ➜  Local: http://localhost:5173/\n"'
h pane report-agent "$blog" --source demo --agent claude --state blocked >/dev/null
h pane report-agent "$tests_watch" --source demo --agent claude --state working >/dev/null
h pane focus "$notes" >/dev/null 2>&1 || true
pause 1

tt run --config "$ROOT/scripts/demo-tui-test.toml" --cols 120 --rows 34 \
    --env TERM=xterm-256color --no-wait-ready \
    sh -c "$(command -v env) -u HERDR_SOCKET_PATH -u HERDR_PANE_ID -u HERDR_TAB_ID -u HERDR_WORKSPACE_ID -u HERDR_ENV HOME='$DEMO' XDG_CONFIG_HOME='$DEMO/.config' XDG_DATA_HOME='$DEMO/.local/share' XDG_STATE_HOME='$DEMO/.local/state' ZDOTDIR='$DEMO' herdr" >/dev/null
tt expect text "notes" --timeout 10000 >/dev/null
pause 1.5

tt record start "$OUT" --format "$FORMAT" --fps 30 >/dev/null
pause 1

# Open the tree: workspaces folded, the preview shows each tab of the selected one.
key ctrl+b; key s
tt expect text "(attached)" --timeout 5000 >/dev/null
pause 1.5
key j; pause 2.5

# Into the workspace: a tab's preview shows its panes side by side, live.
key l; pause 0.8
key j; pause 1.5
key j; pause 2

# Everything unfolded, with agents' states on the right.
tt write "$(printf '\033+')" >/dev/null; pause 2

# Filter down to the agent waiting for an answer, and go straight to it.
typed f; pause 0.4
for c in s t a t u s : b l o c k e d; do typed "$c"; sleep 0.08; done
pause 0.6; key Enter; pause 2
key G; pause 1; key Enter
pause 2.5

tt record stop >/dev/null
echo "recorded $OUT"
