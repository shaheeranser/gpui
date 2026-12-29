//! Publishes GPUI application menus through the D-Bus menu protocol.

use std::{collections::HashMap, sync::Arc};

use ashpd::zbus::{self, OwnedVariant, Str, Structure, Variant, fdo, object_server::SignalEmitter};
use futures::{
    SinkExt as _,
    channel::{mpsc, oneshot},
};
use gpui::{
    Action, AnyWindowHandle, KeyBinding, Menu, MenuCommandState, MenuItem, Modifiers, SharedString,
    WindowId,
};
use parking_lot::Mutex;

type Properties = HashMap<String, OwnedVariant>;
type Layout = (i32, Properties, Vec<OwnedVariant>);
type Shortcut = Vec<Vec<String>>;

#[derive(Default)]
pub(super) struct AppMenus {
    pub(super) menus: Vec<Menu>,
    pub(super) will_open: Option<Box<dyn FnMut()>>,
    pub(super) validate:
        Option<Box<dyn FnMut(AnyWindowHandle, &dyn Action) -> Option<MenuCommandState>>>,
    pub(super) dispatch: Option<Box<dyn FnMut(AnyWindowHandle, &dyn Action)>>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct MenuItemId(i32);

impl MenuItemId {
    const ROOT: Self = Self(0);
}

enum ItemKind {
    Submenu(Vec<usize>),
    Separator,
    Command {
        action: Box<dyn Action>,
        checked: bool,
        available: bool,
        shortcut: Shortcut,
    },
}

struct Item {
    id: MenuItemId,
    label: SharedString,
    disabled: bool,
    kind: ItemKind,
}

impl Item {
    fn submenu(label: SharedString, disabled: bool) -> Self {
        Self {
            id: MenuItemId::ROOT,
            label,
            disabled,
            kind: ItemKind::Submenu(Vec::new()),
        }
    }

    fn children(&self) -> &[usize] {
        match &self.kind {
            ItemKind::Submenu(children) => children,
            ItemKind::Separator | ItemKind::Command { .. } => &[],
        }
    }

    fn same_position(&self, other: &Self) -> bool {
        self.label == other.label
            && match (&self.kind, &other.kind) {
                (ItemKind::Submenu(left), ItemKind::Submenu(right)) => left == right,
                (ItemKind::Separator, ItemKind::Separator) => true,
                (
                    ItemKind::Command { action: left, .. },
                    ItemKind::Command { action: right, .. },
                ) => left.partial_eq(right.as_ref()),
                _ => false,
            }
    }

    fn properties(&self) -> Properties {
        let mut properties = Properties::new();
        if self.id != MenuItemId::ROOT && !self.label.is_empty() {
            // The protocol interprets an underscore as a mnemonic marker.
            properties.insert(
                "label".into(),
                Str::from(self.label.replace('_', "__")).into(),
            );
        }
        let enabled = match &self.kind {
            ItemKind::Submenu(_) => {
                properties.insert("children-display".into(), Str::from("submenu").into());
                !self.disabled
            }
            ItemKind::Separator => {
                properties.insert("type".into(), Str::from("separator").into());
                false
            }
            ItemKind::Command {
                action: _,
                checked,
                available,
                shortcut,
            } => {
                if *checked {
                    properties.insert("toggle-type".into(), Str::from("checkmark").into());
                    properties.insert("toggle-state".into(), 1i32.into());
                }
                if !shortcut.is_empty() {
                    properties.insert(
                        "shortcut".into(),
                        OwnedVariant::try_from(Variant::from(shortcut.clone()))
                            .expect("a shortcut contains only owned strings"),
                    );
                }
                !self.disabled && *available
            }
        };
        properties.insert("enabled".into(), enabled.into());
        properties
    }
}

pub(super) struct MenuTree {
    items: Vec<Item>,
    next_id: i32,
    revision: u32,
}

#[derive(Default)]
pub(super) struct PropertyChanges {
    updated: Vec<(i32, Properties)>,
    removed: Vec<(i32, Vec<String>)>,
}

impl PropertyChanges {
    fn record(&mut self, id: MenuItemId, before: Properties, after: Properties) -> bool {
        let removed: Vec<String> = before
            .keys()
            .filter(|key| !after.contains_key(*key))
            .cloned()
            .collect();
        let updated: Properties = after
            .into_iter()
            .filter(|(key, value)| before.get(key) != Some(value))
            .collect();
        let changed = !removed.is_empty() || !updated.is_empty();
        if !removed.is_empty() {
            self.removed.push((id.0, removed));
        }
        if !updated.is_empty() {
            self.updated.push((id.0, updated));
        }
        changed
    }

