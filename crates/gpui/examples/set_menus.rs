#![cfg_attr(target_family = "wasm", no_main)]

#[path = "example_support/fonts.rs"]
mod example_support;

use gpui::{
    App, Context, Global, Menu, MenuItem, SystemMenuType, TitlebarOptions, Window, WindowOptions,
    actions, div, prelude::*, px, rgb,
};
use gpui_platform::application;

struct SetMenus;

impl Render for SetMenus {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = cx.global::<ViewMode>();
        div()
            .size_full()
            .bg(rgb(0xf5f6fa))
            .text_color(rgb(0x25283b))
            .flex()
            .flex_col()
            .gap_4()
            .p_6()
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
        cx.activate(true);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &ShowList, cx| set_view_mode(ViewMode::List, cx));
        cx.on_action(|_: &ShowGrid, cx| set_view_mode(ViewMode::Grid, cx));
        set_app_menus(cx);
        cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Set Menus Example".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|cx| {
                    cx.observe_global::<ViewMode>(|_, cx| cx.notify()).detach();
                    SetMenus
                })
            },
        )
        .detach_and_log_err(cx);
    });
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
        Menu::new("View").items([
            MenuItem::action("List", ShowList).checked(matches!(mode, ViewMode::List)),
            MenuItem::action("Grid", ShowGrid).checked(matches!(mode, ViewMode::Grid)),
            MenuItem::separator(),
            MenuItem::action("Disabled Item", ShowGrid).disabled(true),
        ]),
    ]);
}

actions!(set_menus, [Quit, ShowList, ShowGrid]);

fn set_view_mode(mode: ViewMode, cx: &mut App) {
    cx.set_global(mode);
    set_app_menus(cx);
}
