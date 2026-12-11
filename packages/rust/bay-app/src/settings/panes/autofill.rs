//! Settings › Autofill (components/settings/panes/Autofill.tsx): whether addresses and cards are saved and filled, and
//! a space's saved ones, each opening its sheet.

use std::rc::Rc;

use bay_runtime::settings_panes::autofill::{self as model, Address, Card};
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, Entity, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};
use serde_json::{Value, json};

use super::data::{self, Sheet, ask};
use super::kit::{self, Kind};
use crate::prompts::{ConfirmOptions, SETTINGS, when_confirmed_in};
use crate::settings::SettingsWindow;
use crate::settings::controls::centered;
use crate::settings::controls::{group, icon_row, row, toggle};

/// Add Address, or a saved one edited (AddressSheet).
pub struct AddressSheet {
    identity: Rc<()>,
    profile: String,
    saved: Option<Address>,
    fields: Vec<(&'static str, Entity<TextInput>)>,
}

/// Add Card, or a saved one (CardSheet): its number hidden until shown (None), or the field.
pub struct CardSheet {
    identity: Rc<()>,
    profile: String,
    saved: Option<Card>,
    number: Option<Entity<TextInput>>,
    name: Entity<TextInput>,
    month: String,
    year: String,
    error: String,
}

pub(super) fn keyboard_field(view: &SettingsWindow, window: &gpui::Window, cx: &gpui::App) -> bool {
    use gpui::Focusable;
    match view.data.sheet.as_ref() {
        Some(Sheet::Address(sheet)) => sheet
            .fields
            .iter()
            .any(|(_, f)| f.focus_handle(cx).is_focused(window)),
        _ => false,
    }
}

fn load(view: &mut SettingsWindow, profile: &str, cx: &mut Context<SettingsWindow>) {
    let switches = view.data.autofill_on.want(profile);
    if view.data.addresses.want(profile) {
        let key = profile.to_owned();
        ask(
            view,
            "nn_autofill_addresses",
            profile,
            json!({}),
            cx,
            move |this, a, cx| {
                this.data
                    .addresses
                    .answer(&key, Address::parse_list(&a).unwrap_or_default());
                // The preferences follow the list, which starts the profile's request context.
                if switches && this.data.autofill_on.is_for(&key) {
                    read_switches(this, &key, cx);
                }
            },
        );
    } else if switches {
        read_switches(view, profile, cx);
    }
    let cards = |a: &Value| Card::parse_list(a).unwrap_or_default();
    super::data::fetch(
        view,
        |d| &mut d.cards,
        "nn_autofill_cards",
        profile,
        json!({}),
        cards,
        cx,
    );
}

fn read_switches(this: &SettingsWindow, profile: &str, cx: &mut Context<SettingsWindow>) {
    let key = profile.to_owned();
    ask(
        this,
        "nn_prefs_get",
        profile,
        json!({ "name": "autofill.profile_enabled" }),
        cx,
        move |this, a, cx| {
            if !this.data.autofill_on.is_for(&key) {
                return;
            }
            let addresses = a.get("value").and_then(Value::as_bool).unwrap_or(true);
            let profile = key.clone();
            ask(
                this,
                "nn_prefs_get",
                &profile,
                json!({ "name": "autofill.credit_card_enabled" }),
                cx,
                move |this, c, _| {
                    let cards = c.get("value").and_then(Value::as_bool).unwrap_or(true);
                    this.data.autofill_on.answer(&key, (addresses, cards));
                },
            );
        },
    );
}

fn switch(
    profile: &str,
    on: Option<(bool, bool)>,
    cards: bool,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let value = on.is_none_or(|(a, c)| if cards { c } else { a });
    let pref = if cards {
        "autofill.credit_card_enabled"
    } else {
        "autofill.profile_enabled"
    };
    let key = profile.to_owned();
    toggle(
        SharedString::from(format!("autofill-{pref}")),
        value,
        on.is_none(),
        theme,
    )
    .aria_label(if cards {
        "Save and fill payment methods"
    } else {
        "Save and fill addresses"
    })
    .when(on.is_some(), |t| {
        t.on_click(cx.listener(move |this, _, _, cx| {
            let key = key.clone();
            ask(
                this,
                "nn_prefs_set",
                &key.clone(),
                json!({ "name": pref, "value": !value }),
                cx,
                move |this, _, _| {
                    if let Some((a, c)) = this.data.autofill_on.value {
                        let next = if cards { (a, !value) } else { (!value, c) };
                        this.data.autofill_on.answer(&key, next);
                    }
                },
            );
        }))
    })
    .into_any_element()
}

/// A card network's badge (NetworkBadge).
fn badge(network: &str) -> AnyElement {
    let (label, fill) = model::badge(network);
    let inner = if network == "mastercard" {
        div()
            .flex()
            .child(
                div()
                    .size(px(10.))
                    .rounded(px(5.))
                    .bg(color("#EB001B"))
                    .mr(px(-3.5)),
            )
            .child(
                div()
                    .size(px(10.))
                    .rounded(px(5.))
                    .bg(color("#F79E1B"))
                    .opacity(0.9),
            )
            .into_any_element()
    } else if label.is_empty() {
        Icon::new("creditcard.fill")
            .size(10.)
            .color(gpui::white().into())
            .into_any_element()
    } else {
        div()
            .text_size(px(if label.len() > 3 { 7.5 } else { 8. }))
            .font_weight(gpui::FontWeight::EXTRA_BOLD)
            .when(network == "visa", |d| d.italic())
            .text_color(gpui::white())
            .child(label)
            .into_any_element()
    };
    div()
        .w(px(28.))
        .h(px(19.))
        .rounded(px(3.5))
        .bg(color(fill))
        .flex()
        .items_center()
        .justify_center()
        .child(inner)
        .into_any_element()
}

pub(super) fn pane(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let space = kit::shown_space(view, "autofill", cx);
    let profile = data::profile_of(view, &space, cx);
    load(view, &profile, cx);
    let on = view.data.autofill_on.value;
    let picker = kit::space_picker(view, "autofill", theme, cx);
    let today = model::this_month();
    let mut out = vec![
        kit::header(
            theme,
            "Autofill",
            Some(&format!(
                "Addresses and cards you save are offered when you fill in a form, separately for each space. Card numbers are kept in {}.",
                model::CARD_STORE
            )),
            picker,
        ),
        group(
            theme,
            vec![
                row(
                    theme,
                    "Save and fill addresses",
                    Some("Names, addresses, email addresses and phone numbers."),
                    Some(switch(&profile, on, false, theme, cx)),
                ),
                row(
                    theme,
                    "Save and fill credit cards",
                    Some(
                        "Filling in or showing a card number asks for Touch ID or your login password.",
                    ),
                    Some(switch(&profile, on, true, theme, cx)),
                ),
            ],
        ),
    ];
    let add_address = {
        let p = profile.clone();
        kit::action(
            "add-address",
            "Add Address…",
            Kind::Default,
            true,
            theme,
            cx.listener(move |this, _, window, cx| open_address(this, &p, None, window, cx)),
        )
    };
    out.push(kit::header(theme, "Addresses", None, Some(add_address)));
    let addresses = view.data.addresses.value.clone();
    out.push(group(
        theme,
        match addresses {
            Some(list) if list.is_empty() => vec![row(
                theme,
                "No saved addresses",
                Some("Addresses you enter in forms can be saved here."),
                None,
            )],
            list => list
                .unwrap_or_default()
                .into_iter()
                .map(|a| {
                    let p = profile.clone();
                    let icon = centered()
                        .size(px(22.))
                        .flex_none()
                        .child(
                            Icon::new("person.crop.circle")
                                .size(15.)
                                .color(color(&theme.icon)),
                        )
                        .into_any_element();
                    let shown = icon_row(theme, icon, &a.title(), Some(&a.summary()), None);
                    kit::pressable_row(
                        SharedString::from(format!("address-{}", a.id)),
                        theme,
                        shown,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        open_address(this, &p, Some(a.clone()), window, cx)
                    }))
                    .into_any_element()
                })
                .collect(),
        },
    ));
    let add_card = {
        let p = profile.clone();
        kit::action(
            "add-card",
            "Add Card…",
            Kind::Default,
            true,
            theme,
            cx.listener(move |this, _, window, cx| open_card(this, &p, None, window, cx)),
        )
    };
    out.push(kit::header(theme, "Credit Cards", None, Some(add_card)));
    let cards = view.data.cards.value.clone();
    out.push(group(
        theme,
        match cards {
            Some(list) if list.is_empty() => vec![row(
                theme,
                "No saved cards",
                Some("Cards you enter at checkout can be saved here."),
                None,
            )],
            list => list
                .unwrap_or_default()
                .into_iter()
                .map(|c| {
                    let p = profile.clone();
                    let shown = icon_row(
                        theme,
                        badge(&c.network),
                        &c.title(),
                        Some(&c.summary(today)),
                        None,
                    );
                    kit::pressable_row(SharedString::from(format!("card-{}", c.id)), theme, shown)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            open_card(this, &p, Some(c.clone()), window, cx)
                        }))
                        .into_any_element()
                })
                .collect(),
        },
    ));
    out
}

