import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Shell from 'gi://Shell';
import St from 'gi://St';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';

const MENU_INTERFACE = 'com.canonical.dbusmenu';
const CONTROL_INTERFACE = 'org.gpui.MenuFixture';
const CONTROL_PATH = '/org/gpui/MenuFixture';
const CONTROL_XML = '<node><interface name="org.gpui.MenuFixture">' +
    '<method name="Prepare"/>' +
    '<method name="Open"><arg name="submenu" type="s" direction="in"/></method>' +
    '<method name="Activate"><arg name="label" type="s" direction="in"/></method>' +
    '<method name="ShowDesktop"/>' +
    '<method name="Click"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>' +
    '<method name="Move"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>' +
    '<method name="Frame"><arg name="png" type="ay" direction="out"/></method>' +
    '<method name="Capture"><arg name="filename" type="s" direction="in"/></method>' +
    '</interface></node>';

export default class GpuiMenuFixture extends Extension {
    enable() {
        this._menuButtons = new Map();
        this._items = new Map();
        // The virtual Wayland seat needs a keyboard to report which window has focus.
        const seat = Clutter.get_default_backend().get_default_seat();
        this._keyboard = seat.create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE);
        // The control object drives the real Shell menu actors during the disposable demo.
        this._control = Gio.DBusExportedObject.wrapJSObject(CONTROL_XML, this);
        this._control.export(Gio.DBus.session, CONTROL_PATH);
        this._name = Gio.bus_own_name_on_connection(
            Gio.DBus.session, CONTROL_INTERFACE, Gio.BusNameOwnerFlags.NONE, null, null);
    }

    disable() {
        Gio.bus_unown_name(this._name);
        this._control.unexport();
        for (const {button} of this._menuButtons.values())
            button.destroy();
        this._menuButtons = null;
        this._keyboard = null;
    }

    _menuAddress() {
        const addressFile = GLib.getenv('GPUI_MENU_FIXTURE_ADDRESS');
        const [, contents] = Gio.File.new_for_path(addressFile).load_contents(null);
        return new TextDecoder().decode(contents).trim().split(/\s+/);
    }

    async _call([busName, path], method, signature, args) {
        return new Promise((resolve, reject) => {
            Gio.DBus.session.call(busName, path, MENU_INTERFACE, method,
                new GLib.Variant(signature, args), null, Gio.DBusCallFlags.NONE, 4000, null,
                (connection, result) => {
                    try {
                        resolve(connection.call_finish(result).deepUnpack());
                    } catch (error) {
                        reject(error);
                    }
                });
        });
    }

    _refresh() {
        if (!this._refreshing) {
            this._refreshing = this._loadMenu().finally(() => { this._refreshing = null; });
        }
        return this._refreshing;
    }

    async _loadMenu() {
        const address = this._menuAddress();
        await this._call(address, 'AboutToShow', '(i)', [0]);
        const [, layout] = await this._call(address, 'GetLayout', '(iias)', [0, -1, []]);
        if (!this._menuButtons)
            return;

        const menus = layout[2].map(entry => entry.deepUnpack());
        const ids = new Set(menus.map(([id]) => id));
        for (const [id, {button}] of this._menuButtons) {
            if (!ids.has(id)) {
                button.destroy();
                this._menuButtons.delete(id);
            }
        }

        this._items.clear();
        for (const [index, [id, properties, children]] of menus.entries()) {
            const label = properties.label?.deepUnpack().replaceAll('__', '_') ?? '';
            let entry = this._menuButtons.get(id);
            if (!entry) {
                const button = new PanelMenu.Button(0, label);
                button.add_child(new St.Label({text: label, y_align: Clutter.ActorAlign.CENTER}));
                Main.panel.addToStatusArea(`${this.uuid}-${id}`, button, index + 1, 'left');
                button.menu.connect('open-state-changed', (_menu, open) => {
                    if (open)
                        this._refresh().catch(error => console.error(error));
                });
                entry = {button, label};
                this._menuButtons.set(id, entry);
            }
            const enabled = properties.enabled?.deepUnpack() ?? true;
            entry.button.reactive = enabled;
            entry.button.can_focus = enabled;
            entry.button.menu.removeAll();
            for (const child of children)
                this._addItem(entry.button.menu, child, address);
        }
    }

    _addItem(menu, entry, address) {
        const [id, properties, children] = entry.deepUnpack();
        const label = properties.label?.deepUnpack().replaceAll('__', '_') ?? '';
        const enabled = properties.enabled?.deepUnpack() ?? true;
        let item;
        if (properties.type?.deepUnpack() === 'separator') {
            item = new PopupMenu.PopupSeparatorMenuItem();
        } else if (properties['children-display']?.deepUnpack() === 'submenu') {
            item = new PopupMenu.PopupSubMenuMenuItem(label);
            for (const child of children)
                this._addItem(item.menu, child, address);
        } else {
            item = new PopupMenu.PopupMenuItem(label);
            if (properties['toggle-state']?.deepUnpack() === 1)
                item.setOrnament(PopupMenu.Ornament.CHECK);
            item.connect('activate', () => {
                this._lastClick = this._call(address, 'Event', '(isvu)', [
                    id, 'clicked', new GLib.Variant('s', ''), 0,
                ]);
                this._lastClick.catch(error => console.error(error));
            });
            this._items.set(label, {item, enabled});
        }
        item.setSensitive(enabled);
        menu.addMenuItem(item);
    }

    _respond(invocation, task) {
        task.then(() => invocation.return_value(null))
            .catch(error => invocation.return_dbus_error(
                CONTROL_INTERFACE + '.Failed', error.message));
    }

    PrepareAsync(_args, invocation) {
        this._respond(invocation, this._refresh());
    }

    OpenAsync([label], invocation) {
        this._respond(invocation, (async () => {
            Main.overview.hide();
            await this._refresh();
            const entry = Array.from(this._menuButtons.values()).find(menu => menu.label === label);
            if (!entry?.button.reactive)
                throw new Error('Top-level menu is absent or disabled');
            entry.button.menu.open();
        })());
    }

    ActivateAsync([label], invocation) {
        this._respond(invocation, (async () => {
            const entry = this._items.get(label);
            if (!entry?.enabled)
                throw new Error('Menu item is absent or disabled');
            this._lastClick = null;
            entry.item.activate(null);
            if (!this._lastClick)
                throw new Error('The Shell menu item did not activate');
            await this._lastClick;
        })());
    }

    ShowDesktop() {
        Main.overview.hide();
        const window = global.get_window_actors()[0]?.meta_window;
        if (window)
            Main.activateWindow(window);
    }

    Move(x, y) {
        if (!this._pointer) {
            const seat = Clutter.get_default_backend().get_default_seat();
            this._pointer = seat.create_virtual_device(Clutter.InputDeviceType.POINTER_DEVICE);
        }
        this._pointer.notify_absolute_motion(GLib.get_monotonic_time(), x, y);
    }

    ClickAsync([x, y], invocation) {
        this._respond(invocation, new Promise(resolve => {
            this.Move(x, y);
            GLib.timeout_add(GLib.PRIORITY_DEFAULT, 130, () => {
                this._pointer.notify_button(
                    GLib.get_monotonic_time(), Clutter.BUTTON_PRIMARY, Clutter.ButtonState.PRESSED);
                GLib.timeout_add(GLib.PRIORITY_DEFAULT, 50, () => {
                    this._pointer.notify_button(
                        GLib.get_monotonic_time(), Clutter.BUTTON_PRIMARY, Clutter.ButtonState.RELEASED);
                    resolve();
                    return GLib.SOURCE_REMOVE;
                });
                return GLib.SOURCE_REMOVE;
            });
        }));
    }

    FrameAsync(_args, invocation) {
        const screenshot = new Shell.Screenshot();
        const stream = Gio.MemoryOutputStream.new_resizable();
        screenshot.screenshot(false, stream, (source, result) => {
            try {
                screenshot.screenshot_finish(result);
                stream.close(null);
                invocation.return_value(new GLib.Variant('(ay)', [stream.steal_as_bytes().get_data()]));
            } catch (error) {
                invocation.return_dbus_error(CONTROL_INTERFACE + '.Failed', error.message);
            }
        });
    }

    CaptureAsync([filename], invocation) {
        const screenshot = new Shell.Screenshot();
        this._respond(invocation, new Promise((resolve, reject) => {
            const stream = Gio.File.new_for_path(filename).replace(
                null, false, Gio.FileCreateFlags.REPLACE_DESTINATION, null);
            screenshot.screenshot(true, stream, (source, result) => {
                try {
                    source.screenshot_finish(result);
                    stream.close(null);
                    resolve();
                } catch (error) {
                    reject(error);
                }
            });
        }));
    }
}
