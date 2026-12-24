use crate::window::BrowserWindow;
use bay_runtime::pages::NetworkSignIn;
use bay_theme::design::{Roles, space};
use bay_widgets::ui::{Button, ButtonKind, Notice};
use gpui::{div, prelude::*, px};

pub(super) fn sign_in(view: &BrowserWindow, r: &Roles, tab_id: &str) -> Notice {
    let (open, retry) = (view.shell.clone(), view.shell.clone());
    let (first, second) = (tab_id.to_owned(), tab_id.to_owned());
    let settings = Button::new("page-error-sign-in", "Open Wi-Fi Settings", r)
        .kind(ButtonKind::Main)
        .on_click(move |_, _, cx| open.read(cx).open_network_sign_in(&first));
    let again = Button::new("page-error-retry", "Try Again", r).on_click(move |_, _, cx| {
        retry.update(cx, |shell, cx| {
            if shell.page_facts(&second).network_sign_in == NetworkSignIn::Required {
                shell.page_facts_mut(&second).network_sign_in = NetworkSignIn::None;
                shell.tab_command(&second, "reload");
                cx.notify();
            }
        })
    });
    Notice::empty("globe", "Sign in to this network", r)
        .detail("Select your network in Wi-Fi settings and finish signing in. Then return here and try again.")
        .action(
            div()
                .flex()
                .flex_wrap()
                .justify_center()
                .gap(px(space::SMALL))
                .child(settings)
                .child(again),
        )
}