fn open_address(
    this: &mut SettingsWindow,
    profile: &str,
    saved: Option<Address>,
    window: &mut gpui::Window,
    cx: &mut Context<SettingsWindow>,
) {
    let values = saved.clone().unwrap_or_default().field_values();
    let fields: Vec<_> = values
        .iter()
        .map(|(key, value)| (*key, kit::text_field("", value, cx)))
        .collect();
    if saved.is_none()
        && let Some((_, first)) = fields.first()
    {
        gpui::Focusable::focus_handle(first.read(cx), cx).focus(window, cx);
    }
    this.data.sheet = Some(Sheet::Address(AddressSheet {
        identity: Rc::new(()),
        profile: profile.to_owned(),
        saved,
        fields,
    }));
    cx.notify();
}

/// A number field that keeps what's typed in its groups.
fn number_field(text: &str, cx: &mut Context<SettingsWindow>) -> Entity<TextInput> {
    let field = kit::text_field("1234 5678 9012 3456", text, cx);
    cx.subscribe(&field, |this, field, _: &TextChanged, cx| {
        let typed = field.read(cx).text().to_owned();
        let formatted = model::typed_card_number(&typed);
        if formatted != typed {
            field.update(cx, |f, cx| {
                f.set_text(formatted, cx);
                f.move_to_end(cx);
            });
        }
        if let Some(Sheet::Card(sheet)) = this.data.sheet.as_mut() {
            sheet.error.clear();
        }
    })
    .detach();
    field
}

