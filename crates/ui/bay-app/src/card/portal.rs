use super::{headline, overlay_page};
use crate::window::BrowserWindow;
use bay_runtime::pages::NetworkSignIn;
use bay_theme::Theme;
use bay_theme::design::{Ground, space};
use bay_widgets::ui::{Button, ButtonKind};
use gpui::{AnyElement, div, prelude::*, px};

pub(super) fn sign_in(view: &BrowserWindow, theme: &Theme, tab_id: &str) -> AnyElement {
    let r = &theme.roles(Ground::Page);
    let (open, retry) = (view.shell.clone(), view.shell.clone());
    let (first, second) = (tab_id.to_owned(), tab_id.to_owned());
    overlay_page(theme)
        .children(headline(
            theme,
            "globe",
            "Sign in to this network",
            "Select your network in Wi-Fi settings and finish signing in. Then return here and try again.",
        ))
        .child(
            div().flex().flex_wrap().gap(px(space::SMALL))
                .child(Button::new("page-error-sign-in", "Open Wi-Fi Settings", r).kind(ButtonKind::Main)
                    .on_click(move |_, _, cx| open.read(cx).open_network_sign_in(&first)))
                .child(Button::new("page-error-retry", "Try Again", r)
                    .on_click(move |_, _, cx| {
                        retry.update(cx, |shell, cx| {
                            if shell.page_facts(&second).network_sign_in == NetworkSignIn::Required {
                                shell.page_facts_mut(&second).network_sign_in = NetworkSignIn::None;
                                shell.tab_command(&second, "reload");
                                cx.notify();
                            }
                        })
                    })),
        )
        .into_any_element()
}
