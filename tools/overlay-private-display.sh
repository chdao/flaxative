#!/usr/bin/env bash
# overlay-private-display.sh — start one private display server, run a command inside it, stop
# it. For the in-game overlay's spikes and opt-in tests (overlay plan, Tasks 2, 7, 8, 14): the
# overlay's back ends may only ever be run by an agent inside a display that the same command
# started, never on the desktop session it was launched from.
#
#   tools/overlay-private-display.sh <kind> [--] <command> [args...]
#
# Kinds:
#   xvfb      Xvfb alone (X11, no window manager, no compositing manager)
#   kwin-x11  Xvfb with kwin_x11 as window and compositing manager (a composited X11 session)
#   sway      headless sway (WLR_BACKENDS=headless, pixman renderer, no input devices), with
#             XWayland
#   kwin      nested kwin_wayland --virtual with XWayland
#   mutter    headless Mutter (GNOME) with a virtual monitor and XWayland
#
# What the command gets: WAYLAND_DISPLAY and/or DISPLAY of the private display only (the
# inherited ones are unset first), a private XDG_RUNTIME_DIR and private XDG config, data,
# cache and state directories (so no compositor writes into the user's own), a private D-Bus
# session bus (the whole script runs under dbus-run-session), PRIVATE_DISPLAY_KIND, and for
# sway SWAYSOCK (its IPC socket, for swaymsg), and PRIVATE_DISPLAY_PIDS (the display server's
# processes, in start order). The screen is 1280x720 at scale 1 (kwin: see OVERLAY_OUTPUTS
# and OVERLAY_SCALE).
#
# Exit status: the command's; 3 when the display server is not installed (record the row as
# "not checked": nothing is ever installed for this); 4 when it refused to run (the display it
# would hand over is the inherited one, or something is unsafe); 5 when the display server did
# not come up.
#
# Environment:
#   OVERLAY_DISPLAY_SIZE   WxH of the screen (default 1280x720)
#   OVERLAY_OUTPUTS        kwin only: the number of outputs (default 1), side by side, each
#                          OVERLAY_DISPLAY_SIZE
#   OVERLAY_SCALE          kwin only: the outputs' scale (default 1; fractional allowed)
#   OVERLAY_SWAY_CONFIG    extra lines appended to the generated sway config
#   OVERLAY_KEEP_LOGS      a directory to copy the display server's log into
set -euo pipefail

usage() {
    sed -n '2,36p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
}

