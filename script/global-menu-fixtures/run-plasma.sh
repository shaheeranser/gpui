#!/usr/bin/env bash
set -euo pipefail

fixture=$(realpath "$(dirname "$0")")
if [[ ${1:-} == --live ]]; then
    export GPUI_PLASMA_LIVE=1
    shift
    set -- "${1:-/tmp/gpui-set-menus-plasma}"
fi
demo=${1:?Pass the path to the unmodified Wayland example binary}
if [[ ${GPUI_PLASMA_NESTED:-} != 1 ]]; then
    root=${GPUI_PLASMA_ROOT:-}
    overlay=()
    if [[ -z $root ]] && ! { command -v kwin_wayland && command -v plasmashell; } >/dev/null; then
        root=/tmp/gpui-plasma-root
    fi
    if [[ -n $root ]]; then
        if [[ ! -x $root/usr/bin/kwin_wayland || ! -x $root/usr/bin/plasmashell ]]; then
            printf 'Cannot find KWin and Plasma Shell in the overlay at %s\n' "$root" >&2
            exit 1
        fi
        overlay=(--overlay-src "$root/usr" --overlay-src /usr --ro-overlay /usr)
    fi
    if [[ ${GPUI_PLASMA_LIVE:-} == 1 ]]; then
        parent_display=${WAYLAND_DISPLAY:-wayland-0}
        if [[ $parent_display != /* ]]; then
            parent_display="${XDG_RUNTIME_DIR:?Run this from your Wayland desktop}/$parent_display"
        fi
        if [[ ! -S $parent_display ]]; then
            printf 'Cannot find the desktop Wayland socket at %s\n' "$parent_display" >&2
            exit 1
        fi
        export GPUI_PLASMA_OUTER_DISPLAY="$parent_display"
    else
        mapfile -t host < "${GPUI_MENU_PLASMA_HOST_FILE:?Pass the private GNOME host file}"
        export GPUI_PLASMA_OUTER_BUS="${host[0]}" GPUI_PLASMA_OUTER_DISPLAY="${host[1]}"
    fi
    state=$(mktemp -d /tmp/gpui-menu-plasma.XXXXXX)
    mkdir -m 700 "$state/runtime"
    if [[ ${GPUI_PLASMA_LIVE:-} != 1 ]]; then
        mkfifo "$state/control"
    fi
    export GPUI_PLASMA_NESTED=1 GPUI_PLASMA_STATE="$state"
    export XDG_RUNTIME_DIR="$state/runtime" XDG_CONFIG_HOME="$state/config"
    export XDG_CACHE_HOME="$state/cache" XDG_DATA_HOME="$state/data"
    exec bwrap --die-with-parent --unshare-user --bind / / --dev /dev --tmpfs /dev/shm \
        --dev-bind-try /dev/dri /dev/dri \
        "${overlay[@]}" \
        -- dbus-run-session -- bash "$0" "$demo"
fi

state=${GPUI_PLASMA_STATE:?}
evidence=${GPUI_MENU_EVIDENCE:-"$state/evidence"}
mkdir -p "$evidence"
evidence=$(realpath "$evidence")
printf '%s\n' "$DBUS_SESSION_BUS_ADDRESS" > "$state/bus-address"
export XDG_RUNTIME_DIR="$state/runtime" XDG_CONFIG_HOME="$state/config"
export XDG_CACHE_HOME="$state/cache" XDG_DATA_HOME="$state/data"
export XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=KDE KDE_FULL_SESSION=true
unset WAYLAND_SOCKET DISPLAY
export WAYLAND_DISPLAY="$GPUI_PLASMA_OUTER_DISPLAY"
pids=()
recording=
cleanup() {
    if [[ -n $recording ]]; then kill -INT "$recording" 2>/dev/null || true; wait "$recording" || true; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
}
trap cleanup EXIT

QT_FORCE_STDERR_LOGGING=1 kwin_wayland --wayland-display "$WAYLAND_DISPLAY" --socket gpui-menu-plasma \
    --width 1060 --height 680 --no-lockscreen --no-kactivities \
    >"$evidence/kwin.log" 2>&1 &
kwin_pid=$!
pids+=("$kwin_pid")
python3 - "$XDG_RUNTIME_DIR/gpui-menu-plasma" <<'WAIT'
import socket
import struct
import sys
import time

def read_exact(connection, size):
    data = bytearray()
    while len(data) < size:
        chunk = connection.recv(size - len(data))
        if not chunk:
            raise EOFError
        data.extend(chunk)
    return data

def globals_at(path):
    with socket.socket(socket.AF_UNIX) as connection:
        connection.settimeout(1)
        connection.connect(path)
        connection.sendall(struct.pack("=6I", 1, (12 << 16) | 1, 2, 1, 12 << 16, 3))
        interfaces = set()
        while True:
            source, message = struct.unpack("=2I", read_exact(connection, 8))
            body = read_exact(connection, (message >> 16) - 8)
            if source == 3:
                return interfaces
            if source == 2 and message & 65535 == 0:
                length = struct.unpack_from("=I", body, 4)[0]
                interfaces.add(bytes(body[8:8 + length - 1]).decode())

required = {"xdg_wm_base", "org_kde_kwin_appmenu_manager"}
deadline = time.monotonic() + 22
observed = set()
while time.monotonic() < deadline:
    try:
        observed = globals_at(sys.argv[1])
        if required <= observed:
            print("KWin advertised", ", ".join(sorted(required)), flush=True)
            break
    except (OSError, EOFError):
        pass
    time.sleep(0.12)
else:
    raise SystemExit(f"KWin did not advertise {sorted(required - observed)}; got {sorted(observed)}")
WAIT
export WAYLAND_DISPLAY=gpui-menu-plasma
QT_FORCE_STDERR_LOGGING=1 QT_QPA_PLATFORM=wayland plasmashell --replace >"$evidence/plasmashell.log" 2>&1 &
pids+=("$!")
gdbus wait --session --timeout 30 org.kde.plasmashell
gdbus call --session --dest org.kde.plasmashell --object-path /PlasmaShell \
    --method org.kde.PlasmaShell.evaluateScript \
    'panels().forEach(function(panel) { panel.remove(); }); var panel = new Panel; panel.location = "top"; panel.height = 42; panel.addWidget("org.kde.plasma.appmenu");'

dbus-monitor --address "$DBUS_SESSION_BUS_ADDRESS" "interface='com.canonical.dbusmenu'" \
    >"$evidence/plasma-dbus.log" 2>&1 &
pids+=("$!")
WAYLAND_DEBUG=client "$demo" >"$evidence/plasma-wayland.log" 2>&1 &
demo_pid=$!
pids+=("$demo_pid")
if [[ ${GPUI_PLASMA_LIVE:-} == 1 ]]; then
    printf 'In the nested KWin window, click View → Grid in the Plasma panel.\n'
    printf 'Plasma session state: %s\n' "$state"
    printf 'Logs: %s. Close the window or press Ctrl+C here to stop.\n' "$evidence"
    wait -n "$demo_pid" "$kwin_pid"
    exit
fi
outer_control() {
    local method=$1
    shift
    gdbus call --address "$GPUI_PLASMA_OUTER_BUS" --dest org.gpui.MenuFixture \
        --object-path /org/gpui/MenuFixture --method "org.gpui.MenuFixture.$method" "$@"
}
outer_control ShowDesktop
printf 'Plasma test controls are ready at %s/control\n' "$state"
printf 'Logs and screenshots go in %s\n' "$evidence"
exec 3<>"$state/control"
while read -r action first second third <&3; do
    case "$action" in
        capture) outer_control Capture "$evidence/plasma-$first.png" ;;
        click) outer_control Click "$first" "$second" ;;
        record)
            mkdir -p "$state/frames"
            (
                for frame in $(seq -w 001 056); do
                    outer_control Capture "$state/frames/$frame.png" >/dev/null
                    sleep 0.08
                done
            ) &
            recording=$!
            ;;
        stop)
            wait "$recording"
            recording=
            ffmpeg -nostdin -hide_banner -loglevel error -y -framerate 8 \
                -i "$state/frames/%03d.png" -c:v libx264 -pix_fmt yuv420p -movflags +faststart \
                "$evidence/plasma-click.mp4"
            ;;
        done) break ;;
    esac
    printf 'Completed %s\n' "$action"
done
