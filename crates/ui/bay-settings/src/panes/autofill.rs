//! Settings › Privacy & Passwords › Addresses and cards: whether they're saved and filled, and a space's saved ones,
//! each opening its sheet.

use super::data::{self, Sheet, ask};
use super::kit::{self, Kind};
use crate::SettingsWindow;
use crate::artwork::card_badge;
use crate::controls::{
    SheetActions, action_row, field_box, group, icon_box, loaded_list_group, row, row_with,
    sheet_error, sheet_header, text_in,
};
use bay_engine_api::calls::{
    AutofillAddresses, AutofillCardNumber, AutofillCards, AutofillRemove, AutofillSaveAddress,
    AutofillSaveCard, PrefsGet, PrefsSet, SavedAddress, SavedCard,
};
use bay_runtime::prompts::dialog::ConfirmOptions;
use bay_runtime::settings_nav::Setting;
use bay_runtime::settings_panes::SwitchPref;
use bay_runtime::settings_panes::autofill as model;
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::ui::Switch;
use gpui::{AnyElement, Context, Entity, SharedString, div, prelude::*, px};
use std::rc::Rc;

/// Shared identity, profile and error state for autofill edit sheets.
struct SheetMeta {
    identity: Rc<()>,
    profile: String,
    error: String,
}

impl SheetMeta {
    fn new(profile: &str) -> Self {
        Self {
            identity: Rc::new(()),
            profile: profile.to_owned(),
            error: String::new(),
        }
    }
}