    pub(super) fn is_empty(&self) -> bool {
        self.updated.is_empty() && self.removed.is_empty()
    }
}

pub(super) enum MenuChange {
    Layout(u32),
    Properties(PropertyChanges),
}

impl MenuTree {
    pub(super) fn new(menus: &[Menu]) -> Self {
        let mut tree = Self {
            items: vec![Item::submenu(SharedString::default(), false)],
            next_id: 1,
            revision: 0,
        };
        tree.replace(menus);
        tree
    }

    pub(super) fn replace(&mut self, menus: &[Menu]) -> MenuChange {
        let mut items = vec![Item::submenu(SharedString::default(), false)];
        for menu in menus {
            append_submenu(&mut items, 0, menu, false);
        }
        if self.items.len() == items.len()
            && self
                .items
                .iter()
                .zip(&items)
                .all(|(old, new)| old.same_position(new))
        {
            let mut changes = PropertyChanges::default();
            for (old, new) in self.items.iter_mut().zip(items) {
                let before = old.properties();
                old.disabled = new.disabled;
                if let (
                    ItemKind::Command { checked, .. },
                    ItemKind::Command {
                        checked: new_checked,
                        ..
                    },
                ) = (&mut old.kind, new.kind)
                {
                    *checked = new_checked;
                }
                changes.record(old.id, before, old.properties());
            }
            return MenuChange::Properties(changes);
        }

        // A panel can still hold an ID from a previous layout. Never reuse it for a new item.
        for item in items.iter_mut().skip(1) {
            item.id = MenuItemId(self.next_id);
            self.next_id = self
                .next_id
                .checked_add(1)
                .expect("D-Bus menu IDs exhausted");
        }
        self.items = items;
        self.revision = self.revision.wrapping_add(1);
        MenuChange::Layout(self.revision)
    }

    fn index(&self, id: MenuItemId) -> Option<usize> {
        if id == MenuItemId::ROOT {
            return Some(0);
        }
        let first = self.items.get(1)?.id.0;
        let offset = id.0.checked_sub(first)?;
        let index = usize::try_from(offset).ok()?.checked_add(1)?;
        (index < self.items.len()).then_some(index)
    }

    pub(super) fn action(&self, id: MenuItemId) -> Option<Box<dyn Action>> {
        let item = &self.items[self.index(id)?];
        if item.disabled {
            return None;
        }
        match &item.kind {
            ItemKind::Command { action, .. } => Some(action.boxed_clone()),
            ItemKind::Submenu(_) | ItemKind::Separator => None,
        }
    }

    pub(super) fn refresh(
        &mut self,
        roots: &[MenuItemId],
        mut validate: impl FnMut(&dyn Action) -> Option<MenuCommandState>,
    ) -> (Vec<i32>, Vec<i32>, PropertyChanges) {
        let mut updated_roots = Vec::new();
        let mut errors = Vec::new();
        let mut changes = PropertyChanges::default();
        let mut changed_items = HashMap::new();
        for &root in roots {
            let Some(index) = self.index(root) else {
                errors.push(root.0);
                continue;
            };
            let mut pending = vec![index];
            let mut updated = false;
            while let Some(index) = pending.pop() {
                let item = &mut self.items[index];
                pending.extend(item.children());
                let changed = *changed_items.entry(index).or_insert_with(|| {
                    let before = item.properties();
                    if let ItemKind::Command {
                        action,
                        available,
                        shortcut,
                        ..
                    } = &mut item.kind
                    {
                        let state = validate(action.as_ref());
                        *available = state.as_ref().is_some_and(|state| state.enabled);
                        *shortcut = state
                            .and_then(|state| state.binding)
                            .map_or_else(Vec::new, |binding| shortcut_for_binding(&binding));
                    }
                    changes.record(item.id, before, item.properties())
                });
                updated |= changed;
            }
            if updated {
                updated_roots.push(root.0);
            }
        }
        (updated_roots, errors, changes)
    }

