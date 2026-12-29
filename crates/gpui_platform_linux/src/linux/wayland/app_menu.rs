//! Associates D-Bus menus with the Wayland windows they control.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::{Rc, Weak},
    sync::Arc,
    time::Duration,
};

use ashpd::zbus::{Connection, OwnedObjectPath, object_server::SignalEmitter};
use futures::{FutureExt as _, StreamExt as _, channel::mpsc, pin_mut};
use gpui::{Action, AnyWindowHandle, Menu, MenuCommandState, Task, WindowId};
use parking_lot::Mutex;
use wayland_client::Proxy as _;
use wayland_protocols_plasma::appmenu::client::org_kde_kwin_appmenu::OrgKdeKwinAppmenu;

use crate::linux::{
    LinuxCommon,
    dbus_menu::{DbusMenu, Invocation, MenuChange, MenuTree},
};

pub(super) struct MenuExporter {
    commands: mpsc::UnboundedSender<Command>,
    _task: Task<()>,
}

enum Command {
    Open(WindowExport),
    Close(WindowId),
    Install(Vec<Menu>),
}

struct WindowExport {
    handle: AnyWindowHandle,
    path: OwnedObjectPath,
    appmenu: OrgKdeKwinAppmenu,
    tree: Arc<Mutex<MenuTree>>,
}

pub(super) struct WindowMenuRegistration {
    window_id: WindowId,
    appmenu: OrgKdeKwinAppmenu,
    commands: mpsc::UnboundedSender<Command>,
}

impl Drop for WindowMenuRegistration {
    fn drop(&mut self) {
        self.appmenu.release();
        let _ = self.commands.unbounded_send(Command::Close(self.window_id));
    }
}

impl MenuExporter {
    pub(super) fn new(common: &Rc<RefCell<LinuxCommon>>) -> Self {
        let (commands, receiver) = mpsc::unbounded();
        let executor = common.borrow().foreground_executor.clone();
        let menus = common.borrow().app_menus.menus.clone();
        let task = executor.spawn(run_exporter(Rc::downgrade(common), menus, receiver));
        Self {
            commands,
            _task: task,
        }
    }

    pub(super) fn register(
        &self,
        handle: AnyWindowHandle,
        appmenu: OrgKdeKwinAppmenu,
    ) -> WindowMenuRegistration {
        let window_id = handle.window_id();
        let path = OwnedObjectPath::try_from(format!("/org/gpui/MenuBar/{}", window_id.as_u64()))
            .expect("numeric window IDs always form valid object paths");
        let window = WindowExport {
            handle,
            path,
            appmenu: appmenu.clone(),
            tree: Arc::new(Mutex::new(MenuTree::new(&[]))),
        };
        let _ = self.commands.unbounded_send(Command::Open(window));
        WindowMenuRegistration {
            window_id,
            appmenu,
            commands: self.commands.clone(),
        }
    }

    pub(super) fn install(&self, menus: &[Menu]) {
        let _ = self
            .commands
            .unbounded_send(Command::Install(menus.to_vec()));
    }
}

type WindowInvocations = mpsc::Sender<(WindowId, Invocation)>;

async fn run_exporter(
    common: Weak<RefCell<LinuxCommon>>,
    mut menus: Vec<Menu>,
    mut commands: mpsc::UnboundedReceiver<Command>,
) {
    let Some(executor) = common
        .upgrade()
        .map(|common| common.borrow().foreground_executor.background_executor())
    else {
        return;
    };
    let mut windows = HashMap::new();
    loop {
        while menus.is_empty() || windows.is_empty() {
            let Some(command) = commands.next().await else {
                return;
            };
            apply_command(command, &mut menus, &mut windows, None).await;
        }
        let connection = match executor.spawn(Connection::session()).await {
            Ok(connection) => connection,
            Err(error) => {
                log::debug!("could not connect to the session bus for Wayland menus: {error}");
                let retry = executor.timer(Duration::from_secs(1)).fuse();
                pin_mut!(retry);
                loop {
                    futures::select! {
                        _ = retry => break,
                        command = commands.next().fuse() => {
                            let Some(command) = command else { return };
                            apply_command(command, &mut menus, &mut windows, None).await;
                        }
                    }
                    if menus.is_empty() || windows.is_empty() {
                        break;
                    }
                }
                continue;
            }
        };

        let (invocations, mut requests) = mpsc::channel(32);
        for window in windows.values() {
            window.publish(&connection, &invocations).await;
        }
        let closed = connection.closed().fuse();
        pin_mut!(closed);
        // A new connection gets a new request channel, so a request from the old bus
        // cannot run after the new addresses are published.
        while !windows.is_empty() {
            futures::select_biased! {
                _ = closed => break,
                command = commands.next().fuse() => {
                    let Some(command) = command else { return };
                    apply_command(command, &mut menus, &mut windows, Some((&connection, &invocations))).await;
                }
                event = requests.next().fuse() => {
                    let Some((window_id, invocation)) = event else { break };
                    let Some(window) = windows.get(&window_id) else { continue };
                    let Some(common) = common.upgrade() else { return };
                    window.invoke(&common, &connection, invocation).await;
                }
            }
        }
    }
}

