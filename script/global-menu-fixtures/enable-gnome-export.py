"""Expose the existing exporter to the GNOME fixture in a disposable checkout."""

from pathlib import Path
import sys

root = Path(sys.argv[1]) / "crates/gpui_platform_linux/src/linux/wayland"
client = root / "client.rs"
exporter = root / "app_menu.rs"


def change(source: str, old: str, new: str) -> str:
    if source.count(old) != 1:
        raise SystemExit(f"Expected one occurrence of {old!r} in the current feature revision")
    return source.replace(old, new)


source = client.read_text()
source = change(source, """let menu_exporter = globals
            .kde_appmenu_manager
            .as_ref()
            .map(|_| MenuExporter::new(&common));""",
    "let menu_exporter = Some(MenuExporter::new(&common));")
source = change(source, """if let (Some(manager), Some(exporter)) =
                (&state.globals.kde_appmenu_manager, &state.menu_exporter)
            {
                let appmenu = manager.create(&window.0.surface(), &state.globals.qh, ());""",
    """if let Some(exporter) = &state.menu_exporter {
                let appmenu = state.globals.kde_appmenu_manager.as_ref().map(|manager| {
                    manager.create(&window.0.surface(), &state.globals.qh, ())
                });""")
source = change(source, """                state.keyboard_focused_window = get_window(&mut state, &surface.id());
                state.enter_token = Some(());""",
    """                state.keyboard_focused_window = get_window(&mut state, &surface.id());
                if let Some(window) = state.keyboard_focused_window.as_ref() {
                    eprintln!("GPUI_MENU_FIXTURE_FOCUS /org/gpui/MenuBar/{}", window.handle().window_id().as_u64());
                }
                state.enter_token = Some(());""")
client.write_text(source)

source = exporter.read_text()
if source.count("appmenu: OrgKdeKwinAppmenu,") != 3:
    raise SystemExit("Could not find all three Wayland menu target declarations")
source = source.replace("appmenu: OrgKdeKwinAppmenu,", "appmenu: Option<OrgKdeKwinAppmenu>,")
source = change(source, "        self.appmenu.release();",
    """        if let Some(appmenu) = &self.appmenu {
            appmenu.release();
        }""")
source = change(source, """        if self.appmenu.is_alive() {
            self.appmenu
                .set_address(bus_name.to_string(), self.path.to_string());
        }""",
    """        if let Some(appmenu) = &self.appmenu {
            if appmenu.is_alive() {
                appmenu.set_address(bus_name.to_string(), self.path.to_string());
            }
        } else {
            eprintln!("GPUI_MENU_FIXTURE_ADDRESS {bus_name} {}", self.path);
        }""")
exporter.write_text(source)
