# Wayland global menu fixtures

The `set_menus` example exports the application menu, File, and View. The
File menu opens and closes windows and tabs. Close Tab closes the window when
its last tab is closed. View changes the cards between a list and a grid.

## GNOME Shell 50

The fixture uses GNOME Shell on a private virtual monitor, with its own
configuration and D-Bus session. Mutter in this session does not advertise
the KDE appmenu manager. A patch in a disposable GPUI worktree makes GPUI
publish its menu addresses explicitly for the Shell extension to use. The
extension shows the exported top-level items side by side on the left of the
Shell panel. When focus moves, it uses the new window's menu address.

Run from the GPUI checkout. Use the normal
[Linux build dependencies](../../docs/src/installation.md#system-dependencies)
and have Bubblewrap, GNOME Shell 50, PipeWire, Python 3, and the D-Bus utilities
installed. The recording also uses FFmpeg.

```bash
fixtures=$(realpath script/global-menu-fixtures)
worktree=$(mktemp -d)/gnome-source
git worktree add --detach "$worktree" HEAD
python3 "$fixtures/enable-gnome-export.py" "$worktree"
(cd "$worktree" && cargo build --locked -p gpui --example set_menus)
gnome_demo="$worktree/target/debug/examples/set_menus"
```

Run `bash "$fixtures/run-gnome.sh" "$gnome_demo"` to record **View → Grid**.
The launcher prints the directory containing the recording, screenshots,
and trace. Set `GPUI_MENU_EVIDENCE` to choose a directory for those outputs.

For step-by-step inspection, run
`bash "$fixtures/run-gnome.sh" --manual "$gnome_demo"` and paste the
`state=…` assignment it prints into a second terminal.

```bash
bus=$(cat "$state/bus-address")
panel() {
    gdbus call --address "$bus" --dest org.gpui.MenuFixture \
        --object-path /org/gpui/MenuFixture --method "org.gpui.MenuFixture.$1" "${@:2}"
}
panel Open File
panel Activate 'New Tab'
panel Capture "$state/tab.png"
```

### Use the live GNOME window

From a Wayland desktop with GTK 4 and PyGObject installed, run
`bash "$fixtures/run-gnome.sh" --live "$gnome_demo"`. In the live window,
click **File → New Window**, then **File → New Tab**. The tab should appear
in Window 2. Try **File → Close Tab**, **File → Close Window**, and
**View → Grid**. Closing the viewer stops the private session.

## Plasma Wayland

The standard Plasma Global Menu widget discovers the normal GPUI example
through KWin's Wayland appmenu protocol. Build the example from the GPUI
checkout and launch the nested Plasma window from a Wayland desktop.

```bash
cargo build --locked -p gpui --example set_menus
plasma_demo=$(realpath target/debug/examples/set_menus)
bash "$fixtures/run-plasma.sh" --live "$plasma_demo"
```

The launcher uses the installed KWin Wayland and Plasma Shell when available.
Set `GPUI_PLASMA_ROOT` to use a compatible extracted package tree containing
`usr/bin/kwin_wayland` and `usr/bin/plasmashell`. The nested session uses a
private bus and configuration. Its panel contains the standard Global Menu
widget. The launcher prints the paths to the Wayland and D-Bus traces.

Try the File commands in the top bar to create and close windows and tabs.
The Plasma widget adds its own **Search** item on Wayland. It searches the
active app's exported commands. The app's export contains the application
menu, File, and View.

In Plasma 6.8.4, selecting **View → Grid** changes the app's layout, but the
reopened popup can still show the List checkmark. Plasma decides whether an
action is checkable when it first creates the action. Its update handler
ignores changes to that property. See
[Plasma's importer in the 6.8.4 source package](https://kojipkgs.fedoraproject.org/packages/plasma-workspace/6.8.4/1.fc44/src/plasma-workspace-6.8.4-1.fc44.src.rpm).

### Record Plasma on a virtual monitor

In a first terminal, run
`bash "$fixtures/run-gnome.sh" --plasma-host /tmp/gpui-plasma-host.$UID`
to start the private outer compositor. In a second terminal, run
`GPUI_MENU_PLASMA_HOST_FILE=/tmp/gpui-plasma-host.$UID bash "$fixtures/run-plasma.sh" "$plasma_demo"`.
Copy the control FIFO's parent directory from the launcher into `state` in a
third terminal.

Send `capture name` to `"$state/control"` to capture the virtual monitor.
Send `click X Y` to click at outer monitor coordinates, or use
`python3 "$fixtures/click-plasma.py" "$state" X Y` to click at KWin's inner
coordinates. Send `record` before an action and `stop` afterwards to save a
clip. Send `done` to the Plasma FIFO and then to the outer FIFO listed on line
3 of the host file to end both sessions.
