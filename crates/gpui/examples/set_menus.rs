#![cfg_attr(target_family = "wasm", no_main)]

#[path = "example_support/fonts.rs"]
mod example_support;

use gpui::{
    App, Context, FocusHandle, Global, KeyBinding, Menu, MenuItem, SystemMenuType, TitlebarOptions,
    Window, WindowOptions, actions, div, prelude::*, px, rgb,
};
use gpui_platform::application;

struct SetMenus {
    focus_handle: FocusHandle,
    window_number: usize,
    tabs: Vec<usize>,
    active_tab: usize,
    next_tab: usize,
}

impl Render for SetMenus {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = cx.global::<ViewMode>();
        div()
            .track_focus(&self.focus_handle)
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(cx.listener(|state, _: &NewTab, _, cx| {
                state.tabs.push(state.next_tab);
                state.next_tab += 1;
                state.active_tab = state.tabs.len() - 1;
                cx.notify();
            }))
            .on_action(cx.listener(|state, _: &CloseTab, window, cx| {
                if state.tabs.len() == 1 {
                    window.remove_window();
                    return;
                }
                state.tabs.remove(state.active_tab);
                state.active_tab = state.active_tab.min(state.tabs.len() - 1);
                cx.notify();
            }))
            .size_full()
            .bg(rgb(0xf5f6fa))
            .text_color(rgb(0x25283b))
            .flex()
            .flex_col()
            .gap_4()
            .p_6()
            .child(format!("Window {}", self.window_number))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .children(self.tabs.iter().enumerate().map(|(index, tab_number)| {
                        let selected = index == self.active_tab;
                        div()
                            .id(("tab", *tab_number))
                            .cursor_pointer()
                            .bg(rgb(if selected { 0xcdddfb } else { 0xffffff }))
                            .rounded_md()
                            .px_3()
                            .py_1()
                            .on_click(cx.listener(move |state, _, _, cx| {
                                state.active_tab = index;
                                cx.notify();
                            }))
                            .child(format!("Tab {tab_number}"))
                    })),
            )
            .child(div().text_xl().child(match mode {
                ViewMode::List => "View mode: List",
                ViewMode::Grid => "View mode: Grid",
            }))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .map(|cards| match mode {
                        ViewMode::List => cards.flex_col(),
                        ViewMode::Grid => cards.flex_wrap().max_w(px(380.)),
                    })
                    .children(["Saturn", "Mars", "Venus", "Neptune"].map(|planet| {
                        div()
                            .bg(rgb(0xffffff))
                            .rounded_md()
                            .p_3()
                            .map(|card| match mode {
                                ViewMode::List => card.w_full(),
                                ViewMode::Grid => card.w(px(176.)).h(px(84.)),
                            })
                            .child(planet)
                    })),
            )
    }
}

fn run_example() {
    application().run(|cx: &mut App| {
        if !example_support::load_fonts(cx) {
            return;
        }
        cx.set_global(ViewMode::List);
        cx.set_global(NextWindowNumber(1));
        cx.activate(true);
        let [new_window, new_tab, close_tab, close_window, quit] = if cfg!(target_os = "macos") {
            ["cmd-n", "cmd-t", "cmd-w", "cmd-shift-w", "cmd-q"]
        } else {
            ["ctrl-n", "ctrl-t", "ctrl-w", "ctrl-shift-w", "ctrl-q"]
        };
        cx.bind_keys([
            KeyBinding::new(new_window, NewWindow, None),
            KeyBinding::new(new_tab, NewTab, None),
            KeyBinding::new(close_tab, CloseTab, None),
            KeyBinding::new(close_window, CloseWindow, None),
            KeyBinding::new(quit, Quit, None),
        ]);
        cx.on_action(|_: &NewWindow, cx| open_window(cx));
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &ShowList, cx| set_view_mode(ViewMode::List, cx));
        cx.on_action(|_: &ShowGrid, cx| set_view_mode(ViewMode::Grid, cx));
        set_app_menus(cx);
        open_window(cx);
    });
}

struct NextWindowNumber(usize);

impl Global for NextWindowNumber {}

fn open_window(cx: &mut App) {
    let window_number = cx.update_global::<NextWindowNumber, _>(|next, _| {
        let number = next.0;
        next.0 += 1;
        number
    });
    cx.open_window(
        WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(format!("Set Menus Example · Window {window_number}").into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        move |window, cx| {
            cx.new(|cx| {
                let focus_handle = cx.focus_handle();
                focus_handle.focus(window, cx);
                cx.observe_global::<ViewMode>(|_, cx| cx.notify()).detach();
                SetMenus {
                    focus_handle,
                    window_number,
                    tabs: vec![1],
                    active_tab: 0,
                    next_tab: 2,
                }
            })
        },
    )
    .detach_and_log_err(cx);
}

#[cfg(not(target_family = "wasm"))]
fn main() {
    run_example();
}

#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    gpui_platform::web_init();
    run_example();
}

enum ViewMode {
    List,
    Grid,
}

impl Global for ViewMode {}

fn set_app_menus(cx: &App) {
    let mode = cx.global::<ViewMode>();
    cx.set_menus([
        Menu::new("Set Menus Example").items([
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Quit", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("New Window", NewWindow),
            MenuItem::action("New Tab", NewTab),
            MenuItem::separator(),
            MenuItem::action("Close Tab", CloseTab),
            MenuItem::action("Close Window", CloseWindow),
        ]),
        Menu::new("View").items([
            MenuItem::action("List", ShowList).checked(matches!(mode, ViewMode::List)),
            MenuItem::action("Grid", ShowGrid).checked(matches!(mode, ViewMode::Grid)),
            MenuItem::separator(),
            MenuItem::action("Disabled Item", ShowGrid).disabled(true),
        ]),
    ]);
}

actions!(
    set_menus,
    [
        CloseTab,
        CloseWindow,
        NewTab,
        NewWindow,
        Quit,
        ShowList,
        ShowGrid
    ]
);

fn set_view_mode(mode: ViewMode, cx: &mut App) {
    cx.set_global(mode);
    set_app_menus(cx);
}
