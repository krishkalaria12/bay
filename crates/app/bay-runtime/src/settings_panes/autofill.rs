//! Settings › Autofill (Autofill.tsx, @bay/chromium autofill.ts): saved addresses and cards as the pane lists them,
//! and the sheets' fields.

use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value, json};

use super::{lossy_string, non_empty_opt, parse_array};

/// Where card numbers are kept (CARD_STORE, macOS).
pub const CARD_STORE: &str = "your macOS Keychain";

/// A saved address (SavedAddress).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Address {
    #[serde(deserialize_with = "lossy_string")]
    pub id: String,
    #[serde(deserialize_with = "non_empty_opt")]
    pub name: Option<String>,
    #[serde(deserialize_with = "non_empty_opt")]
    pub organization: Option<String>,
    #[serde(deserialize_with = "non_empty_opt")]
    pub street: Option<String>,
    #[serde(deserialize_with = "non_empty_opt")]
    pub city: Option<String>,
    #[serde(deserialize_with = "non_empty_opt")]
    pub state: Option<String>,
    #[serde(deserialize_with = "non_empty_opt")]
    pub postal_code: Option<String>,
    #[serde(deserialize_with = "non_empty_opt")]
    pub country: Option<String>,
    #[serde(deserialize_with = "non_empty_opt")]
    pub phone: Option<String>,
    #[serde(deserialize_with = "non_empty_opt")]
    pub email: Option<String>,
}

/// The address sheet's fields, by key, with their titles (ADDRESS_FIELDS); line1 and line2 make the street.
pub const ADDRESS_FIELDS: [(&str, &str); 10] = [
    ("name", "Name"),
    ("organization", "Organization"),
    ("line1", "Street Address"),
    ("line2", "Apt, Suite, etc."),
    ("city", "City"),
    ("state", "State / Province"),
    ("postalCode", "ZIP / Postal Code"),
    ("country", "Country / Region"),
    ("phone", "Phone"),
    ("email", "Email"),
];

fn first_line(street: Option<&str>) -> &str {
    street.and_then(|s| s.split('\n').next()).unwrap_or("")
}

impl Address {
    /// The addresses nn_autofill_addresses answers.
    pub fn parse_list(answer: &Value) -> Option<Vec<Self>> {
        parse_array(answer, "addresses")
    }

    /// The row's title: the name, else the street's first line, else the email.
    pub fn title(&self) -> String {
        self.name
            .clone()
            .or_else(|| {
                Some(first_line(self.street.as_deref()).to_owned()).filter(|s| !s.is_empty())
            })
            .or_else(|| self.email.clone())
            .unwrap_or_else(|| "Address".to_owned())
    }

    /// The row's line: the street (when the name is the title), the place, the email (addressSummary).
    pub fn summary(&self) -> String {
        let place = [&self.city, &self.state, &self.postal_code]
            .iter()
            .filter_map(|p| p.as_deref())
            .collect::<Vec<_>>()
            .join(" ");
        let street = if self.name.is_some() {
            first_line(self.street.as_deref())
        } else {
            ""
        };
        [street, place.as_str(), self.email.as_deref().unwrap_or("")]
            .iter()
            .filter(|s| !s.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The sheet's starting values, by ADDRESS_FIELDS key: the street's first line, and the rest joined.
    pub fn field_values(&self) -> Vec<(&'static str, String)> {
        let street = self.street.clone().unwrap_or_default();
        let mut lines = street.split('\n');
        let line1 = lines.next().unwrap_or("").to_owned();
        let line2 = lines.collect::<Vec<_>>().join(", ");
        let v = |o: &Option<String>| o.clone().unwrap_or_default();
        vec![
            ("name", v(&self.name)),
            ("organization", v(&self.organization)),
            ("line1", line1),
            ("line2", line2),
            ("city", v(&self.city)),
            ("state", v(&self.state)),
            ("postalCode", v(&self.postal_code)),
            ("country", v(&self.country)),
            ("phone", v(&self.phone)),
            ("email", v(&self.email)),
        ]
    }
}

/// The address the sheet saves (nn_autofill_save_address's `address`): its fields, the two street lines as one
/// street, the id when it edits one. None when every field is empty (Save is off).
pub fn address_to_save(values: &[(&str, String)], id: Option<&str>) -> Option<Value> {
    if values.iter().all(|(_, v)| v.trim().is_empty()) {
        return None;
    }
    let mut out = Map::new();
    let mut street = Vec::new();
    for (key, value) in values {
        match *key {
            "line1" | "line2" => {
                if !value.trim().is_empty() {
                    street.push(value.trim().to_owned());
                }
            }
            _ => {
                out.insert((*key).to_owned(), json!(value));
            }
        }
    }
    out.insert("street".to_owned(), json!(street.join("\n")));
    if let Some(id) = id {
        out.insert("id".to_owned(), json!(id));
    }
    Some(Value::Object(out))
}

fn pos_num<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    let v = Value::deserialize(d).unwrap_or(Value::Null);
    Ok(v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| *n > 0.))
}
fn pos_u32<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    Ok(pos_num(d)?.map(|n| n as u32))
}
fn pos_i32<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i32>, D::Error> {
    Ok(pos_num(d)?.map(|n| n as i32))
}
fn default_network<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(non_empty_opt(d)?.unwrap_or_else(|| "card".to_owned()))
}
fn card_str() -> String {
    "card".to_owned()
}

