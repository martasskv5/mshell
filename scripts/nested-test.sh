#!/bin/sh
# Tests mshell inside an invisible niri, which has one monitor. The running session is not touched.
# Usage: nested-test.sh [SCRIPT]   also times SCRIPT, an older version of `mshell snap`
set -eu
cd "$(dirname "$0")/.."
cargo build -q --release
mshell=$PWD/target/release/mshell

# Short on purpose: Unix socket paths are limited to 108 bytes.
dir=$(mktemp -d /tmp/msh.XXXX)
pids=
trap 'exit 1' HUP INT TERM
trap 'for pid in $pids; do kill "$pid" 2>/dev/null || true; done; wait; rm -rf "$dir"' EXIT
unset DISPLAY NIRI_SOCKET DBUS_SESSION_BUS_ADDRESS
export XDG_RUNTIME_DIR="$dir" XDG_CACHE_HOME="$dir/cache"

wait_for() {
    for _ in $(seq 100); do
        if eval "$1"; then return; fi
        sleep 0.05
    done
    echo "FAILED: $1" >&2
    niri msg windows >&2 || true
    exit 1
}
weston --backend=headless --renderer=gl --refresh-rate=60000 --width=1920 --height=1080 \
    --socket=parent --no-config --idle-time=0 >"$dir/weston" 2>&1 &
pids=$!
wait_for '[ -S "$dir/parent" ]'
echo 'hotkey-overlay { skip-at-startup; }
layout { gaps 4; }
window-rule {
    match app-id="^mshell\\.dropdown$"
    open-floating true
    default-column-width { proportion 0.65; }
    default-window-height { proportion 0.65; }
    default-floating-position x=0 y=60 relative-to="top"
}
include optional=true "'"$dir"'/.local/state/mshell/toggle.kdl"' >"$dir/config.kdl"
# What `mshell refresh` starts. They end with the folder, because niri does not end them.
mkdir "$dir/bin"
for command in noctalia kanshi awww-daemon; do
    printf '#!/bin/sh
case ${1-} in msg) echo "%s $*" >>"%s/calls"
    case $* in *dnd-status) echo off ;; *" status") pgrep -F "%s/noctalia.pid" >/dev/null ;; esac; exit ;; esac
[ ! -e "%s/hang" ] || trap "" TERM
echo $$ >"%s/%s.pid"
while [ -d "%s" ]; do sleep 0.1; done
' "$command" "$dir" "$dir" "$dir" "$dir" "$command" "$dir" >"$dir/bin/$command"
    chmod +x "$dir/bin/$command"
done
PATH=$dir/bin:$PATH WAYLAND_DISPLAY=$dir/parent niri -c "$dir/config.kdl" >"$dir/log" 2>&1 &
pids="$! $pids"
wait_for 'ls "$dir"/niri.*.sock >/dev/null 2>&1'
NIRI_SOCKET=$(ls "$dir"/niri.*.sock)
export NIRI_SOCKET
WAYLAND_DISPLAY=$(basename "$(ls "$dir"/wayland-? | head -n 1)")
export WAYLAND_DISPLAY

# Nothing is focused yet.
"$mshell" snap left

windows() { niri msg -j windows | jq "$1"; }
for count in 1 2; do
    weston-terminal >/dev/null 2>&1 &
    pids="$! $pids"
    wait_for "[ \$(windows length) = $count ]"
done
# Width as part of the monitor, less the gaps, and the number of the column.
focused() {
    width=$(niri msg -j focused-output | jq .logical.width)
    niri msg -j focused-window |
        jq -r "\"\\(.layout.window_size[0] * 20 / $width | round * 5) \\(.layout.pos_in_scrolling_layout[0])\""
}
workspace() { niri msg -j workspaces | jq '.[] | select(.is_focused).idx'; }
# Clients take a moment to resize.
expect() { wait_for "[ \"\$(focused)\" = '$1' ]"; }

"$mshell" snap left; expect "50 1"
"$mshell" snap right; expect "50 2"
"$mshell" snap up; expect "100 2"
"$mshell" snap left; expect "50 1"
"$mshell" snap down; expect "100 1"
"$mshell" snap down; wait_for '[ "$(workspace)" = 2 ]'; expect "100 1"
"$mshell" snap up; wait_for '[ "$(workspace)" = 1 ]'