    fn layout(&self, index: usize, depth: i32, property_names: &[String]) -> zbus::Result<Layout> {
        let item = &self.items[index];
        let mut children = Vec::new();
        if depth != 0 {
            for child in item.children() {
                let layout = self.layout(*child, depth.saturating_sub(1), property_names)?;
                children.push(OwnedVariant::try_from(Structure::from(layout))?);
            }
        }
        Ok((
            item.id.0,
            filtered_properties(item, property_names),
            children,
        ))
    }
}

fn append_child(items: &mut Vec<Item>, parent: usize, child: Item) -> usize {
    let index = items.len();
    let ItemKind::Submenu(children) = &mut items[parent].kind else {
        unreachable!("menu children always have a submenu parent");
    };
    children.push(index);
    items.push(child);
    index
}

fn append_submenu(items: &mut Vec<Item>, parent: usize, menu: &Menu, parent_disabled: bool) {
    let Menu {
        name,
        items: children,
        disabled,
    } = menu;
    let disabled = parent_disabled || *disabled;
    let parent = append_child(items, parent, Item::submenu(name.clone(), disabled));
    for child in children {
        match child {
            MenuItem::Submenu(menu) => append_submenu(items, parent, menu, disabled),
            MenuItem::Separator => {
                append_child(
                    items,
                    parent,
                    Item {
                        id: MenuItemId::ROOT,
                        label: SharedString::default(),
                        disabled: true,
                        kind: ItemKind::Separator,
                    },
                );
            }
            // GPUI currently only has the macOS Services system menu.
            MenuItem::SystemMenu(_) => {}
            MenuItem::Action {
                name,
                action,
                os_action: _,
                checked,
                disabled: item_disabled,
            } => {
                append_child(
                    items,
                    parent,
                    Item {
                        id: MenuItemId::ROOT,
                        label: name.clone(),
                        disabled: disabled || *item_disabled,
                        kind: ItemKind::Command {
                            action: action.boxed_clone(),
                            checked: *checked,
                            available: true,
                            shortcut: Vec::new(),
                        },
                    },
                );
            }
        }
    }
}

fn filtered_properties(item: &Item, property_names: &[String]) -> Properties {
    let mut properties = item.properties();
    if !property_names.is_empty() {
        properties.retain(|key, _| property_names.contains(key));
    }
    properties
}

fn shortcut_for_binding(binding: &KeyBinding) -> Shortcut {
    binding
        .keystrokes()
        .iter()
        .map(|keystroke| {
            let Modifiers {
                control,
                alt,
                shift,
                platform,
                function,
            } = *keystroke.modifiers();
            if function {
                return None;
            }
            let mut keys = Vec::new();
            for (active, name) in [
                (control, "Control"),
                (alt, "Alt"),
                (shift, "Shift"),
                (platform, "Super"),
            ] {
                if active {
                    keys.push(name.to_owned());
                }
            }
            let key = match keystroke.key() {
                "enter" => "Return".into(),
                "escape" => "Escape".into(),
                "space" => "space".into(),
                "tab" => "Tab".into(),
                "backspace" => "BackSpace".into(),
                "pageup" => "Page_Up".into(),
                "pagedown" => "Page_Down".into(),
                key if key.len() == 1 => key.to_ascii_uppercase(),
                key => {
                    let mut chars = key.chars();
                    let first = chars.next()?;
                    first.to_ascii_uppercase().to_string() + chars.as_str()
                }
            };
            keys.push(key);
            Some(keys)
        })
        .collect::<Option<_>>()
        .unwrap_or_default()
}

pub(super) enum Invocation {
    Click(MenuItemId),
    Refresh {
        ids: Vec<MenuItemId>,
        reply: oneshot::Sender<(Vec<i32>, Vec<i32>)>,
    },
}

/// Each exported object has its own window context, even though menus are set on the app.
pub(super) struct DbusMenu {
    pub(super) tree: Arc<Mutex<MenuTree>>,
    pub(super) window_id: WindowId,
    pub(super) invocations: mpsc::Sender<(WindowId, Invocation)>,
}

impl DbusMenu {
    async fn request_refresh(&self, ids: Vec<i32>) -> fdo::Result<(Vec<i32>, Vec<i32>)> {
        let (reply, response) = oneshot::channel();
        self.invocations
            .clone()
            .send((
                self.window_id,
                Invocation::Refresh {
                    ids: ids.into_iter().map(MenuItemId).collect(),
                    reply,
                },
            ))
            .await
            .map_err(|_| fdo::Error::Failed("menu window closed".into()))?;
        response
            .await
            .map_err(|_| fdo::Error::Failed("menu window closed".into()))
    }