/// A saved card, its number kept by the engine (SavedCard).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Card {
    #[serde(deserialize_with = "lossy_string")]
    pub id: String,
    #[serde(deserialize_with = "non_empty_opt")]
    pub name: Option<String>,
    #[serde(default = "card_str", deserialize_with = "default_network")]
    pub network: String,
    #[serde(deserialize_with = "lossy_string")]
    pub last4: String,
    #[serde(deserialize_with = "pos_u32")]
    pub exp_month: Option<u32>,
    #[serde(deserialize_with = "pos_i32")]
    pub exp_year: Option<i32>,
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

impl Card {
    /// The cards nn_autofill_cards answers.
    pub fn parse_list(answer: &Value) -> Option<Vec<Self>> {
        parse_array(answer, "cards")
    }

    /// "Visa •••• 4242".
    pub fn title(&self) -> String {
        format!("{} •••• {}", network_name(&self.network), self.last4)
    }

    /// Whether it expired before this month (isExpired); `today` is (year, month).
    pub fn is_expired(&self, today: (i32, u32)) -> bool {
        match (self.exp_month, self.exp_year) {
            (Some(m), Some(y)) => y < today.0 || (y == today.0 && m < today.1),
            _ => false,
        }
    }

    /// The row's line: its expiry and the name on it (cardSummary).
    pub fn summary(&self, today: (i32, u32)) -> String {
        let expiry = match (self.exp_month, self.exp_year) {
            (Some(m), Some(y)) => format!(
                "{} {m:02}/{:02}",
                if self.is_expired(today) {
                    "Expired"
                } else {
                    "Expires"
                },
                y.rem_euclid(100)
            ),
            _ => String::new(),
        };
        [expiry.as_str(), self.name.as_deref().unwrap_or("")]
            .iter()
            .filter(|s| !s.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" · ")
    }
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

/// The card the sheet saves (nn_autofill_save_card's `card`).
pub fn card_to_save(id: Option<&str>, name: &str, month: &str, year: &str) -> Value {
    let mut card = Map::new();
    if let Some(id) = id {
        card.insert("id".into(), json!(id));
    }
    card.insert("name".into(), json!(name.trim()));
    if let Ok(m) = month.parse::<u32>() {
        card.insert("expMonth".into(), json!(m));
    }
    if let Ok(y) = year.parse::<i32>() {
        card.insert("expYear".into(), json!(y));
    }
    Value::Object(card)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let list = Address::parse_list(&json!({"addresses": [
            {"id": "1", "name": "Ada", "street": "1 Main St\nApt 2", "city": "Springfield", "state": "IL", "postalCode": "62701", "email": "a@x.test"},
            {"id": "2", "street": "9 Elm"},
            {"id": "3"}
        ]}))
        .unwrap();
        assert_eq!(list[0].title(), "Ada");
        assert_eq!(
            list[0].summary(),
            "1 Main St, Springfield IL 62701, a@x.test"
        );
        assert_eq!(list[1].title(), "9 Elm");
        assert_eq!(list[1].summary(), "");
        assert_eq!(list[2].title(), "Address");
        let values = list[0].field_values();
        assert_eq!(values[2], ("line1", "1 Main St".to_owned()));
        assert_eq!(values[3], ("line2", "Apt 2".to_owned()));
        let saved = address_to_save(&values, Some("1")).unwrap();
        assert_eq!(saved["street"], "1 Main St\nApt 2");
        assert_eq!(saved["id"], "1");
        assert!(saved.get("line1").is_none());
        let empty: Vec<(&str, String)> = ADDRESS_FIELDS
            .iter()
            .map(|(k, _)| (*k, " ".to_owned()))
            .collect();
        assert!(address_to_save(&empty, None).is_none());
    }

    #[test]
    fn cards() {
        let cards = Card::parse_list(&json!({"cards": [
            {"id": "c", "network": "visa", "last4": "4242", "expMonth": 3, "expYear": 2026, "name": "Ada"},
            {"id": "d", "network": "weird", "last4": "1111"}
        ]}))
        .unwrap();
        assert_eq!(cards[0].title(), "Visa •••• 4242");
        assert_eq!(cards[0].summary((2026, 11)), "Expired 03/26 · Ada");
        assert_eq!(cards[0].summary((2026, 3)), "Expires 03/26 · Ada");
        assert_eq!(cards[1].title(), "Card •••• 1111");
        assert_eq!(cards[1].summary((2026, 1)), "");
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
        assert_eq!(card, json!({"id": "c", "name": "Ada", "expMonth": 3}));
    }
}
