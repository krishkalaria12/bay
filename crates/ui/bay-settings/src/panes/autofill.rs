//! Settings › Privacy & Passwords › Addresses and cards: whether they're saved and filled, and a space's saved ones,
//! each opening its sheet.

use super::data::{self, Sheet, ask};
use super::kit::{self, Kind};
use crate::SettingsWindow;
use crate::artwork::card_badge;
use crate::controls::{centered, empty_row, field_box, group, loading_row, row, row_with, text_in};
use bay_runtime::prompts::dialog::ConfirmOptions;
use bay_runtime::settings_nav::Setting;
use bay_runtime::settings_panes::SwitchPref;
use bay_runtime::settings_panes::autofill::{self as model, Address, Card};
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::Icon;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::ui::{Switch, ink};
use gpui::{AnyElement, Context, Entity, SharedString, div, prelude::*, px};
use serde_json::{Value, json};
use std::rc::Rc;

/// Add Address, or a saved one edited (AddressSheet).
pub struct AddressSheet {
    identity: Rc<()>,
    profile: String,
    saved: Option<Address>,
    error: String,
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
                this.data.addresses.answer(&key, Address::parse_list(&a));
                // The preferences follow the list, which starts the profile's request context.
                if switches && this.data.autofill_on.is_for(&key) {
                    read_switches(this, &key, cx);
                }
            },
        );
    } else if switches {
        read_switches(view, profile, cx);
    }
    super::data::fetch(
        view,
        |d| &mut d.cards,
        "nn_autofill_cards",
        profile,
        json!({}),
        Card::parse_list,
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
            let addresses = SwitchPref::read(&a);
            let profile = key.clone();
            ask(
                this,
                "nn_prefs_get",
                &profile,
                json!({ "name": "autofill.credit_card_enabled" }),
                cx,
                move |this, c, _| {
                    let cards = SwitchPref::read(&c);
                    this.data.autofill_on.answer(&key, [addresses, cards]);
                },
            );
        },
    );
}

fn switch(
    profile: &str,
    on: Option<[Option<SwitchPref>; 2]>,
    cards: bool,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let Some(state) = on.and_then(|values| values[usize::from(cards)]) else {
        return kit::note(
            if on.is_none() {
                "Loading…"
            } else {
                "Unknown"
            },
            roles.text_second,
        )
        .into_any_element();
    };
    let value = state.on;
    let pref = if cards {
        "autofill.credit_card_enabled"
    } else {
        "autofill.profile_enabled"
    };
    let key = profile.to_owned();
    let setting = if cards {
        Setting::SaveCreditCards
    } else {
        Setting::SaveAddresses
    };
    Switch::new(
        SharedString::from(format!("autofill-{pref}")),
        setting.title(),
        value,
        roles,
    )
    .disabled(state.managed)
    .on_click(cx.listener(move |this, _, _, cx| {
        let key = key.clone();
        ask(
            this,
            "nn_prefs_set",
            &key.clone(),
            json!({ "name": pref, "value": !value }),
            cx,
            move |this, _, _| {
                if this.data.autofill_on.is_for(&key) {
                    this.data.autofill_on.reset();
                }
            },
        );
    }))
    .into_any_element()
}

fn retry(cards: bool, roles: &Roles, cx: &mut Context<SettingsWindow>) -> AnyElement {
    let (id, title) = if cards {
        ("retry-cards", "Couldn’t load cards")
    } else {
        ("retry-addresses", "Couldn’t load addresses")
    };
    let button = kit::action(
        id,
        "Retry",
        Kind::Normal,
        true,
        roles,
        cx.listener(move |this, _, _, cx| {
            if cards {
                this.data.cards.reset();
            } else {
                this.data.addresses.reset();
            }
            cx.notify();
        }),
    );
    row(roles, title, None, Some(button))
}