    pub(super) async fn send_change(
        emitter: &SignalEmitter<'_>,
        change: MenuChange,
    ) -> zbus::Result<()> {
        match change {
            MenuChange::Layout(revision) => Self::layout_updated(emitter, revision, 0).await,
            MenuChange::Properties(changes) if !changes.is_empty() => {
                Self::items_properties_updated(emitter, changes.updated, changes.removed).await
            }
            MenuChange::Properties(_) => Ok(()),
        }
    }
}

#[zbus::interface(name = "com.canonical.dbusmenu", crate = "ashpd::zbus")]
impl DbusMenu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }

    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(out_args("revision", "layout"))]
    fn get_layout(
        &self,
        parent_id: i32,
        recursion_depth: i32,
        property_names: Vec<String>,
    ) -> fdo::Result<(u32, Layout)> {
        let tree = self.tree.lock();
        let index = tree
            .index(MenuItemId(parent_id))
            .ok_or_else(|| unknown_item(parent_id))?;
        Ok((
            tree.revision,
            tree.layout(index, recursion_depth, &property_names)?,
        ))
    }

    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        property_names: Vec<String>,
    ) -> Vec<(i32, Properties)> {
        let tree = self.tree.lock();
        if ids.is_empty() {
            return tree
                .items
                .iter()
                .map(|item| (item.id.0, filtered_properties(item, &property_names)))
                .collect();
        }
        ids.into_iter()
            .filter_map(|id| {
                let item = &tree.items[tree.index(MenuItemId(id))?];
                Some((id, filtered_properties(item, &property_names)))
            })
            .collect()
    }

    fn get_property(&self, id: i32, name: &str) -> fdo::Result<OwnedVariant> {
        let tree = self.tree.lock();
        let item = &tree.items[tree.index(MenuItemId(id)).ok_or_else(|| unknown_item(id))?];
        item.properties()
            .remove(name)
            .ok_or_else(|| fdo::Error::UnknownProperty(name.into()))
    }

    async fn event(
        &self,
        id: i32,
        event_id: &str,
        _data: OwnedVariant,
        _timestamp: u32,
    ) -> fdo::Result<()> {
        let id = MenuItemId(id);
        if self.tree.lock().index(id).is_none() {
            return Err(unknown_item(id.0));
        }
        if event_id == "clicked" {
            self.invocations
                .clone()
                .send((self.window_id, Invocation::Click(id)))
                .await
                .map_err(|_| fdo::Error::Failed("menu window closed".into()))?;
        }
        Ok(())
    }

    async fn event_group(&self, events: Vec<(i32, String, OwnedVariant, u32)>) -> Vec<i32> {
        let mut errors = Vec::new();
        for (id, event_id, data, timestamp) in events {
            if self.event(id, &event_id, data, timestamp).await.is_err() {
                errors.push(id);
            }
        }
        errors
    }

    async fn about_to_show(&self, id: i32) -> fdo::Result<bool> {
        let (updates, errors) = self.request_refresh(vec![id]).await?;
        if !errors.is_empty() {
            return Err(unknown_item(id));
        }
        Ok(!updates.is_empty())
    }

    #[zbus(out_args("updates_needed", "id_errors"))]
    async fn about_to_show_group(&self, ids: Vec<i32>) -> fdo::Result<(Vec<i32>, Vec<i32>)> {
        self.request_refresh(ids).await
    }

    #[zbus(signal)]
    async fn layout_updated(
        emitter: &SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn items_properties_updated(
        emitter: &SignalEmitter<'_>,
        updated: Vec<(i32, Properties)>,
        removed: Vec<(i32, Vec<String>)>,
    ) -> zbus::Result<()>;
}

