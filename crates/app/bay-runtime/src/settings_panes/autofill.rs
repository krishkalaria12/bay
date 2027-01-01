//! Settings › Autofill (Autofill.tsx, @bay/chromium autofill.ts): saved addresses and cards as the pane lists them,
//! and the sheets' fields.

use bay_engine_api::calls::{AddressToSave, CardToSave, SavedAddress, SavedCard};

/// The address sheet's fields, by key, with their titles (ADDRESS_FIELDS); line1 and line2 make the street.
pub const ADDRESS_FIELDS: [(&str, &str); 10] = [
    ("name", "Name"),
    ("organization", "Organization"),
    ("line1", "Street address"),
    ("line2", "Apt, Suite, etc."),
    ("city", "City"),
    ("state", "State / province"),
    ("postalCode", "ZIP / postal code"),
    ("country", "Country / region"),
    ("phone", "Phone"),
    ("email", "Email"),
];

fn first_line(street: Option<&str>) -> &str {
    street.and_then(|s| s.split('\n').next()).unwrap_or("")
}

/// An address's row title: the name, else the street's first line, else the email.
pub fn address_title(address: &SavedAddress) -> String {
    let street = Some(first_line(address.street.as_deref())).filter(|s| !s.is_empty());
    (address.name.as_deref())
        .or(street)
        .or(address.email.as_deref())
        .unwrap_or("Address")
        .to_owned()
}

/// Its row's line: the street (when the name is the title), the place, the email (addressSummary).
pub fn address_summary(address: &SavedAddress) -> String {
    let place = [&address.city, &address.state, &address.postal_code]
        .iter()
        .filter_map(|p| p.as_deref())
        .collect::<Vec<_>>()
        .join(" ");
    let street = if address.name.is_some() {
        first_line(address.street.as_deref())
    } else {
        ""
    };
    [
        street,
        place.as_str(),
        address.email.as_deref().unwrap_or(""),
    ]
    .iter()
    .filter(|s| !s.is_empty())
    .copied()
    .collect::<Vec<_>>()
    .join(", ")
}

/// The sheet's starting values, by ADDRESS_FIELDS key: the street's first line, and the rest joined.
pub fn address_fields(address: &SavedAddress) -> Vec<(&'static str, String)> {
    let street = address.street.as_deref().unwrap_or_default();
    let mut lines = street.split('\n');
    let line1 = lines.next().unwrap_or("").to_owned();
    let line2 = lines.collect::<Vec<_>>().join(", ");
    let v = |o: &Option<String>| o.clone().unwrap_or_default();
    vec![
        ("name", v(&address.name)),
        ("organization", v(&address.organization)),
        ("line1", line1),
        ("line2", line2),
        ("city", v(&address.city)),
        ("state", v(&address.state)),
        ("postalCode", v(&address.postal_code)),
        ("country", v(&address.country)),
        ("phone", v(&address.phone)),
        ("email", v(&address.email)),
    ]
}

/// The address the sheet saves: its fields, the two street lines as one street, the id when it edits one. None when
/// every field is empty (Save is off).
pub fn address_to_save(values: &[(&str, String)], id: Option<&str>) -> Option<AddressToSave> {
    if values.iter().all(|(_, v)| v.trim().is_empty()) {
        return None;
    }
    let value = |key| (values.iter().find(|(k, _)| *k == key)).map(|(_, v)| v.clone());
    let street: Vec<String> = ["line1", "line2"]
        .into_iter()
        .filter_map(|key| Some(value(key)?.trim().to_owned()))
        .filter(|line| !line.is_empty())
        .collect();
    Some(AddressToSave {
        id: id.map(str::to_owned),
        name: value("name"),
        organization: value("organization"),
        street: Some(street.join("\n")),
        city: value("city"),
        state: value("state"),
        postal_code: value("postalCode"),
        country: value("country"),
        phone: value("phone"),
        email: value("email"),
    })
}

