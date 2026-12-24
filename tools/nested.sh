#!/bin/bash
# Runs a program in a headless KWin of its own, cut off from the desktop: private session bus, private XDG folders (config, cache, data,
# state, runtime), all in a temporary folder that is deleted afterwards. ALWAYS start nested compositors through this: one on the real
# session bus talks to the desktop's shortcut service as if it were its own, and turns every KWin shortcut off when it exits.
#
#   tools/nested.sh [WxH] command [args...]          in a virtual KWin (default 1280x720)
#   tools/nested.sh --bare command [args...]         only the private bus and folders (to run another compositor, e.g. gamescope)
#
# Limit the time with `timeout 30 tools/nested.sh ...`. KWIN_LOG=<file> keeps KWin's log. The program has no sound (the audio sockets are
# in the real runtime folder) and doesn't see the user's own osmium; give the game a scratch OSMIUM_DATA to test with existing data.
set -euo pipefail
# (stopped by `timeout` or Ctrl+C: still clean up)
trap 'exit 143' TERM INT HUP

if [ "${1-}" = --inside ]; then
    size=$2; shift 2
    [ "$size" = bare ] && exec "$@"
    kwin_wayland --virtual --width "${size%x*}" --height "${size#*x}" --socket nested >"$KWIN_LOG" 2>&1 &
    kwin=$!
    trap 'kill $kwin 2>/dev/null || true; wait $kwin 2>/dev/null || true' EXIT
    for _ in {1..100}; do [ -S "$XDG_RUNTIME_DIR/nested" ] && break; kill -0 $kwin 2>/dev/null || break; sleep 0.1; done
    [ -S "$XDG_RUNTIME_DIR/nested" ] || { echo "nested.sh: KWin didn't start:" >&2; cat "$KWIN_LOG" >&2; exit 1; }
    code=0
    WAYLAND_DISPLAY=nested "$@" || code=$?
    exit $code
fi

size=1280x720
case ${1-} in --bare) size=bare; shift ;; [0-9]*x[0-9]*) size=$1; shift ;; esac
[ $# -gt 0 ] || { echo "usage: tools/nested.sh [WxH | --bare] command [args...]" >&2; exit 2; }
tmp=$(mktemp -d)
# everything started below holds this lock until it ends: the folder goes only when nothing writes to it any more
# (one file system: never through something a service mounted in there)
exec 9>"$tmp/lock"; flock 9
trap 'exec 9>&-; flock -w 10 "$tmp/lock" true || true; rm -rf --one-file-system "$tmp"' EXIT
mkdir -m 700 "$tmp"/{config,cache,data,state,run}
export XDG_CONFIG_HOME=$tmp/config XDG_CACHE_HOME=$tmp/cache XDG_DATA_HOME=$tmp/data XDG_STATE_HOME=$tmp/state XDG_RUNTIME_DIR=$tmp/run
export KWIN_LOG=${KWIN_LOG:-$tmp/kwin.log}
unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET DBUS_SESSION_BUS_ADDRESS
# a bus that starts no services: the desktop's (portals, wallet, ...) have no business in here, and crash without a display
cat >"$tmp/bus.conf" <<'EOF'
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <auth>EXTERNAL</auth>
  <policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy>
</busconfig>
EOF
dbus-run-session --config-file "$tmp/bus.conf" -- "$0" --inside "$size" "$@"
