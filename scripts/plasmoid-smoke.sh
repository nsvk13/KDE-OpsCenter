#!/usr/bin/env bash
# Loads the widget into plasmawindowed on a private session bus and checks that
# it follows the demo daemon: first fetch, change signals, daemon loss and
# recovery. Then a fixture daemon serves markup, which must stay plain text,
# also after the fixture leaves the bus.
# It never touches the user's session, configuration or bus.
#
# Usage: scripts/plasmoid-smoke.sh [BIN_DIR]
#   BIN_DIR contains opsdeck and opsdeck-daemon (default: target/debug).
# Exit status: 0 passed, 1 failed, 2 prerequisites missing.
set -euo pipefail

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
bin=${1:-$repo/target/debug}
applet=io.github.opsdeck.opsdeck
category=io.github.opsdeck.widget

missing() {
    echo "plasmoid-smoke: $*" >&2
    exit 2
}

for tool in dbus-daemon plasmawindowed python3; do
    command -v "$tool" >/dev/null || missing "$tool not found; run inside 'nix develop' or install the Plasma 6 workspace, the Plasma SDK and Python 3"
done
for program in opsdeck opsdeck-daemon; do
    [[ -x $bin/$program ]] || missing "$bin/$program not found; run 'cargo build' first"
done

# Canonical, so that the paths Qt logs match $package_dir below.
work=$(cd -- "$(mktemp -d "${TMPDIR:-/tmp}/opsdeck-smoke.XXXXXX")" && pwd -P)
log=$work/widget.log
pids=()

cleanup() {
    local pid deadline=$((SECONDS + 5))
    for pid in "${pids[@]}"; do
        kill "$pid" 2>/dev/null || true
    done
    for pid in "${pids[@]}"; do
        while kill -0 "$pid" 2>/dev/null && ((SECONDS < deadline)); do
            sleep 0.1
        done
        kill -KILL "$pid" 2>/dev/null || true
    done
    wait 2>/dev/null || true
    rm -rf -- "$work"
}
trap cleanup EXIT

fail() {
    echo "plasmoid-smoke: FAILED: $*" >&2
    if [[ -s $log ]]; then
        echo "--- widget log, last 40 lines" >&2
        tail -n 40 "$log" >&2
    fi
    if [[ -s $work/daemon.log ]]; then
        echo "--- daemon log, last 20 lines" >&2
        tail -n 20 "$work/daemon.log" >&2
    fi
    if [[ -s $work/fixture.log ]]; then
        echo "--- fixture daemon log" >&2
        cat "$work/fixture.log" >&2
    fi
    exit 1
}

wait_for() {
    local deadline=$((SECONDS + $1)) what=$2
    shift 2
    until "$@"; do
        ((SECONDS < deadline)) || fail "timed out waiting for $what"
        sleep 0.2
    done
}

exited() {
    ! kill -0 "$1" 2>/dev/null
}

# A reaped PID can be reused, so cleanup must not signal it any more.
forget() {
    local pid kept=()
    for pid in "${pids[@]}"; do
        [[ $pid == "$1" ]] || kept+=("$pid")
    done
    pids=("${kept[@]}")
}

# Sends SIGTERM and expects a clean exit within the daemon's shutdown budget.
stop() {
    local pid=$1 what=$2 status=0
    if ! kill -TERM "$pid" 2>/dev/null; then
        wait "$pid" || status=$?
        forget "$pid"
        fail "$what exited with status $status before SIGTERM"
    fi
    wait_for 15 "$what to exit after SIGTERM" exited "$pid"
    wait "$pid" || status=$?
    forget "$pid"
    ((status == 0)) || fail "$what exited with status $status after SIGTERM"
}

mkdir -p "$work"/{home,config,data,cache,state,runtime,bus}
chmod 700 "$work/runtime"
export HOME=$work/home XDG_CONFIG_HOME=$work/config XDG_DATA_HOME=$work/data
export XDG_CACHE_HOME=$work/cache XDG_STATE_HOME=$work/state XDG_RUNTIME_DIR=$work/runtime
unset DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY
export QT_QPA_PLATFORM=offscreen QT_FORCE_STDERR_LOGGING=1
# The location comes first so that the first line of a multi-line message
# already names the file that logged it.
export QT_MESSAGE_PATTERN="%{type} [%{file}:%{line}] %{if-category}%{category}: %{endif}%{message}"

