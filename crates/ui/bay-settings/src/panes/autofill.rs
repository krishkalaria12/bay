//! Settings › Privacy & Passwords › Addresses and cards: whether they're saved and filled, and a space's saved ones,
//! each opening its sheet.

use super::data::{self, Sheet, ask};
use super::kit::{self, Kind};
use crate::SettingsWindow;
use crate::artwork::card_badge;
use crate::controls::{centered, empty_row, field_box, group, loading_row, row, row_with, text_in};
use bay_engine_api::calls::{
    AutofillAddresses, AutofillCardNumber, AutofillCards, AutofillRemove, AutofillSaveAddress,
    AutofillSaveCard, PrefsGet, PrefsSet, SavedAddress, SavedCard,
};
use bay_runtime::prompts::dialog::ConfirmOptions;
use bay_runtime::settings_nav::Setting;
use bay_runtime::settings_panes::SwitchPref;
use bay_runtime::settings_panes::autofill as model;
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::Icon;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::ui::{Switch, ink};
use gpui::{AnyElement, Context, Entity, SharedString, div, prelude::*, px};
use std::rc::Rc;

/// Add Address, or a saved one edited (AddressSheet).
pub struct AddressSheet {
    identity: Rc<()>,
    profile: String,
    saved: Option<SavedAddress>,
    error: String,
    fields: Vec<(&'static str, Entity<TextInput>)>,
}

/// Add Card, or a saved one (CardSheet): its number hidden until shown (None), or the field.
pub struct CardSheet {
    identity: Rc<()>,
    profile: String,
    saved: Option<SavedCard>,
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
            profile,
            AutofillAddresses {},
            cx,
            move |this, a, cx| {
                let addresses = a.ok().map(|a| a.addresses);
                this.data.addresses.answer(&key, addresses);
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
        profile,
        AutofillCards {},
        |a| a.ok().map(|a| a.cards),
        cx,
    );
}

/// Chrome's preference behind a switch.
fn switch_pref(cards: bool) -> &'static str {
    if cards {
        "autofill.credit_card_enabled"
    } else {
        "autofill.profile_enabled"
    }
}

fn read_switches(this: &SettingsWindow, profile: &str, cx: &mut Context<SettingsWindow>) {
    let key = profile.to_owned();
    let pref = |cards| PrefsGet {
        name: switch_pref(cards).to_owned(),
    };
    ask(this, profile, pref(false), cx, move |this, a, cx| {
        if !this.data.autofill_on.is_for(&key) {
            return;
        }
        let addresses = SwitchPref::read(a);
        let profile = key.clone();
        ask(this, &profile, pref(true), cx, move |this, c, _| {
            let cards = SwitchPref::read(c);
            this.data.autofill_on.answer(&key, [addresses, cards]);
        });
    });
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
    let pref = switch_pref(cards);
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
        let set = PrefsSet {
            name: pref.to_owned(),
            value: (!value).into(),
        };
        ask(this, &key.clone(), set, cx, move |this, _, _| {
            if this.data.autofill_on.is_for(&key) {
                this.data.autofill_on.reset();
            }
        });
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
                    row_with(roles, model::address_title(&a), |row| {
                        let summary = model::address_summary(&a);
                        row.icon(icon).detail(summary).opens().on_click(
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
                    row_with(roles, model::card_title(&c), |row| {
                        row.icon(card_badge(&c.network))
                            .detail(model::card_summary(&c, today))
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
    saved: Option<SavedAddress>,
    window: &mut gpui::Window,
    cx: &mut Context<SettingsWindow>,
) {
    let values = model::address_fields(&saved.clone().unwrap_or_default());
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
    saved: Option<SavedCard>,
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
    let save = AutofillSaveAddress { address };
    ask(this, &profile, save, cx, move |this, saved, _| {
        if saved.is_ok() {
            changed(this, &identity)
        } else {
            failed(this, &identity, "Couldn’t save this address.")
        }
    });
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
        let remove = AutofillRemove { id };
        ask(this, &profile, remove, cx, move |this, removed, _| {
            if removed.is_ok() {
                changed(this, &identity)
            } else {
                failed(this, &identity, "Couldn’t delete this entry.")
            }
        });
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
    let number = (sheet.number.as_ref()).map(|n| n.read(cx).text().replace(' ', "").into());
    let profile = sheet.profile.clone();
    let identity = sheet.identity.clone();
    let save = AutofillSaveCard { card, number };
    ask(this, &profile, save, cx, move |this, saved, _| {
        if saved.is_ok() {
            changed(this, &identity)
        } else {
            failed(this, &identity, "That isn’t a valid card number.")
        }
    });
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

pub(super) fn address_sheet(
    sheet: &AddressSheet,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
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

pub(super) fn card_sheet(
    sheet: &CardSheet,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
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
                            let show = AutofillCardNumber { id };
                            ask(this, &profile, show, cx, move |this, answer, cx| {
                                let Some(Sheet::Card(sheet)) = this.data.sheet.as_mut() else {
                                    return;
                                };
                                if !Rc::ptr_eq(&sheet.identity, &identity) {
                                    return;
                                }
                                let number = answer.ok().and_then(|answer| answer.number);
                                if let Some(full) = number.filter(|n| !n.is_empty()) {
                                    let grouped = model::format_card_number(&full);
                                    sheet.number = Some(number_field(&grouped, cx));
                                }
                            });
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
        Some(c) => model::card_title(c),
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