[[ $# -ge 2 ]] || usage
kind=$1
shift
[[ ${1:-} == -- ]] && shift
[[ $# -ge 1 ]] || usage

refuse() {
    echo "overlay-private-display: refused: $*" >&2
    exit 4
}

# The inherited display, resolved once, before anything is unset (kept across the re-exec
# below in OVERLAY_INHERITED_*).
if [[ -z ${OVERLAY_INHERITED_SET:-} ]]; then
    inherited_wayland=""
    if [[ -n ${WAYLAND_DISPLAY:-} ]]; then
        if [[ ${WAYLAND_DISPLAY} == /* ]]; then
            inherited_wayland=$WAYLAND_DISPLAY
        else
            inherited_wayland=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/$WAYLAND_DISPLAY
        fi
    fi
    export OVERLAY_INHERITED_SET=1
    export OVERLAY_INHERITED_WAYLAND=$inherited_wayland
    export OVERLAY_INHERITED_DISPLAY=${DISPLAY:-}
    export OVERLAY_INHERITED_RUNTIME=${XDG_RUNTIME_DIR:-}
    # A private session bus for everything below (the compositors talk D-Bus; the user's own
    # bus is never reached).
    command -v dbus-run-session >/dev/null || refuse "dbus-run-session is not installed"
    exec env -u WAYLAND_DISPLAY -u DISPLAY -u WAYLAND_SOCKET -u SWAYSOCK -u I3SOCK \
        -u HYPRLAND_INSTANCE_SIGNATURE -u GAMESCOPE_WAYLAND_DISPLAY \
        dbus-run-session -- "$0" "$kind" -- "$@"
fi

# From here: under the private bus, with the inherited display variables unset.
[[ -z ${WAYLAND_DISPLAY:-} && -z ${DISPLAY:-} ]] || refuse "the inherited display is still set"
[[ ${DBUS_SESSION_BUS_ADDRESS:-} != "" ]] || refuse "no private session bus"

need() {
    local bin
    for bin in "$@"; do
        if ! command -v "$bin" >/dev/null; then
            echo "overlay-private-display: $bin is not installed: not checked" >&2
            exit 3
        fi
    done
}

size=${OVERLAY_DISPLAY_SIZE:-1280x720}
width=${size%x*}
height=${size#*x}

root=$(mktemp -d "${TMPDIR:-/tmp}/overlay-private.XXXXXX")
chmod 700 "$root"
mkdir -m 700 "$root/run" "$root/config" "$root/data" "$root/cache" "$root/state"
export XDG_RUNTIME_DIR=$root/run
export XDG_CONFIG_HOME=$root/config XDG_DATA_HOME=$root/data XDG_CACHE_HOME=$root/cache
export XDG_STATE_HOME=$root/state
[[ $XDG_RUNTIME_DIR != "$OVERLAY_INHERITED_RUNTIME" ]] || refuse "the runtime directory is the inherited one"
log=$root/server.log
export PRIVATE_DISPLAY_KIND=$kind

pids=()
cleanup() {
    local pid
    for ((i = ${#pids[@]} - 1; i >= 0; i--)); do
        pid=${pids[i]}
        kill "$pid" 2>/dev/null || true
    done
    for pid in "${pids[@]}"; do
        wait "$pid" 2>/dev/null || true
    done
    if [[ -n ${OVERLAY_KEEP_LOGS:-} ]]; then
        mkdir -p "$OVERLAY_KEEP_LOGS"
        cp "$log" "$OVERLAY_KEEP_LOGS/$kind-server.log" 2>/dev/null || true
    fi
    rm -rf "$root"
}
trap cleanup EXIT

# Waits up to 20 s for a path to exist.
wait_for() {
    local path=$1
    for _ in $(seq 200); do
        [[ -e $path ]] && return 0
        sleep 0.1
    done
    echo "overlay-private-display: $kind did not come up (no $path); log:" >&2
    tail -20 "$log" >&2 || true
    exit 5
}

# Starts Xvfb on a free display number and exports DISPLAY.
start_xvfb() {
    need Xvfb
    local fifo=$root/displayfd
    mkfifo "$fifo"
    Xvfb -displayfd 3 -screen 0 "${width}x${height}x24" -nolisten tcp +extension COMPOSITE \
        3>"$fifo" >>"$log" 2>&1 &
    pids+=($!)
    local number
    read -r -t 20 number <"$fifo" || {
        echo "overlay-private-display: Xvfb did not come up; log:" >&2
        tail -20 "$log" >&2
        exit 5
    }
    export DISPLAY=:$number
}

# Finds the Wayland socket a compositor created in the private runtime directory.
find_wayland_socket() {
    local sock
    for _ in $(seq 200); do
        for sock in "$XDG_RUNTIME_DIR"/wayland-*; do
            if [[ -S $sock ]]; then
                export WAYLAND_DISPLAY=${sock##*/}
                return 0
            fi
        done
        sleep 0.1
    done
    echo "overlay-private-display: $kind did not come up (no Wayland socket); log:" >&2
    tail -20 "$log" >&2 || true
    exit 5
}

# Exports the DISPLAY of a compositor's XWayland, which a client the compositor started wrote
# to $root/xdisplay (the X socket is in /tmp/.X11-unix, shared with the live session, so the
# number is checked against the inherited one below).
find_xwayland() {
    for _ in $(seq 200); do
        local d
        d=$(cat "$root/xdisplay" 2>/dev/null || true)
        if [[ -n $d ]]; then
            export DISPLAY=$d
            return 0
        fi
        sleep 0.1
    done
    echo "overlay-private-display: no XWayland display from $kind (continuing without)" >&2
}

case $kind in
xvfb)
    start_xvfb
    ;;
kwin-x11)
    need Xvfb kwin_x11
    start_xvfb
    # KWin's own config lives in the private XDG_CONFIG_HOME; compositing on (OpenGL, which
    # is llvmpipe on Xvfb).
    KWIN_COMPOSE=O2 kwin_x11 >>"$log" 2>&1 &
    pids+=($!)
    # Wait for the window manager to announce itself.
    up=""
    for _ in $(seq 100); do
        if ! kill -0 "${pids[-1]}" 2>/dev/null; then
            break
        fi
        if xprop -root _NET_SUPPORTING_WM_CHECK 2>/dev/null | grep -q 'window id'; then
            up=1
            break
        fi
        sleep 0.2
    done
    if [[ -z $up ]]; then
        echo "overlay-private-display: kwin_x11 did not come up; log:" >&2
        grep -v amdgpu_query_info "$log" | tail -5 >&2 || true
        exit 5
    fi
    ;;
sway)
    need sway swaymsg
    cat >"$root/sway.config" <<EOF
output * resolution ${width}x${height} scale 1
xwayland enable
default_border none
focus_follows_mouse no
exec sh -c 'echo "\$DISPLAY" > $root/xdisplay'
${OVERLAY_SWAY_CONFIG:-}
EOF
    WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 \
        WLR_HEADLESS_OUTPUTS=1 sway -c "$root/sway.config" >>"$log" 2>&1 &
    pids+=($!)
    find_wayland_socket
    wait_for "$XDG_RUNTIME_DIR/sway-ipc.$(id -u).${pids[-1]}.sock"
    export SWAYSOCK=$XDG_RUNTIME_DIR/sway-ipc.$(id -u).${pids[-1]}.sock
    find_xwayland
    ;;
kwin)
    need kwin_wayland
    # The application KWin starts reports its XWayland's DISPLAY.
    kwin_wayland --virtual --no-lockscreen --xwayland --socket overlay-kwin \
        --width "$width" --height "$height" \
        --output-count "${OVERLAY_OUTPUTS:-1}" --scale "${OVERLAY_SCALE:-1}" \
        "sh -c 'echo \"\$DISPLAY\" > $root/xdisplay'" >>"$log" 2>&1 &
    pids+=($!)
    wait_for "$XDG_RUNTIME_DIR/overlay-kwin"
    export WAYLAND_DISPLAY=overlay-kwin
    find_xwayland
    ;;
