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