if "$mshell" snap sideways 2>/dev/null; then
    echo "FAILED: accepted a wrong direction" >&2
    exit 1
fi

terminal() {
    niri msg -j windows | jq -r '.[] | select(.app_id == "mshell.dropdown") | "\(.workspace_id) \(.is_focused) \(.is_floating)"'
}
here() { niri msg -j workspaces | jq '.[] | select(.is_focused).id'; }
dropdown() { "$mshell" dropdown "$@"; }
for command in "kitty --config=NONE -o confirm_os_window_close=0" "alacritty"; do
    command -v "${command%% *}" >/dev/null || continue
    # The second key press comes while it starts.
    dropdown $command; dropdown $command
    wait_for '[ "$(terminal)" = "$(here) true true" ]'
    place=$(niri msg -j focused-window | jq -c .layout)
    dropdown $command
    wait_for 'case "$(terminal)" in "$(here) "*) false ;; *" false true") true ;; *) false ;; esac'
    "$mshell" snap up
    dropdown $command; wait_for '[ "$(terminal)" = "$(here) true true" ]'
    niri msg action focus-tiling
    wait_for '[ "$(terminal)" = "$(here) false true" ]'
    dropdown $command; wait_for '[ "$(terminal)" = "$(here) true true" ]'
    echo "$command: $place"
    niri msg action close-window
    wait_for '[ -z "$(terminal)" ]'
    # Until it may start again.
    rm "$dir/mshell/dropdown"
done

# These would reach the running session.
for command in powerprofilesctl awww notify-send; do
    printf '#!/bin/sh\necho "%s $*" >>"%s/calls"\ncase $* in get) echo balanced ;; esac\n' \
        "$command" "$dir" >"$dir/bin/$command"
    chmod +x "$dir/bin/$command"
done
toggle() { HOME=$dir PATH=$dir/bin:$PATH "$mshell" toggle "$1"; }
switched() {
    grep -E '^(input|animations)' "$dir/.local/state/mshell/toggle.kdl" | cut -d ' ' -f 1 | tr '\n' ' '
    niri validate -c "$dir/config.kdl" 2>/dev/null || echo invalid
}
toggle touchpad; [ "$(switched)" = "input " ]
toggle game; [ "$(switched)" = "input animations " ]
toggle touchpad; [ "$(switched)" = "animations " ]
grep -q 'notification-dnd-set on' "$dir/calls"
grep -q 'powerprofilesctl set performance' "$dir/calls"
toggle game; [ "$(switched)" = "" ]
grep -q 'notification-dnd-set off' "$dir/calls"
grep -q 'powerprofilesctl set balanced' "$dir/calls"

refresh() { HOME=$dir PATH=$dir/bin:$PATH "$mshell" refresh; }
pid_of() { cat "$dir/$1.pid" 2>/dev/null; }
toggle game
rm "$dir/calls"
refresh
grep -q 'notification-dnd-set on' "$dir/calls"
wait_for 'kill -0 "$(pid_of kanshi)"'
[ ! -e "$dir/awww-daemon.pid" ]
toggle game
# The next one does not react to being asked to end.
touch "$dir/hang"
first=$(pid_of noctalia) kanshi=$(pid_of kanshi)
refresh
second=$(pid_of noctalia)
wait_for 'kill -0 "$(pid_of awww-daemon)"'
if [ "$first" = "$second" ] || kill -0 "$first" 2>/dev/null; then echo "FAILED: refresh" >&2; exit 1; fi
rm "$dir/hang"
# Pressed twice, it still starts only one.
refresh & sleep 0.5; refresh; wait $!
if kill -0 "$second" 2>/dev/null; then echo "FAILED: refresh while it hangs" >&2; exit 1; fi
[ "$(pid_of kanshi)" = "$kanshi" ]

weston-terminal >/dev/null 2>&1 &
pids="$! $pids"
wait_for '[ "$(windows length)" = 3 ]'
"$mshell" kill
wait_for '[ "$(windows length)" = 2 ]'

time_of() {
    start=$(date +%s%N)
    for _ in 1 2 3 4 5; do "$1" $2 left; "$1" $2 right; done
    echo "$1: $((($(date +%s%N) - start) / 10000000)) ms per key press"
}
time_of "$mshell" snap
[ -z "${1-}" ] || time_of "$1" ""
echo PASSED