pub(super) fn pane(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let space = kit::shown_space(view, "autofill", cx);
    let profile = data::profile_of(view, &space, cx);
    load(view, &profile, cx);
    let on = view.data.autofill_on.value;
    let picker = kit::space_picker(view, "autofill", roles, cx);
    let today = model::this_month();
    let mut out = vec![
        kit::header(
            roles,
            "Saving and filling",
            Some(&format!(
                "Offered when you fill in a form. Card numbers are encrypted with a key protected by {}.",
                bay_runtime::settings_panes::DATA_PROTECTION
            )),
            picker,
        ),
        group(
            roles,
            vec![
                row(
                    roles,
                    Setting::SaveAddresses,
                    Some("With names, email addresses and phone numbers."),
                    Some(switch(&profile, on, false, roles, cx)),
                ),
                row(
                    roles,
                    Setting::SaveCreditCards,
                    Some("Card numbers ask for Touch ID or your login password first."),
                    Some(switch(&profile, on, true, roles, cx)),
                ),
            ],
        ),
    ];
    let add_address = {
        let p = profile.clone();
        kit::action(
            "add-address",
            "Add Address…",
            Kind::Normal,
            true,
            roles,
            cx.listener(move |this, _, window, cx| open_address(this, &p, None, window, cx)),
        )
    };
    out.push(kit::header(roles, "Addresses", None, Some(add_address)));
    let addresses = view.data.addresses.value.clone();
    out.push(group(
        roles,
        match addresses {
            Some(None) => vec![retry(false, roles, cx)],
            Some(Some(list)) if list.is_empty() => vec![empty_row(
                roles,
                "No saved addresses yet",
                Some("Bay offers to save the ones you enter in forms."),
            )],
            None => vec![loading_row(roles)],
            Some(Some(list)) => list
                .into_iter()
                .map(|a| {
                    let p = profile.clone();
                    let icon = centered()
                        .size(px(22.))
                        .flex_none()
                        .child(
                            Icon::new("person.crop.circle")
                                .size(15.)
                                .color(ink(roles.icon)),
                        )
                        .into_any_element();
                    let id = SharedString::from(format!("address-{}", a.id));
                    row_with(roles, a.title(), |row| {
                        row.icon(icon).detail(a.summary()).opens().on_click(
                            id,
                            cx.listener(move |this, _, window, cx| {
                                open_address(this, &p, Some(a.clone()), window, cx)
                            }),
                        )
                    })
                })
                .collect(),
        },
    ));
    let add_card = {
        let p = profile.clone();
        kit::action(
            "add-card",
            "Add Card…",
            Kind::Normal,
            true,
            roles,
            cx.listener(move |this, _, window, cx| open_card(this, &p, None, window, cx)),
        )
    };
    out.push(kit::header(roles, "Credit cards", None, Some(add_card)));
    let cards = view.data.cards.value.clone();
    out.push(group(
        roles,
        match cards {
            Some(None) => vec![retry(true, roles, cx)],
            Some(Some(list)) if list.is_empty() => vec![empty_row(
                roles,
                "No saved cards yet",
                Some("Bay offers to save the ones you enter at checkout."),
            )],
            None => vec![loading_row(roles)],
            Some(Some(list)) => list
                .into_iter()
                .map(|c| {
                    let p = profile.clone();
                    let id = SharedString::from(format!("card-{}", c.id));
                    row_with(roles, c.title(), |row| {
                        row.icon(card_badge(&c.network))
                            .detail(c.summary(today))
                            .opens()
                            .on_click(
                                id,
                                cx.listener(move |this, _, window, cx| {
                                    open_card(this, &p, Some(c.clone()), window, cx)
                                }),
                            )
                    })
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
        error: String::new(),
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

fn failed(this: &mut SettingsWindow, identity: &Rc<()>, message: &str) {
    let error = match this.data.sheet.as_mut() {
        Some(Sheet::Address(sheet)) if Rc::ptr_eq(&sheet.identity, identity) => &mut sheet.error,
        Some(Sheet::Card(sheet)) if Rc::ptr_eq(&sheet.identity, identity) => &mut sheet.error,
        _ => return,
    };
    message.clone_into(error);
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
        move |this, a, _| {
            if a["id"].as_str().is_some_and(|id| !id.is_empty()) {
                changed(this, &identity)
            } else {
                failed(this, &identity, "Couldn’t save this address.")
            }
        },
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
    let options = ConfirmOptions::new(title, message, "Delete").destructive();
    this.host.confirm_in(options, cx, move |this, cx| {
        let args = json!({ "id": id });
        ask(
            this,
            "nn_autofill_remove",
            &profile,
            args,
            cx,
            move |this, a, _| {
                if a["ok"] == true {
                    changed(this, &identity)
                } else {
                    failed(this, &identity, "Couldn’t delete this entry.")
                }
            },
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
                sheet.error = "That isn’t a valid card number.".to_owned();
            }
        },
    );
}

fn sheet_buttons(
    can_delete: bool,
    save_enabled: bool,
    roles: &Roles,
    on_delete: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
    on_save: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let left = if can_delete {
        vec![kit::sheet_action(
            "autofill-delete",
            "Delete",
            Kind::Destructive,
            true,
            roles,
            cx.listener(move |this, _, _, cx| on_delete(this, cx)),
        )]
    } else {
        Vec::new()
    };
    kit::buttons(
        left,
        vec![
            kit::close_button("autofill-cancel", "Cancel", Kind::Normal, roles, cx),
            kit::sheet_action(
                "autofill-save",
                "Save",
                Kind::Main,
                save_enabled,
                roles,
                cx.listener(move |this, _, _, cx| on_save(this, cx)),
            ),
        ],
    )
}

pub(super) fn sheet(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    match view.data.sheet.as_ref()? {
        Sheet::Address(_) => Some(address_sheet(view, roles, cx)),
        Sheet::Card(_) => Some(card_sheet(view, roles, cx)),
        _ => None,
    }
}

fn address_sheet(
    view: &SettingsWindow,
    roles: &Roles,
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
                roles,
                *title,
                None,
                Some(field_box(roles, field, Some(250.))),
            )
        })
        .collect();
    let empty = sheet
        .fields
        .iter()
        .all(|(_, f)| f.read(cx).text().trim().is_empty());
    let body = vec![
        kit::sheet_title(if sheet.saved.is_some() {
            "Edit address"
        } else {
            "Add address"
        }),
        div()
            .mt(px(space::ROW))
            .child(group(roles, rows))
            .when(!sheet.error.is_empty(), |d| {
                d.child(kit::note(&sheet.error, roles.problem))
            })
            .into_any_element(),
        sheet_buttons(
            sheet.saved.is_some(),
            !empty,
            roles,
            |this, cx| {
                delete_entry(
                    this,
                    "Delete this address?",
                    "It won’t be offered in forms anymore.",
                    cx,
                )
            },
            save_address,
            cx,
        ),
    ];
    kit::sheet_frame("address", 460., roles, body, cx)
}

fn card_sheet(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let Some(Sheet::Card(sheet)) = view.data.sheet.as_ref() else {
        return div().into_any_element();
    };
    let number_control = match (&sheet.number, &sheet.saved) {
        (None, saved) => {
            let last4 = saved.as_ref().map(|c| c.last4.clone()).unwrap_or_default();
            div()
                .flex()
                .items_center()
                .gap(px(space::TIGHT))
                .child(
                    text_in(TextRole::Body, roles.text)
                        .child(SharedString::from(format!("•••• •••• •••• {last4}"))),
                )
                .child(
                    kit::icon_button("card-reveal", "eye", "Show Card Number", false, roles)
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
                .gap(px(space::TIGHT))
                .child(field_box(
                    roles,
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
                            roles,
                        )
                        .on_click(move |_, _, cx| bay_widgets::copy_text(&copy, cx)),
                    )
                })
                .into_any_element()
        }
    };
    let month = {
        let this = cx.entity().downgrade();
        kit::pop_up_control(
            "card-month",
            "Expiry month",
            kit::choices(model::month_options()),
            &sheet.month,
            roles,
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
        .into_any_element()
    };
    let year = {
        let this = cx.entity().downgrade();
        let options = model::year_options(
            model::this_month().0,
            sheet.saved.as_ref().and_then(|c| c.exp_year),
        );
        kit::pop_up_control(
            "card-year",
            "Expiry year",
            kit::choices(options),
            &sheet.year,
            roles,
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
        .into_any_element()
    };
    let digits = card_digits(sheet, cx);
    let title = match &sheet.saved {
        Some(c) => c.title(),
        None => "Add card".to_owned(),
    };
    let body = vec![
        div()
            .flex()
            .items_center()
            .gap(px(space::ITEM))
            .when_some(sheet.saved.as_ref(), |d, c| d.child(card_badge(&c.network)))
            .child(kit::sheet_title(title))
            .into_any_element(),
        div()
            .mt(px(space::ROW))
            .child(group(
                roles,
                vec![
                    row(roles, "Card number", None, Some(number_control)),
                    row(
                        roles,
                        "Name on card",
                        None,
                        Some(field_box(roles, &sheet.name, Some(250.))),
                    ),
                    row(
                        roles,
                        "Expiration date",
                        None,
                        Some(
                            div()
                                .flex()
                                .gap(px(space::SMALL))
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
                d.child(kit::note(&sheet.error, roles.problem).mt(px(space::ITEM)))
            })
            .into_any_element(),
        sheet_buttons(
            sheet.saved.is_some(),
            digits.is_none_or(|d| d >= 12),
            roles,
            |this, cx| {
                delete_entry(
                    this,
                    "Delete this card?",
                    "Its saved number will also be deleted.",
                    cx,
                )
            },
            save_card,
            cx,
        ),
    ];
    kit::sheet_frame("card", 460., roles, body, cx)
}