mutter)
    need mutter
    mutter --headless --wayland --virtual-monitor "${width}x${height}" \
        --wayland-display overlay-mutter >>"$log" 2>&1 &
    pids+=($!)
    wait_for "$XDG_RUNTIME_DIR/overlay-mutter"
    export WAYLAND_DISPLAY=overlay-mutter
    ;;
*)
    usage
    ;;
esac

# The hand-over check: never the display the script was started from.
if [[ -n ${WAYLAND_DISPLAY:-} ]]; then
    socket=$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY
    [[ $socket != "$OVERLAY_INHERITED_WAYLAND" ]] || refuse "$socket is the inherited Wayland display"
    [[ $socket == "$root"/* ]] || refuse "$socket is not in the private runtime directory"
fi
if [[ -n ${DISPLAY:-} ]]; then
    [[ $DISPLAY != "${OVERLAY_INHERITED_DISPLAY:-none}" ]] || refuse "$DISPLAY is the inherited X display"
fi

# The display server's processes, last started last (a test can stop the compositor while a
# window is mapped).
export PRIVATE_DISPLAY_PIDS="${pids[*]}"

echo "overlay-private-display: $kind up (WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-} DISPLAY=${DISPLAY:-})" >&2
set +e
# OVERLAY_INHERITED_SET and OVERLAY_INHERITED_* stay set: they are how the opt-in tests' guard
# (crates/flaxative-platform/tests/common/private_display.rs) knows it runs in here.
"$@"
status=$?
set -e
exit $status