/// Add Address, or a saved one edited (AddressSheet).
pub struct AddressSheet {
    meta: SheetMeta,
    saved: Option<SavedAddress>,
    fields: Vec<(&'static str, Entity<TextInput>)>,
}

/// Add Card, or a saved one (CardSheet): its number hidden until shown (None), or the field.
pub struct CardSheet {
    meta: SheetMeta,
    saved: Option<SavedCard>,
    number: Option<Entity<TextInput>>,
    name: Entity<TextInput>,
    month: String,
    year: String,
}

pub(super) fn keyboard_field(view: &SettingsWindow, window: &gpui::Window, cx: &gpui::App) -> bool {
    use gpui::Focusable;
    matches!(view.data.sheet.as_ref(), Some(Sheet::Address(s)) if s.fields.iter().any(|(_, f)| f.focus_handle(cx).is_focused(window)))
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
                this.data
                    .addresses
                    .answer(&key, a.ok().map(|a| a.addresses));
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
        ask(this, &key.clone(), pref(true), cx, move |this, c, _| {
            this.data
                .autofill_on
                .answer(&key, [addresses, SwitchPref::read(c)]);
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
    let (value, pref, key) = (state.on, switch_pref(cards), profile.to_owned());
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

fn add_action(
    id: &'static str,
    title: &'static str,
    profile: &str,
    roles: &Roles,
    open: fn(&mut SettingsWindow, &str, &mut gpui::Window, &mut Context<SettingsWindow>),
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let profile = profile.to_owned();
    kit::action(
        id,
        title,
        Kind::Normal,
        true,
        roles,
        cx.listener(move |t, _, w, cx| open(t, &profile, w, cx)),
    )
}

pub(super) fn pane(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let space = kit::shown_space(view, "autofill", cx);
    let profile = data::profile_of(view, &space, cx);
    load(view, &profile, cx);
    let (on, picker, today) = (
        view.data.autofill_on.value,
        kit::space_picker(view, "autofill", roles, cx),
        model::this_month(),
    );
    let addresses = view.data.addresses.value.clone();
    let cards = view.data.cards.value.clone();
    vec![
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
        kit::header(
            roles,
            "Addresses",
            None,
            Some(add_action(
                "add-address",
                "Add Address…",
                &profile,
                roles,
                |t, p, w, cx| open_address(t, p, None, w, cx),
                cx,
            )),
        ),
        loaded_list_group(
            roles,
            addresses,
            (
                "No saved addresses yet",
                Some("Bay offers to save the ones you enter in forms."),
            ),
            cx,
            |cx| retry(false, roles, cx),
            |a, cx| {
                let p = profile.clone();
                let icon = icon_box(22., 22., "person.crop.circle", 15., roles.icon);
                let id = SharedString::from(format!("address-{}", a.id));
                row_with(roles, model::address_title(&a), |row| {
                    row.icon(icon)
                        .detail(model::address_summary(&a))
                        .opens()
                        .on_click(
                            id,
                            cx.listener(move |this, _, w, cx| {
                                open_address(this, &p, Some(a.clone()), w, cx)
                            }),
                        )
                })
            },
        ),
        kit::header(
            roles,
            "Credit cards",
            None,
            Some(add_action(
                "add-card",
                "Add Card…",
                &profile,
                roles,
                |t, p, w, cx| open_card(t, p, None, w, cx),
                cx,
            )),
        ),
        loaded_list_group(
            roles,
            cards,
            (
                "No saved cards yet",
                Some("Bay offers to save the ones you enter at checkout."),
            ),
            cx,
            |cx| retry(true, roles, cx),
            |c, cx| {
                let p = profile.clone();
                let id = SharedString::from(format!("card-{}", c.id));
                row_with(roles, model::card_title(&c), |row| {
                    row.icon(card_badge(&c.network))
                        .detail(model::card_summary(&c, today))
                        .opens()
                        .on_click(
                            id,
                            cx.listener(move |this, _, w, cx| {
                                open_card(this, &p, Some(c.clone()), w, cx)
                            }),
                        )
                })
            },
        ),
    ]
}

fn open_address(
    this: &mut SettingsWindow,
    profile: &str,
    saved: Option<SavedAddress>,
    window: &mut gpui::Window,
    cx: &mut Context<SettingsWindow>,
) {
    let fields: Vec<_> = model::address_fields(&saved.clone().unwrap_or_default())
        .iter()
        .map(|(key, value)| (*key, kit::text_field("", value, cx)))
        .collect();
    if saved.is_none()
        && let Some((_, first)) = fields.first()
    {
        gpui::Focusable::focus_handle(first.read(cx), cx).focus(window, cx);
    }
    this.data.sheet = Some(Sheet::Address(AddressSheet {
        meta: SheetMeta::new(profile),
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
            sheet.meta.error.clear();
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
    let to_str = |v: Option<i64>| v.map(|n| n.to_string()).unwrap_or_default();
    this.data.sheet = Some(Sheet::Card(CardSheet {
        meta: SheetMeta::new(profile),
        month: to_str(saved.as_ref().and_then(|c| c.exp_month).map(i64::from)),
        year: to_str(saved.as_ref().and_then(|c| c.exp_year).map(i64::from)),
        saved,
        number,
        name,
    }));
    cx.notify();
}

fn mutate<C: bay_engine_api::Service + 'static>(
    this: &SettingsWindow,
    profile: &str,
    call: C,
    identity: Rc<()>,
    error_message: &'static str,
    cx: &mut Context<SettingsWindow>,
) {
    ask(this, profile, call, cx, move |this, answer, _| {
        if answer.is_ok() {
            this.data.addresses.reset();
            this.data.cards.reset();
            // The switches are read again with the list.
            this.data.autofill_on.reset();
            let same = match this.data.sheet.as_ref() {
                Some(Sheet::Address(s)) => Rc::ptr_eq(&s.meta.identity, &identity),
                Some(Sheet::Card(s)) => Rc::ptr_eq(&s.meta.identity, &identity),
                _ => false,
            };
            if same {
                this.data.sheet = None;
            }
        } else {
            let meta = match this.data.sheet.as_mut() {
                Some(Sheet::Address(s)) => Some(&mut s.meta),
                Some(Sheet::Card(s)) => Some(&mut s.meta),
                _ => None,
            };
            if let Some(meta) = meta
                && Rc::ptr_eq(&meta.identity, &identity)
            {
                error_message.clone_into(&mut meta.error);
            }
        }
    });
}

pub(super) fn save_address(this: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(Sheet::Address(sheet)) = this.data.sheet.as_ref() else {
        return;
    };
    let values: Vec<_> = sheet
        .fields
        .iter()
        .map(|(k, f)| (*k, f.read(cx).text().to_owned()))
        .collect();
    let Some(address) =
        model::address_to_save(&values, sheet.saved.as_ref().map(|a| a.id.as_str()))
    else {
        return;
    };
    let (profile, identity) = (sheet.meta.profile.clone(), sheet.meta.identity.clone());
    mutate(
        this,
        &profile,
        AutofillSaveAddress { address },
        identity,
        "Couldn’t save this address.",
        cx,
    );
}

fn delete_entry(
    this: &mut SettingsWindow,
    title: &str,
    message: &str,
    cx: &mut Context<SettingsWindow>,
) {
    let (meta, id) = match this.data.sheet.as_ref() {
        Some(Sheet::Address(s)) => (&s.meta, s.saved.as_ref().map(|a| a.id.clone())),
        Some(Sheet::Card(s)) => (&s.meta, s.saved.as_ref().map(|c| c.id.clone())),
        _ => return,
    };
    let Some(id) = id else { return };
    let (profile, identity) = (meta.profile.clone(), meta.identity.clone());
    let options = ConfirmOptions::new(title, message, "Delete").destructive();
    this.host.confirm_in(options, cx, move |this, cx| {
        mutate(
            this,
            &profile,
            AutofillRemove { id },
            identity,
            "Couldn’t delete this entry.",
            cx,
        );
    });
}

fn card_digits(sheet: &CardSheet, cx: &gpui::App) -> Option<usize> {
    sheet.number.as_ref().map(|n| {
        n.read(cx)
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
    let number = sheet
        .number
        .as_ref()
        .map(|n| n.read(cx).text().replace(' ', "").into());
    let (profile, identity) = (sheet.meta.profile.clone(), sheet.meta.identity.clone());
    mutate(
        this,
        &profile,
        AutofillSaveCard { card, number },
        identity,
        "That isn’t a valid card number.",
        cx,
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
    let mut actions = SheetActions::new(roles, cx);
    let left = can_delete
        .then(|| {
            actions.btn(
                "autofill-delete",
                "Delete",
                Kind::Destructive,
                true,
                on_delete,
            )
        })
        .into_iter()
        .collect();
    let save = actions.btn("autofill-save", "Save", Kind::Main, save_enabled, on_save);
    kit::buttons(
        left,
        vec![
            kit::close_button("autofill-cancel", "Cancel", Kind::Normal, roles, cx),
            save,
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
            .when(!sheet.meta.error.is_empty(), |d| {
                d.child(kit::note(&sheet.meta.error, roles.problem))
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

fn expiry_popup(
    id: &'static str,
    name: &'static str,
    options: Vec<(String, String)>,
    current: &str,
    roles: &Roles,
    set: fn(&mut CardSheet, String),
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let this = cx.entity().downgrade();
    kit::pop_up_control(
        id,
        name,
        kit::choices(options),
        current,
        roles,
        move |v, cx| {
            let v = v.to_owned();
            let _ = this.update(cx, |this, cx| {
                if let Some(Sheet::Card(s)) = this.data.sheet.as_mut() {
                    set(s, v);
                }
                cx.notify();
            });
        },
    )
    .into_any_element()
}

pub(super) fn card_sheet(
    sheet: &CardSheet,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let number_control = match (&sheet.number, &sheet.saved) {
        (None, saved) => {
            let last4 = saved.as_ref().map(|c| c.last4.clone()).unwrap_or_default();
            let reveal = kit::icon_button("card-reveal", "eye", "Show Card Number", false, roles)
                .on_click(cx.listener(|this, _, _, cx| {
                    let Some(Sheet::Card(CardSheet {
                        meta,
                        saved: Some(card),
                        ..
                    })) = this.data.sheet.as_ref()
                    else {
                        return;
                    };
                    let (profile, id, identity) =
                        (meta.profile.clone(), card.id.clone(), meta.identity.clone());
                    ask(
                        this,
                        &profile,
                        AutofillCardNumber { id },
                        cx,
                        move |this, answer, cx| {
                            let Some(Sheet::Card(sheet)) = this.data.sheet.as_mut() else {
                                return;
                            };
                            if Rc::ptr_eq(&sheet.meta.identity, &identity)
                                && let Some(full) =
                                    answer.ok().and_then(|a| a.number).filter(|n| !n.is_empty())
                            {
                                sheet.number =
                                    Some(number_field(&model::format_card_number(&full), cx));
                            }
                        },
                    );
                }));
            div()
                .flex()
                .items_center()
                .gap(px(space::TIGHT))
                .child(
                    text_in(TextRole::Body, roles.text)
                        .child(SharedString::from(format!("•••• •••• •••• {last4}"))),
                )
                .child(reveal)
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
    let month = expiry_popup(
        "card-month",
        "Expiry month",
        model::month_options(),
        &sheet.month,
        roles,
        |s, v| s.month = v,
        cx,
    );
    let year_opts = model::year_options(
        model::this_month().0,
        sheet.saved.as_ref().and_then(|c| c.exp_year),
    );
    let year = expiry_popup(
        "card-year",
        "Expiry year",
        year_opts,
        &sheet.year,
        roles,
        |s, v| s.year = v,
        cx,
    );
    let digits = card_digits(sheet, cx);
    let title = sheet
        .saved
        .as_ref()
        .map_or_else(|| "Add card".to_owned(), model::card_title);
    let mut body = vec![
        sheet_header(
            title,
            sheet.saved.as_ref().map(|c| card_badge(&c.network)),
            None,
        ),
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
                        Some(action_row(vec![month, year])),
                    ),
                ],
            ))
            .into_any_element(),
    ];
    body.extend(sheet_error(roles, Some(&sheet.meta.error), space::ITEM));
    body.push(sheet_buttons(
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
    ));
    kit::sheet_frame("card", 460., roles, body, cx)
}