fn open_card(
    this: &mut SettingsWindow,
    profile: &str,
    saved: Option<Card>,
    window: &mut gpui::Window,
    cx: &mut Context<SettingsWindow>,
) {
    let number = saved.is_none().then(|| number_field("", cx));
    if let Some(n) = &number {
        gpui::Focusable::focus_handle(n.read(cx), cx).focus(window, cx);
    }
    let name = kit::text_field(
        "",
        saved.as_ref().and_then(|c| c.name.as_deref()).unwrap_or(""),
        cx,
    );
    this.data.sheet = Some(Sheet::Card(CardSheet {
        identity: Rc::new(()),
        profile: profile.to_owned(),
        month: saved
            .as_ref()
            .and_then(|c| c.exp_month)
            .map(|m| m.to_string())
            .unwrap_or_default(),
        year: saved
            .as_ref()
            .and_then(|c| c.exp_year)
            .map(|y| y.to_string())
            .unwrap_or_default(),
        saved,
        number,
        name,
        error: String::new(),
    }));
    cx.notify();
}

fn changed(this: &mut SettingsWindow, identity: &Rc<()>) {
    this.data.addresses.reset();
    this.data.cards.reset();
    // The switches are read again with the list.
    this.data.autofill_on.reset();
    let current = match this.data.sheet.as_ref() {
        Some(Sheet::Address(sheet)) => Some(&sheet.identity),
        Some(Sheet::Card(sheet)) => Some(&sheet.identity),
        _ => None,
    };
    if current.is_some_and(|current| Rc::ptr_eq(current, identity)) {
        this.data.sheet = None;
    }
}

pub(super) fn save_address(this: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(Sheet::Address(sheet)) = this.data.sheet.as_ref() else {
        return;
    };
    let values: Vec<(&str, String)> = sheet
        .fields
        .iter()
        .map(|(k, f)| (*k, f.read(cx).text().to_owned()))
        .collect();
    let Some(address) =
        model::address_to_save(&values, sheet.saved.as_ref().map(|a| a.id.as_str()))
    else {
        return;
    };
    let profile = sheet.profile.clone();
    let identity = sheet.identity.clone();
    ask(
        this,
        "nn_autofill_save_address",
        &profile,
        json!({ "address": address }),
        cx,
        move |this, _, _| changed(this, &identity),
    );
}