/// A card network's name (cardNetworkName).
pub fn network_name(network: &str) -> &'static str {
    match network {
        "visa" => "Visa",
        "mastercard" => "Mastercard",
        "amex" => "American Express",
        "discover" => "Discover",
        "diners" => "Diners Club",
        "jcb" => "JCB",
        "unionpay" => "UnionPay",
        _ => "Card",
    }
}

/// "Visa •••• 4242".
pub fn card_title(card: &SavedCard) -> String {
    format!("{} •••• {}", network_name(&card.network), card.last4)
}

/// Whether it expired before this month (isExpired); `today` is (year, month).
pub fn is_expired(card: &SavedCard, today: (i32, u32)) -> bool {
    match (card.exp_month, card.exp_year) {
        (Some(m), Some(y)) => y < today.0 || (y == today.0 && m < today.1),
        _ => false,
    }
}

/// Its row's line: its expiry and the name on it (cardSummary).
pub fn card_summary(card: &SavedCard, today: (i32, u32)) -> String {
    let expiry = match (card.exp_month, card.exp_year) {
        (Some(m), Some(y)) => format!(
            "{} {m:02}/{:02}",
            if is_expired(card, today) {
                "Expired"
            } else {
                "Expires"
            },
            y.rem_euclid(100)
        ),
        _ => String::new(),
    };
    [expiry.as_str(), card.name.as_deref().unwrap_or("")]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// A card network's badge (NetworkBadge): its label (none: a card symbol, or Mastercard's circles) and fill.
pub fn badge(network: &str) -> (&'static str, &'static str) {
    match network {
        "visa" => ("VISA", "#1A1F71"),
        "mastercard" => ("", "#1C1C1E"),
        "amex" => ("AMEX", "#2E77BC"),
        "discover" => ("DISC", "#FF6000"),
        "diners" => ("DC", "#0079BE"),
        "jcb" => ("JCB", "#0B7A3E"),
        "unionpay" => ("UP", "#D7282F"),
        _ => ("", "#8E8E93"),
    }
}

/// This year and month, on this Mac's clock.
pub fn this_month() -> (i32, u32) {
    use chrono::Datelike;
    let now = chrono::Local::now();
    (now.year(), now.month())
}

/// A card number in its groups: American Express's 4-6-5, others' fours (formatCardNumber).
pub fn format_card_number(digits: &str) -> String {
    let digits: Vec<char> = digits.chars().filter(char::is_ascii_digit).collect();
    let amex = digits.first() == Some(&'3') && matches!(digits.get(1), Some('4' | '7'));
    let groups: &[usize] = if amex { &[4, 6, 5] } else { &[4, 4, 4, 4, 3] };
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    for g in groups {
        if i >= digits.len() {
            break;
        }
        let end = (i + g).min(digits.len());
        out.push(digits[i..end].iter().collect());
        i = end;
    }
    if i < digits.len() {
        out.push(digits[i..].iter().collect());
    }
    out.join(" ")
}

/// A typed card number: its digits, at most nineteen, in groups.
pub fn typed_card_number(text: &str) -> String {
    let digits: String = text.chars().filter(char::is_ascii_digit).take(19).collect();
    format_card_number(&digits)
}

/// The month pop-up's choices (MONTHS): none, then 01 to 12.
pub fn month_options() -> Vec<(String, String)> {
    std::iter::once((String::new(), "Month".to_owned()))
        .chain((1..=12).map(|m| (m.to_string(), format!("{m:02}"))))
        .collect()
}

/// The year pop-up's choices (yearOptions): none, this year and fifteen more, a saved year before them all.
pub fn year_options(this_year: i32, current: Option<i32>) -> Vec<(String, String)> {
    let mut years: Vec<i32> = (0..16).map(|i| this_year + i).collect();
    if let Some(c) = current.filter(|c| !years.contains(c)) {
        years.insert(0, c);
    }
    std::iter::once((String::new(), "Year".to_owned()))
        .chain(years.into_iter().map(|y| (y.to_string(), y.to_string())))
        .collect()
}

/// The card the sheet saves, an expiry it has none of left as it was.
pub fn card_to_save(id: Option<&str>, name: &str, month: &str, year: &str) -> CardToSave {
    CardToSave {
        id: id.map(str::to_owned),
        name: Some(name.trim().to_owned()),
        exp_month: month.parse().ok(),
        exp_year: year.parse().ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_engine_api::Service;
    use bay_engine_api::calls::{AutofillAddresses, AutofillCards};
    use serde_json::json;

    #[test]
    fn addresses() {
        let list = AutofillAddresses::read(json!({"addresses": [
            {"id": "1", "name": "Ada", "street": "1 Main St\nApt 2", "city": "Springfield", "state": "IL", "postalCode": "62701", "email": "a@x.test"},
            {"id": "2", "street": "9 Elm"},
            {"id": "3"}
        ]}))
        .unwrap()
        .addresses;
        assert_eq!(address_title(&list[0]), "Ada");
        assert_eq!(
            address_summary(&list[0]),
            "1 Main St, Springfield IL 62701, a@x.test"
        );
        assert_eq!(address_title(&list[1]), "9 Elm");
        assert_eq!(address_summary(&list[1]), "");
        assert_eq!(address_title(&list[2]), "Address");
        let values = address_fields(&list[0]);
        assert_eq!(values[2], ("line1", "1 Main St".to_owned()));
        assert_eq!(values[3], ("line2", "Apt 2".to_owned()));
        let saved = address_to_save(&values, Some("1")).unwrap();
        assert_eq!(saved.street.as_deref(), Some("1 Main St\nApt 2"));
        assert_eq!(saved.id.as_deref(), Some("1"));
        assert_eq!(saved.name.as_deref(), Some("Ada"));
        // An emptied field is sent empty, so that the saved one goes.
        assert_eq!(saved.phone.as_deref(), Some(""));
        let empty: Vec<(&str, String)> = ADDRESS_FIELDS
            .iter()
            .map(|(k, _)| (*k, " ".to_owned()))
            .collect();
        assert!(address_to_save(&empty, None).is_none());
    }

    #[test]
    fn cards() {
        let cards = AutofillCards::read(json!({"cards": [
            {"id": "c", "network": "visa", "last4": "4242", "expMonth": 3, "expYear": 2026, "name": "Ada"},
            {"id": "d", "network": "weird", "last4": "1111"}
        ]}))
        .unwrap()
        .cards;
        assert_eq!(card_title(&cards[0]), "Visa •••• 4242");
        assert_eq!(card_summary(&cards[0], (2026, 11)), "Expired 03/26 · Ada");
        assert_eq!(card_summary(&cards[0], (2026, 3)), "Expires 03/26 · Ada");
        assert_eq!(card_title(&cards[1]), "Card •••• 1111");
        assert_eq!(card_summary(&cards[1], (2026, 1)), "");
    }

    #[test]
    fn numbers_and_choices() {
        assert_eq!(
            format_card_number("4242424242424242"),
            "4242 4242 4242 4242"
        );
        assert_eq!(format_card_number("378282246310005"), "3782 822463 10005");
        assert_eq!(typed_card_number("4242-4242 42"), "4242 4242 42");
        assert_eq!(
            typed_card_number(&"1".repeat(25)).replace(' ', "").len(),
            19
        );
        assert_eq!(badge("visa"), ("VISA", "#1A1F71"));
        assert_eq!(badge("other").0, "");
        assert_eq!(month_options().len(), 13);
        assert_eq!(month_options()[3], ("3".to_owned(), "03".to_owned()));
        let years = year_options(2026, Some(2020));
        assert_eq!(years[1].0, "2020");
        assert_eq!(years.len(), 18);
        assert_eq!(year_options(2026, Some(2030)).len(), 17);
        let card = card_to_save(Some("c"), " Ada ", "3", "");
        assert_eq!(
            (card.name.as_deref(), card.exp_month, card.exp_year),
            (Some("Ada"), Some(3), None)
        );
    }
}