async fn apply_command(
    command: Command,
    menus: &mut Vec<Menu>,
    windows: &mut HashMap<WindowId, WindowExport>,
    session: Option<(&Connection, &WindowInvocations)>,
) {
    match command {
        Command::Open(window) => {
            window.tree.lock().replace(menus);
            if let Some((connection, invocations)) = session {
                window.publish(connection, invocations).await;
            }
            windows.insert(window.handle.window_id(), window);
        }
        Command::Close(window_id) => {
            if let (Some(window), Some((connection, _))) = (windows.remove(&window_id), session)
                && let Err(error) = connection
                    .object_server()
                    .remove::<DbusMenu, _>(&window.path)
                    .await
            {
                log::debug!("could not remove Wayland menu at {}: {error}", window.path);
            }
        }
        Command::Install(new_menus) => {
            *menus = new_menus;
            for window in windows.values() {
                let change = window.tree.lock().replace(menus);
                if let Some((connection, _)) = session {
                    window.send_change(connection, change).await;
                }
            }
        }
    }
}

impl WindowExport {
    async fn publish(&self, connection: &Connection, invocations: &WindowInvocations) {
        let Some(bus_name) = connection.unique_name() else {
            return;
        };
        let menu = DbusMenu {
            window_id: self.handle.window_id(),
            tree: self.tree.clone(),
            invocations: invocations.clone(),
        };
        if let Err(error) = connection.object_server().at(&self.path, menu).await {
            log::debug!("could not publish Wayland menu at {}: {error}", self.path);
            return;
        }
        if self.appmenu.is_alive() {
            self.appmenu
                .set_address(bus_name.to_string(), self.path.to_string());
        }
    }

    async fn send_change(&self, connection: &Connection, change: MenuChange) {
        let result = match SignalEmitter::new(connection, &self.path) {
            Ok(emitter) => DbusMenu::send_change(&emitter, change).await,
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            log::debug!("could not update Wayland menu at {}: {error}", self.path);
        }
    }

    async fn invoke(
        &self,
        common: &RefCell<LinuxCommon>,
        connection: &Connection,
        invocation: Invocation,
    ) {
        match invocation {
            Invocation::Click(id) => {
                let action = self.tree.lock().action(id);
                if let Some(action) = action
                    && command_state(common, self.handle, action.as_ref())
                        .is_some_and(|state| state.enabled)
                {
                    let dispatch = common.borrow_mut().app_menus.dispatch.take();
                    if let Some(mut dispatch) = dispatch {
                        dispatch(self.handle, action.as_ref());
                        common
                            .borrow_mut()
                            .app_menus
                            .dispatch
                            .get_or_insert(dispatch);
                    }
                }
            }
            Invocation::Refresh { ids, reply } => {
                let will_open = common.borrow_mut().app_menus.will_open.take();
                if let Some(mut will_open) = will_open {
                    will_open();
                    common
                        .borrow_mut()
                        .app_menus
                        .will_open
                        .get_or_insert(will_open);
                }
                let (updated, errors, changes) = self
                    .tree
                    .lock()
                    .refresh(&ids, |action| command_state(common, self.handle, action));
                self.send_change(connection, MenuChange::Properties(changes))
                    .await;
                let _ = reply.send((updated, errors));
            }
        }
    }
}

fn command_state(
    common: &RefCell<LinuxCommon>,
    window: AnyWindowHandle,
    action: &dyn Action,
) -> Option<MenuCommandState> {
    let mut validate = common.borrow_mut().app_menus.validate.take()?;
    let result = validate(window, action);
    common
        .borrow_mut()
        .app_menus
        .validate
        .get_or_insert(validate);
    result
}