fn delete_entry(
    this: &mut SettingsWindow,
    title: &str,
    message: &str,
    cx: &mut Context<SettingsWindow>,
) {
    let (profile, id, identity) = match this.data.sheet.as_ref() {
        Some(Sheet::Address(AddressSheet {
            profile,
            saved: Some(a),
            identity,
            ..
        })) => (profile.clone(), a.id.clone(), identity.clone()),
        Some(Sheet::Card(CardSheet {
            profile,
            saved: Some(c),
            identity,
            ..
        })) => (profile.clone(), c.id.clone(), identity.clone()),
        _ => return,
    };
    let options = ConfirmOptions::new(title, message, "Delete")
        .destructive()
        .within(SETTINGS);
    when_confirmed_in(options, cx, move |this, cx| {
        let args = json!({ "id": id });
        ask(
            this,
            "nn_autofill_remove",
            &profile,
            args,
            cx,
            move |this, _, _| changed(this, &identity),
        );
    });
}

fn card_digits(sheet: &CardSheet, cx: &gpui::App) -> Option<usize> {
    sheet.number.as_ref().map(|number| {
        number
            .read(cx)
            .text()
            .chars()
            .filter(char::is_ascii_digit)
            .count()
    })
}

pub(super) fn save_card(this: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(Sheet::Card(sheet)) = this.data.sheet.as_ref() else {
        return;
    };
    if card_digits(sheet, cx).is_some_and(|digits| digits < 12) {
        return;
    }
    let card = model::card_to_save(
        sheet.saved.as_ref().map(|c| c.id.as_str()),
        sheet.name.read(cx).text(),
        &sheet.month,
        &sheet.year,
    );
    let mut args = json!({ "card": card });
    if let Some(n) = &sheet.number {
        args["number"] = json!(n.read(cx).text().replace(' ', ""));
    }
    let profile = sheet.profile.clone();
    let identity = sheet.identity.clone();
    ask(
        this,
        "nn_autofill_save_card",
        &profile,
        args,
        cx,
        move |this, a, _| {
            if a.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| !id.is_empty())
            {
                changed(this, &identity);
            } else if let Some(Sheet::Card(sheet)) = this.data.sheet.as_mut()
                && Rc::ptr_eq(&sheet.identity, &identity)
            {
                sheet.error = "That isn't a valid card number.".to_owned();
            }
        },
    );
}

fn sheet_buttons(
    can_delete: bool,
    save_enabled: bool,
    theme: &Theme,
    on_delete: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
    on_save: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let left = if can_delete {
        vec![kit::action(
            "autofill-delete",
            "Delete",
            Kind::Destructive,
            true,
            theme,
            cx.listener(move |this, _, _, cx| on_delete(this, cx)),
        )]
    } else {
        Vec::new()
    };
    kit::buttons(
        left,
        vec![
            kit::close_button("autofill-cancel", "Cancel", Kind::Default, theme, cx),
            kit::button("autofill-save", "Save", Kind::Primary, save_enabled, theme)
                .when(save_enabled, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| on_save(this, cx)))
                })
                .into_any_element(),
        ],
    )
}

pub(super) fn sheet(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    match view.data.sheet.as_ref()? {
        Sheet::Address(_) => Some(address_sheet(view, theme, cx)),
        Sheet::Card(_) => Some(card_sheet(view, theme, cx)),
        _ => None,
    }
}

fn address_sheet(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let Some(Sheet::Address(sheet)) = view.data.sheet.as_ref() else {
        return div().into_any_element();
    };
    let rows = model::ADDRESS_FIELDS
        .iter()
        .zip(&sheet.fields)
        .map(|((_, title), (_, field))| {
            row(
                theme,
                title,
                None,
                Some(crate::settings::controls::field_box(
                    theme,
                    field,
                    Some(250.),
                )),
            )
        })
        .collect();
    let empty = sheet
        .fields
        .iter()
        .all(|(_, f)| f.read(cx).text().trim().is_empty());
    let body = vec![
        kit::sheet_title(if sheet.saved.is_some() {
            "Edit Address"
        } else {
            "Add Address"
        }),
        div()
            .mt(px(14.))
            .child(group(theme, rows))
            .into_any_element(),
        sheet_buttons(
            sheet.saved.is_some(),
            !empty,
            theme,
            |this, cx| {
                delete_entry(
                    this,
                    "Delete this address?",
                    "It won't be offered in forms any more.",
                    cx,
                )
            },
            save_address,
            cx,
        ),
    ];
    kit::sheet_frame("address", 460., theme, body, cx)
}

