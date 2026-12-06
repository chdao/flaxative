#!/usr/bin/env bash
# pipewire-private-session.sh — start a private PipeWire audio session, run a command inside it,
# stop it. For stream audio's opt-in tests (#1162): the capture back end may only ever be run
# by an agent against a PipeWire that the same command started, never the desktop's own.
#
#   tools/pipewire-private-session.sh [--] <command> [args...]
#
# What runs, all private to this call: a D-Bus session bus (dbus-run-session), a PipeWire daemon,
# pipewire-pulse and WirePlumber, each with its own runtime, config, data, cache and state
# directories (so nothing reads or writes the user's own). WirePlumber's device monitors (ALSA,
# Bluetooth, V4L2, libcamera), its reserve-device, logind and portal support are disabled: no
# sound card, camera or Bluetooth device is ever opened. The only sink is a null sink
# (`private-null-sink`, the default), driven by its own timer.
#
# What the command gets: XDG_RUNTIME_DIR / PIPEWIRE_RUNTIME_DIR of the private daemon,
# PULSE_SERVER of the private pipewire-pulse, the private XDG_* directories, and
# FLUXER_PRIVATE_PIPEWIRE=<runtime dir> (tests refuse to run without it, and when it is the
# inherited runtime directory). PIPEWIRE_REMOTE, PULSE_RUNTIME_PATH and PULSE_COOKIE are unset.
#
# Exit status: the command's; 3 when PipeWire, pipewire-pulse or WirePlumber is not installed;
# 4 when it refused to run (something would point at the inherited session); 5 when the private
# session did not come up.
#
# Environment: PRIVATE_PIPEWIRE_KEEP_LOGS, a directory to copy the daemons' logs into.
set -euo pipefail

usage() {
    sed -n '2,24p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
}