fn unknown_item(id: i32) -> fdo::Error {
    fdo::Error::InvalidArgs(format!("unknown menu item {id}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linux::dbus_test::TestBus;
    use ashpd::zbus::{Connection, Proxy, connection::Builder};
    use futures::StreamExt as _;
    use gpui::NoAction;
    use std::time::Duration;

    fn menus(name: &str, checked: bool) -> Vec<Menu> {
        vec![
            Menu::new("View").items([
                MenuItem::action(name, NoAction).checked(checked),
                MenuItem::submenu(
                    Menu::new("Disabled")
                        .disabled(true)
                        .items([MenuItem::action("Cannot run", NoAction)]),
                ),
            ]),
        ]
    }

    #[test]
    fn updates_checkmarks_without_reassigning_ids() {
        let mut tree = MenuTree::new(&menus("Grid", true));
        let id = tree.items[2].id;
        let MenuChange::Properties(changes) = tree.replace(&menus("Grid", false)) else {
            panic!("unchecking a menu item must preserve its layout");
        };
        assert_eq!(tree.items[2].id, id);
        assert_eq!(changes.removed.len(), 1);
        assert_eq!(changes.removed[0].0, id.0);
        assert!(changes.removed[0].1.iter().any(|key| key == "toggle-state"));
        assert!(matches!(
            tree.replace(&menus("List", true)),
            MenuChange::Layout(_)
        ));
        assert_ne!(tree.items[2].id, id);
        assert!(tree.action(id).is_none());
    }

    #[test]
    fn refresh_respects_static_disabled_items_and_updates_shortcuts() {
        let mut tree = MenuTree::new(&menus("Grid", false));
        let grid = tree.items[2].id;
        let disabled = tree.items[4].id;
        let (updated, errors, changes) = tree.refresh(&[MenuItemId::ROOT], |_| {
            Some(MenuCommandState {
                enabled: true,
                binding: Some(KeyBinding::new("ctrl-g", NoAction, None)),
            })
        });
        assert_eq!(updated, [0]);
        assert!(errors.is_empty());
        assert!(!changes.is_empty());
        assert!(tree.action(grid).is_some());
        assert!(tree.action(disabled).is_none());
        assert_eq!(
            Shortcut::try_from(tree.items[2].properties().remove("shortcut").unwrap()).unwrap(),
            vec![vec!["Control".to_owned(), "G".to_owned()]],
        );
        assert!(!bool::try_from(tree.items[4].properties().remove("enabled").unwrap()).unwrap());
    }

    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "real D-Bus I/O needs a wall-clock watchdog"
    )]
    fn serves_the_menu_and_rejects_a_stale_click_over_a_private_bus() -> anyhow::Result<()> {
        async_io::block_on(futures::future::select(
            Box::pin(check_private_bus()),
            Box::pin(async {
                async_io::Timer::after(Duration::from_secs(10)).await;
                anyhow::bail!("timed out exercising the D-Bus menu");
            }),
        ))
        .factor_first()
        .0
    }

    async fn check_private_bus() -> anyhow::Result<()> {
        let (_bus, address) = TestBus::start()?;
        let tree = Arc::new(Mutex::new(MenuTree::new(&menus("Grid", false))));
        let item_id = tree.lock().items[2].id;
        let (invocations, mut requests) = mpsc::channel(4);
        let server = Builder::address(address.as_str())
            .serve_at(
                "/Menu",
                DbusMenu {
                    window_id: WindowId::default(),
                    tree: tree.clone(),
                    invocations,
                },
            )
            .build()
            .await?;
        let client: Connection = Builder::address(address.as_str()).build().await?;
        let proxy = Proxy::new(
            &client,
            server.unique_name().unwrap().clone(),
            "/Menu",
            "com.canonical.dbusmenu",
        )
        .await?;
        let (_revision, (root, _, children)): (u32, Layout) = proxy
            .call("GetLayout", &(0i32, 1i32, Vec::<String>::new()))
            .await?;
        assert_eq!(root, 0);
        assert_eq!(children.len(), 1);

        let showing = proxy.call::<_, _, bool>("AboutToShow", &(0i32,));
        let refresh = async {
            let Some((_, Invocation::Refresh { ids, reply })) = requests.next().await else {
                panic!("AboutToShow did not send a refresh request");
            };
            assert_eq!(ids, [MenuItemId::ROOT]);
            let _ = reply.send((vec![0], vec![]));
        };
        let (needs_update, ()) = futures::join!(showing, refresh);
        assert!(needs_update?);

        let call_proxy = &proxy;
        let click = |id: MenuItemId| async move {
            call_proxy
                .call::<_, _, ()>("Event", &(id.0, "clicked", OwnedVariant::from(0u32), 0u32))
                .await
        };
        click(item_id).await?;
        assert!(matches!(requests.next().await, Some((_, Invocation::Click(id))) if id == item_id));
        tree.lock().replace(&menus("List", false));
        assert!(click(item_id).await.is_err());
        // A new host can read the current tree after the previous host disconnects.
        drop(proxy);
        client.close().await?;
        let current_client = Builder::address(address.as_str()).build().await?;
        let current = Proxy::new(
            &current_client,
            server.unique_name().unwrap().clone(),
            "/Menu",
            "com.canonical.dbusmenu",
        )
        .await?;
        let properties: Vec<(i32, Properties)> = current
            .call("GetGroupProperties", &(Vec::<i32>::new(), vec!["label"]))
            .await?;
        assert!(properties.into_iter().any(|(id, mut properties)| {
            id != item_id.0
                && properties
                    .remove("label")
                    .and_then(|value| String::try_from(value).ok())
                    .as_deref()
                    == Some("List")
        }));
        Ok(())
    }
}
