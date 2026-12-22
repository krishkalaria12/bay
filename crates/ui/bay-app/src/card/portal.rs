use super::{headline, overlay_page, prompt_button};
use crate::window::BrowserWindow;
use bay_runtime::pages::NetworkSignIn;
use bay_theme::Theme;
use gpui::{AnyElement, div, prelude::*, px};

pub(super) fn sign_in(view: &BrowserWindow, theme: &Theme, tab_id: &str) -> AnyElement {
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
            div().flex().flex_wrap().gap(px(8.))
                .child(prompt_button("page-error-sign-in", "Open Wi-Fi Settings", true, theme)
                    .on_click(move |_, _, cx| open.read(cx).open_network_sign_in(&first)))
                .child(prompt_button("page-error-retry", "Try Again", false, theme)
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
