"""Display and control the isolated GNOME desktop in a GTK window."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import Gdk, Gio, GLib, Gtk


INTERFACE = "org.gpui.MenuFixture"
OBJECT_PATH = "/org/gpui/MenuFixture"


class Viewer(Gtk.Application):
    def __init__(self, state_file, launcher):
        super().__init__(flags=Gio.ApplicationFlags.NON_UNIQUE)
        self.state_file = state_file
        self.launcher = launcher
        self.bus = None
        self.frame_pending = False
        self.pointer = None
        self.texture = None

    def do_activate(self):
        self.picture = Gtk.Picture(content_fit=Gtk.ContentFit.CONTAIN)
        self.status = Gtk.Label(label="Starting the isolated GNOME desktop…", margin_top=12)
        content = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        content.append(self.status)
        self.picture.set_vexpand(True)
        self.picture.set_hexpand(True)
        content.append(self.picture)

        self.window = Gtk.ApplicationWindow(
            application=self, title="GPUI Menu Harness · GNOME Wayland",
            default_width=1120, default_height=760, child=content,
        )
        motion = Gtk.EventControllerMotion()
        motion.connect("motion", self.move)
        self.picture.add_controller(motion)
        click = Gtk.GestureClick(button=Gdk.BUTTON_PRIMARY)
        click.connect("pressed", self.click)
        self.picture.add_controller(click)
        self.window.present()
        GLib.timeout_add(70, self.refresh)

    def call(self, method, arguments=None, callback=None):
        self.bus.call(
            INTERFACE, OBJECT_PATH, INTERFACE, method, arguments, None,
            Gio.DBusCallFlags.NONE, 2500, None, callback,
        )

    def refresh(self):
        if self.launcher.poll() is not None:
            if self.texture is not None:
                self.quit()
            else:
                self.status.set_label("The GNOME fixture exited. Check the launcher terminal.")
            return GLib.SOURCE_REMOVE

        if self.bus is None:
            if not self.state_file.exists():
                return GLib.SOURCE_CONTINUE
            state = Path(self.state_file.read_text().strip())
            address = (state / "bus-address").read_text().strip()
            flags = (
                Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT
                | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION
            )
            self.bus = Gio.DBusConnection.new_for_address_sync(address, flags, None, None)

        if self.pointer is not None:
            self.call("Move", GLib.Variant("(ii)", self.pointer))
            self.pointer = None
        if not self.frame_pending:
            self.frame_pending = True
            self.call("Frame", callback=self.show_frame)
        return GLib.SOURCE_CONTINUE

    def show_frame(self, bus, result):
        self.frame_pending = False
        first_frame = self.texture is None
        try:
            frame = bus.call_finish(result).get_child_value(0).get_data_as_bytes()
            self.texture = Gdk.Texture.new_from_bytes(frame)
        except GLib.Error as error:
            self.status.set_label(f"Waiting for the GNOME desktop: {error.message}")
            self.status.set_visible(True)
            return
        self.picture.set_paintable(self.texture)
        self.status.set_visible(False)
        if first_frame:
            print("Live GNOME viewport ready. Click View in the top bar inside the window.", flush=True)

    def remote_position(self, x, y):
        if self.texture is None:
            return None
        width, height = self.texture.get_width(), self.texture.get_height()
        widget_width, widget_height = self.picture.get_width(), self.picture.get_height()
        scale = min(widget_width / width, widget_height / height)
        if scale <= 0:
            return None
        remote_x = int((x - (widget_width - scale * width) / 2) / scale)
        remote_y = int((y - (widget_height - scale * height) / 2) / scale)
        if 0 <= remote_x < width and 0 <= remote_y < height:
            return (remote_x, remote_y)
        return None

    def move(self, _controller, x, y):
        self.pointer = self.remote_position(x, y)

    def click(self, _gesture, _count, x, y):
        position = self.remote_position(x, y)
        if position is not None:
            self.pointer = None
            self.call("Click", GLib.Variant("(ii)", position))


def main():
    fixture = Path(__file__).resolve().parent
    demo = Path(sys.argv[1]).resolve()
    if not os.access(demo, os.X_OK):
        sys.exit(f"GNOME fixture binary is missing or cannot execute: {demo}")

    with tempfile.TemporaryDirectory(prefix="gpui-menu-viewer.") as directory:
        state_file = Path(directory) / "session"
        environment = dict(os.environ, GPUI_MENU_STATE_FILE=str(state_file))
        launcher = subprocess.Popen(
            ["bash", str(fixture / "run-gnome.sh"), "--manual", str(demo)],
            env=environment,
            start_new_session=True,
        )
        try:
            return Viewer(state_file, launcher).run([])
        finally:
            if launcher.poll() is None:
                launcher.terminate()
                try:
                    launcher.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    launcher.kill()
                    launcher.wait()


if __name__ == "__main__":
    sys.exit(main())