[[ $# -ge 1 ]] || usage
[[ ${1:-} == -- ]] && shift
[[ $# -ge 1 ]] || usage

refuse() {
    echo "pipewire-private-session: refused: $*" >&2
    exit 4
}

need() {
    local bin
    for bin in "$@"; do
        if ! command -v "$bin" >/dev/null; then
            echo "pipewire-private-session: $bin is not installed: not checked" >&2
            exit 3
        fi
    done
}

# The inherited runtime directory, resolved once before anything is replaced, and a private
# session bus for everything below (kept across the re-exec in PRIVATE_PIPEWIRE_INHERITED_*).
if [[ -z ${PRIVATE_PIPEWIRE_INHERITED_SET:-} ]]; then
    need dbus-run-session
    export PRIVATE_PIPEWIRE_INHERITED_SET=1
    export PRIVATE_PIPEWIRE_INHERITED_RUNTIME=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}
    # GIO_USE_VFS=local: WirePlumber's GIO would otherwise activate gvfs on the private bus,
    # which mounts into the inherited runtime directory.
    exec env -u PIPEWIRE_REMOTE -u PIPEWIRE_RUNTIME_DIR -u PULSE_SERVER -u PULSE_RUNTIME_PATH \
        -u PULSE_COOKIE -u PULSE_SINK -u PULSE_SOURCE GIO_USE_VFS=local GVFS_DISABLE_FUSE=1 \
        dbus-run-session -- "$0" -- "$@"
fi
[[ ${DBUS_SESSION_BUS_ADDRESS:-} != "" ]] || refuse "no private session bus"
need pipewire pipewire-pulse wireplumber

root=$(mktemp -d "${TMPDIR:-/tmp}/pipewire-private.XXXXXX")
chmod 700 "$root"
mkdir -m 700 "$root/run" "$root/config" "$root/data" "$root/cache" "$root/state"
export XDG_RUNTIME_DIR=$root/run PIPEWIRE_RUNTIME_DIR=$root/run
export XDG_CONFIG_HOME=$root/config XDG_DATA_HOME=$root/data XDG_CACHE_HOME=$root/cache
export XDG_STATE_HOME=$root/state
[[ $XDG_RUNTIME_DIR != "$PRIVATE_PIPEWIRE_INHERITED_RUNTIME" ]] ||
    refuse "the runtime directory is the inherited one"
for var in PIPEWIRE_REMOTE PULSE_SERVER PULSE_RUNTIME_PATH PULSE_COOKIE; do
    [[ -z ${!var:-} ]] || refuse "$var is still set"
done

# The only sink: a null sink that drives the graph by its own clock.
mkdir -p "$root/config/pipewire/pipewire.conf.d" "$root/config/wireplumber/wireplumber.conf.d"
cat >"$root/config/pipewire/pipewire.conf.d/50-private-null-sink.conf" <<'EOF'
context.objects = [
    { factory = adapter
        args = {
            factory.name     = support.null-audio-sink
            node.name        = private-null-sink
            node.description = "Private null sink"
            media.class      = Audio/Sink
            audio.position   = [ FL FR ]
            audio.rate       = 48000
            priority.session = 2000
            priority.driver  = 2000
            monitor.channel-volumes = true
        }
    }
]
EOF
# No device monitors and nothing that talks to logind or the portal.
cat >"$root/config/wireplumber/wireplumber.conf.d/50-private.conf" <<'EOF'
wireplumber.profiles = {
    main = {
        monitor.alsa = disabled
        monitor.alsa-midi = disabled
        monitor.alsa.reserve-device = disabled
        monitor.bluez = disabled
        monitor.bluez-midi = disabled
        monitor.bluez.seat-monitoring = disabled
        monitor.v4l2 = disabled
        monitor.libcamera = disabled
        monitor.camera.seat-monitoring = disabled
        support.reserve-device = disabled
        support.logind = disabled
        support.portal-permissionstore = disabled
        script.client.access-portal = disabled
    }
}
EOF

pids=()
cleanup() {
    local pid
    for ((i = ${#pids[@]} - 1; i >= 0; i--)); do
        kill "${pids[i]}" 2>/dev/null || true
    done
    for pid in "${pids[@]}"; do
        wait "$pid" 2>/dev/null || true
    done
    if [[ -n ${PRIVATE_PIPEWIRE_KEEP_LOGS:-} ]]; then
        mkdir -p "$PRIVATE_PIPEWIRE_KEEP_LOGS"
        cp "$root"/*.log "$PRIVATE_PIPEWIRE_KEEP_LOGS/" 2>/dev/null || true
    fi
    rm -rf "$root"
}
trap cleanup EXIT

wait_for() {
    local path=$1 what=$2
    for _ in $(seq 200); do
        [[ -e $path ]] && return 0
        sleep 0.05
    done
    echo "pipewire-private-session: $what did not come up (no $path)" >&2
    tail -20 "$root"/*.log >&2 || true
    exit 5
}

pipewire >"$root/pipewire.log" 2>&1 &
pids+=($!)
wait_for "$root/run/pipewire-0" pipewire
wireplumber >"$root/wireplumber.log" 2>&1 &
pids+=($!)
pipewire-pulse >"$root/pipewire-pulse.log" 2>&1 &
pids+=($!)
wait_for "$root/run/pulse/native" pipewire-pulse
export PULSE_SERVER=unix:$root/run/pulse/native
export FLUXER_PRIVATE_PIPEWIRE=$root/run

# Ready when WirePlumber has made the null sink the default.
for _ in $(seq 200); do
    if pw-metadata 0 default.audio.sink 2>/dev/null | grep -q private-null-sink; then
        break
    fi
    sleep 0.05
done
pw-metadata 0 default.audio.sink 2>/dev/null | grep -q private-null-sink || {
    echo "pipewire-private-session: the null sink did not become the default" >&2
    tail -20 "$root"/*.log >&2 || true
    exit 5
}

status=0
"$@" || status=$?
exit "$status"