cat >"$work/bus.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir=$work/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
EOF
dbus-daemon --config-file="$work/bus.conf" --nofork --print-address=1 >"$work/bus.address" &
pids+=("$!")
wait_for 5 "the private session bus" test -s "$work/bus.address"
DBUS_SESSION_BUS_ADDRESS=$(head -n 1 "$work/bus.address")
export DBUS_SESSION_BUS_ADDRESS

package_dir=$XDG_DATA_HOME/plasma/plasmoids/$applet
mkdir -p -- "$(dirname -- "$package_dir")"
cp -R -- "$repo/plasmoid/package" "$package_dir"
chmod -R u+w -- "$package_dir"
cat >"$XDG_CONFIG_HOME/plasmawindowedrc" <<EOF
[Applets][1]
plugin=$applet

[Applets][1][Configuration][General]
useDemoDaemon=true
EOF

daemon_ready() {
    kill -0 "$daemon_pid" 2>/dev/null || fail "the demo daemon exited during startup"
    "$bin/opsdeck" --demo status --json >/dev/null 2>&1
}

start_daemon() {
    "$bin/opsdeck-daemon" --demo 2>>"$work/daemon.log" &
    daemon_pid=$!
    pids+=("$daemon_pid")
    wait_for 10 "the demo daemon" daemon_ready
}

logged() {
    grep -q -- "$1" "$log"
}

instances() {
    sed -n "s/^debug \[[^]]*\] $category: Accepted generation [0-9]* of instance \([^ ]*\) via .*/\1/p" "$log"
}

start_daemon
# nixpkgs' Qt also loads plugins from <dir>/../lib/qt-6/plugins for every PATH
# entry, so a PATH reduced to plasmawindowed's own directory keeps a host Qt
# out of the pinned one.
plasma_bin=$(dirname -- "$(command -v plasmawindowed)")
QT_LOGGING_RULES="$category.debug=true" PATH=$plasma_bin plasmawindowed "$applet" >"$log" 2>&1 &
widget_pid=$!
pids+=("$widget_pid")

wait_for 20 "the first snapshot" logged "Accepted generation .* via fetch"
first_instance=$(instances | head -n 1)

changes_seen() {
    (($(grep -c "Accepted generation .* of instance $first_instance via signal" "$log") >= 2))
}
wait_for 30 "two change signals" changes_seen

stop "$daemon_pid" "the demo daemon"
wait_for 10 "the widget to notice the daemon left" logged "Daemon left the bus"

start_daemon
recovered() {
    instances | grep -qv -- "^$first_instance\$"
}
wait_for 20 "a snapshot from the restarted daemon" recovered

# In a rich-text or Markdown renderer the fixture's images would make the widget
# request their URLs from the fixture's listener. The listener keeps running
# after the fixture leaves the bus, until the widget is gone.
stop "$daemon_pid" "the demo daemon"
python3 "$repo/scripts/fixture-daemon.py" io.github.opsdeck.OpsDeck1.Demo \
    "$repo/scripts/markup-snapshot.json" 2>"$work/fixture.log" &
fixture_pid=$!
pids+=("$fixture_pid")
fixture_ready() {
    kill -0 "$fixture_pid" 2>/dev/null || fail "the fixture daemon exited during startup"
    "$bin/opsdeck" --demo status >/dev/null 2>&1
}
wait_for 10 "the fixture daemon" fixture_ready
wait_for 20 "the widget to show the fixture" logged "Accepted generation 1 of instance markup-fixture via fetch"
sleep 3
losses=$(grep -c "Daemon left the bus" "$log")
fixture_left() {
    (($(grep -c "Daemon left the bus" "$log") > losses))
}
kill -USR1 "$fixture_pid"
wait_for 10 "the widget to notice the fixture left" fixture_left
sleep 1
stop "$widget_pid" "plasmawindowed"
stop "$fixture_pid" "the fixture daemon"
grep -qF "released io.github.opsdeck.OpsDeck1.Demo" "$work/fixture.log" ||
    fail "the fixture daemon did not release its name"
if grep -F "request:" "$work/fixture.log" >"$work/requests.log"; then
    fail "markup from the daemon reached a rich-text renderer:
$(cat "$work/requests.log")"
fi

# Every warning or worse from the widget's code, its category or the applet loader.
if grep -E '^(warning|critical|fatal) ' "$log" |
    grep -F -e "error when loading applet" -e "$package_dir" -e "$category:" >"$work/problems.log"; then
    fail "the widget reported problems:
$(cat "$work/problems.log")"
fi

signals=$(grep -c "via signal" "$log")
echo "plasmoid-smoke: passed: first fetch, $signals change signals, daemon loss and recovery, markup kept as plain text"
