#!/usr/bin/env bash
set -euo pipefail

fixture=$(realpath "$(dirname "$0")")
case ${1:-} in
    --live)
        exec python3 "$fixture/live-gnome.py" "${2:-/tmp/gpui-set-menus-gnome}"
        ;;
    --manual)
        export GPUI_MENU_MANUAL=1
        shift
        ;;
    --plasma-host)
        export GPUI_MENU_PLASMA_HOST_FILE
        GPUI_MENU_PLASMA_HOST_FILE=$(realpath -m "${GPUI_MENU_PLASMA_HOST_FILE:-${2:?Pass a path for the host file}}")
        ;;
esac
: "${1:?Pass the path to the patched set_menus binary}"
demo=${1:-}
if [[ ${GPUI_MENU_NESTED:-} != 1 ]]; then
    state=$(mktemp -d /tmp/gpui-menu-gnome.XXXXXX)
    mkdir -m 700 "$state/runtime"
    export GPUI_MENU_NESTED=1 GPUI_MENU_STATE="$state"
    export XDG_CONFIG_HOME="$state/config" XDG_CACHE_HOME="$state/cache" XDG_DATA_HOME="$state/data"
    export XDG_RUNTIME_DIR="$state/runtime"
    exec bwrap --die-with-parent --unshare-user --bind / / --dev /dev --dev-bind-try /dev/dri /dev/dri \
        -- dbus-run-session -- bash "$0" "$demo"
fi

state=${GPUI_MENU_STATE:?}
evidence=${GPUI_MENU_EVIDENCE:-"$state/evidence"}
mkdir -p "$evidence"
evidence=$(realpath "$evidence")
export XDG_CONFIG_HOME="$state/config" XDG_CACHE_HOME="$state/cache" XDG_DATA_HOME="$state/data"
export GSETTINGS_BACKEND=keyfile GPUI_MENU_FIXTURE_ADDRESS="$state/menu-address"
export XDG_RUNTIME_DIR="$state/runtime"
export XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=GNOME
unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET GDK_BACKEND
install -d "$XDG_DATA_HOME/gnome-shell/extensions/gpui-menu-fixture@local"
cp "$fixture"/extension/* "$XDG_DATA_HOME/gnome-shell/extensions/gpui-menu-fixture@local/"
gsettings set org.gnome.desktop.interface enable-animations false
gsettings set org.gnome.desktop.interface enable-hot-corners false
gsettings set org.gnome.shell disable-user-extensions false
gsettings set org.gnome.shell enabled-extensions "['gpui-menu-fixture@local']"

pids=()
cleanup() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
}
trap cleanup EXIT

pipewire >"$evidence/gnome-pipewire.log" 2>&1 &
pids+=("$!")
python3 - "$XDG_RUNTIME_DIR/pipewire-0" <<'WAIT'
from pathlib import Path
import sys
import time

path = Path(sys.argv[1])
deadline = time.monotonic() + 8
while not path.is_socket() and time.monotonic() < deadline:
    time.sleep(0.05)
if not path.is_socket():
    raise SystemExit("Private PipeWire server did not open its socket")
WAIT

gnome-shell --headless --virtual-monitor=1120x760 --wayland --no-x11 --wayland-display=gpui-menu-gnome \
    >"$evidence/gnome-shell${GPUI_MENU_HOST_SUFFIX:-}.log" 2>&1 &
shell_pid=$!
pids+=("$shell_pid")
gdbus wait --session --timeout 25 org.gpui.MenuFixture
if [[ $demo == --plasma-host ]]; then
    mkfifo "$state/control"
    printf '%s\n%s\n%s\n' "$DBUS_SESSION_BUS_ADDRESS" "$XDG_RUNTIME_DIR/gpui-menu-gnome" "$state/control" > "$GPUI_MENU_PLASMA_HOST_FILE"
    printf 'Outer GNOME compositor for Plasma is ready. Host file: %s\n' "$GPUI_MENU_PLASMA_HOST_FILE"
    exec 3<>"$state/control"
    read -r _ <&3
    exit
fi
control() {
    local method=$1
    shift
    gdbus call --session --dest org.gpui.MenuFixture --object-path /org/gpui/MenuFixture \
        --method "org.gpui.MenuFixture.$method" "$@"
}
export WAYLAND_DISPLAY=gpui-menu-gnome
unset GDK_BACKEND
export WGPU_BACKEND=vulkan
: > "$evidence/gnome-app.log"
"$demo" >"$evidence/gnome-app.log" 2>&1 &
demo_pid=$!
pids+=("$demo_pid")
python3 "$fixture/track-gnome-menu.py" "$evidence/gnome-app.log" "$GPUI_MENU_FIXTURE_ADDRESS" &
tracker_pid=$!
pids+=("$tracker_pid")
deadline=$((SECONDS + 45))
until [[ -s $GPUI_MENU_FIXTURE_ADDRESS ]]; do
    if (( SECONDS >= deadline )) || ! kill -0 "$demo_pid" "$tracker_pid" 2>/dev/null; then
        printf 'Timed out waiting for the D-Bus menu address in %s\n' "$evidence/gnome-app.log" >&2
        exit 1
    fi
    sleep 0.05
done

dbus-monitor --address "$DBUS_SESSION_BUS_ADDRESS" "interface='com.canonical.dbusmenu'" \
    >"$evidence/gnome-dbus.log" 2>&1 &
pids+=("$!")
if [[ ${GPUI_MENU_MANUAL:-} == 1 ]]; then
    printf '%s\n' "$DBUS_SESSION_BUS_ADDRESS" > "$state/bus-address"
    if [[ -n ${GPUI_MENU_STATE_FILE:-} ]]; then
        control ShowDesktop
        control Prepare
        printf '%s\n' "$state" > "$GPUI_MENU_STATE_FILE.tmp"
        mv -- "$GPUI_MENU_STATE_FILE.tmp" "$GPUI_MENU_STATE_FILE"
    fi
    printf 'GNOME fixture ready. In another terminal, set state=%q\n' "$state"
    printf 'Screenshots and logs can go in %s. Press Ctrl+C here to stop.\n' "$evidence"
    wait -n "$demo_pid" "$shell_pid"
    exit
fi
control Open View
control Capture "$evidence/gnome-list.png"

mkdir -p "$state/frames"
(
    for frame in $(seq -w 001 024); do
        control Capture "$state/frames/$frame.png" >/dev/null
        sleep 0.08
    done
) &
sampler=$!
pids+=("$sampler")
sleep 0.65
control Activate Grid
control Open View
wait "$sampler"
control Capture "$evidence/gnome-grid.png"
ffmpeg -nostdin -hide_banner -loglevel error -y -framerate 8 -i "$state/frames/%03d.png" \
    -c:v libx264 -pix_fmt yuv420p -movflags +faststart "$evidence/gnome-click.mp4"
printf 'Captured GNOME menu state in %s.\n' "$evidence"