fn card_sheet(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let Some(Sheet::Card(sheet)) = view.data.sheet.as_ref() else {
        return div().into_any_element();
    };
    let form = form_colors(theme.dark);
    let number_control = match (&sheet.number, &sheet.saved) {
        (None, saved) => {
            let last4 = saved.as_ref().map(|c| c.last4.clone()).unwrap_or_default();
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(13.))
                        .child(SharedString::from(format!("•••• •••• •••• {last4}"))),
                )
                .child(
                    kit::icon_button("card-reveal", "eye", "Show Card Number", false, theme)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let Some(Sheet::Card(CardSheet {
                                profile,
                                saved: Some(card),
                                identity,
                                ..
                            })) = this.data.sheet.as_ref()
                            else {
                                return;
                            };
                            let (profile, id, identity) =
                                (profile.clone(), card.id.clone(), identity.clone());
                            ask(
                                this,
                                "nn_autofill_card_number",
                                &profile,
                                json!({ "id": id }),
                                cx,
                                move |this, a, cx| {
                                    let Some(Sheet::Card(sheet)) = this.data.sheet.as_mut() else {
                                        return;
                                    };
                                    if !Rc::ptr_eq(&sheet.identity, &identity) {
                                        return;
                                    }
                                    let Some(full) = a
                                        .get("number")
                                        .and_then(Value::as_str)
                                        .filter(|n| !n.is_empty())
                                    else {
                                        return;
                                    };
                                    sheet.number =
                                        Some(number_field(&model::format_card_number(full), cx));
                                },
                            );
                        })),
                )
                .into_any_element()
        }
        (Some(field), saved) => {
            let copy = field.read(cx).text().replace(' ', "");
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(crate::settings::controls::field_box(
                    theme,
                    field,
                    Some(if saved.is_some() { 222. } else { 250. }),
                ))
                .when(saved.is_some(), |d| {
                    d.child(
                        kit::icon_button(
                            "card-copy",
                            "doc.on.doc",
                            "Copy Card Number",
                            false,
                            theme,
                        )
                        .on_click(move |_, _, cx| bay_widgets::copy_text(&copy, cx)),
                    )
                })
                .into_any_element()
        }
    };
    let month = {
        let this = cx.entity().downgrade();
        kit::pop_up(
            "card-month",
            kit::choices(model::month_options()),
            &sheet.month,
            90.,
            false,
            theme,
            move |m, cx| {
                let m = m.to_owned();
                let _ = this.update(cx, |this, cx| {
                    if let Some(Sheet::Card(s)) = this.data.sheet.as_mut() {
                        s.month = m;
                    }
                    cx.notify();
                });
            },
        )
    };
    let year = {
        let this = cx.entity().downgrade();
        let options = model::year_options(
            model::this_month().0,
            sheet.saved.as_ref().and_then(|c| c.exp_year),
        );
        kit::pop_up(
            "card-year",
            kit::choices(options),
            &sheet.year,
            90.,
            false,
            theme,
            move |y, cx| {
                let y = y.to_owned();
                let _ = this.update(cx, |this, cx| {
                    if let Some(Sheet::Card(s)) = this.data.sheet.as_mut() {
                        s.year = y;
                    }
                    cx.notify();
                });
            },
        )
    };
    let digits = card_digits(sheet, cx);
    let title = match &sheet.saved {
        Some(c) => c.title(),
        None => "Add Card".to_owned(),
    };
    let body = vec![
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .when_some(sheet.saved.as_ref(), |d, c| d.child(badge(&c.network)))
            .child(kit::sheet_title(&title))
            .into_any_element(),
        div()
            .mt(px(14.))
            .child(group(
                theme,
                vec![
                    row(theme, "Card Number", None, Some(number_control)),
                    row(
                        theme,
                        "Name on Card",
                        None,
                        Some(crate::settings::controls::field_box(
                            theme,
                            &sheet.name,
                            Some(250.),
                        )),
                    ),
                    row(
                        theme,
                        "Expiration Date",
                        None,
                        Some(
                            div()
                                .flex()
                                .gap(px(6.))
                                .child(month)
                                .child(year)
                                .into_any_element(),
                        ),
                    ),
                ],
            ))
            .into_any_element(),
        div()
            .when(!sheet.error.is_empty(), |d| {
                d.child(kit::note(&sheet.error, 12., form.destructive).mt(px(10.)))
            })
            .into_any_element(),
        sheet_buttons(
            sheet.saved.is_some(),
            digits.is_none_or(|d| d >= 12),
            theme,
            |this, cx| {
                let message = format!("Its number is removed from {} too.", model::CARD_STORE);
                delete_entry(this, "Delete this card?", &message, cx)
            },
            save_card,
            cx,
        ),
    ];
    kit::sheet_frame("card", 460., theme, body, cx)
}
