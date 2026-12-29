//! Publishes GPUI application menus through the D-Bus menu protocol.

use std::collections::HashMap;

use ashpd::zbus::{OwnedVariant, Str};
use gpui::{Action, Menu, MenuItem, SharedString};

type Properties = HashMap<String, OwnedVariant>;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct MenuItemId(i32);

impl MenuItemId {
    const ROOT: Self = Self(0);
}

enum ItemKind {
    Submenu(Vec<usize>),
    Separator,
    Command {
        action: Box<dyn Action>,
        checked: bool,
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
            ItemKind::Command { action: _, checked } => {
                if *checked {
                    properties.insert("toggle-type".into(), Str::from("checkmark").into());
                    properties.insert("toggle-state".into(), 1i32.into());
                }
                !self.disabled
            }
        };
        properties.insert("enabled".into(), enabled.into());
        properties
    }
}

struct MenuTree {
    items: Vec<Item>,
    next_id: i32,
    revision: u32,
}

#[derive(Default)]
struct PropertyChanges {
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
}

enum MenuChange {
    Layout(u32),
    Properties(PropertyChanges),
}

impl MenuTree {
    fn new(menus: &[Menu]) -> Self {
        let mut tree = Self {
            items: vec![Item::submenu(SharedString::default(), false)],
            next_id: 1,
            revision: 0,
        };
        tree.replace(menus);
        tree
    }

    fn replace(&mut self, menus: &[Menu]) -> MenuChange {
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

    fn action(&self, id: MenuItemId) -> Option<Box<dyn Action>> {
        let item = &self.items[self.index(id)?];
        if item.disabled {
            return None;
        }
        match &item.kind {
            ItemKind::Command { action, .. } => Some(action.boxed_clone()),
            ItemKind::Submenu(_) | ItemKind::Separator => None,
        }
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
                        },
                    },
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::NoAction;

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
            MenuChange::Layout(2)
        ));
        assert_ne!(tree.items[2].id, id);
        assert!(tree.action(id).is_none());
    }
}
