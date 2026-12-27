//! What a mod asks of the controls Bay draws: a few named properties, each a word or a whole number. There are no
//! selectors, nesting or free text, so a mod can only pick a look Bay already knows how to draw.

use std::collections::{BTreeMap, HashSet};

use serde::de::{DeserializeSeed, Deserializer, Error as _, MapAccess, SeqAccess, Visitor};
use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::Value;

use crate::manifest::Refusal;
pub use crate::styles_generated::{Accepts, StyleProperty};

/// The word every property that isn't a number takes for Bay's own look.
pub const DEFAULT: &str = "default";

/// What a mod sets a property to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleValue {
    Word(&'static str),
    Whole(u8),
}

impl StyleValue {
    /// Whether it asks for Bay's own look.
    pub fn is_default(self) -> bool {
        self == Self::Word(DEFAULT)
    }
}

/// A mod's declarations, each property at most once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Styles(BTreeMap<StyleProperty, StyleValue>);

impl Styles {
    pub fn get(&self, property: StyleProperty) -> Option<StyleValue> {
        self.0.get(&property).copied()
    }

    pub fn iter(&self) -> impl Iterator<Item = (StyleProperty, StyleValue)> + '_ {
        self.0.iter().map(|(&property, &value)| (property, value))
    }
}

impl StyleProperty {
    /// The property as a manifest and its errors spell it: `sidebar.tab.radius`.
    pub fn path(self) -> String {
        format!("{}.{}", self.target(), self.name())
    }

    fn read(self, value: &Value) -> Result<StyleValue, Refusal> {
        let (read, wants) = match self.accepts() {
            Accepts::OneOf(words) => (
                value
                    .as_str()
                    .and_then(|text| words.iter().find(|word| **word == text))
                    .map(|word| StyleValue::Word(word)),
                words
                    .iter()
                    .map(|word| format!("“{word}”"))
                    .collect::<Vec<_>>()
                    .join(" or "),
            ),
            Accepts::Whole { min, max } => (
                value
                    .as_u64()
                    .and_then(|n| u8::try_from(n).ok())
                    .filter(|n| (min..=max).contains(n))
                    .map(StyleValue::Whole),
                format!("a whole number from {min} to {max}"),
            ),
        };
        read.ok_or_else(|| Refusal(format!("{} must be {wants}", self.path())))
    }
}

/// A mod's `contributes.styles`: known targets and properties only, and something in each.
pub(crate) fn parse(value: Option<&Value>) -> Result<Styles, Refusal> {
    let refuse = |message: String| Err(Refusal(message));
    let Some(targets) = value.and_then(Value::as_object).filter(|t| !t.is_empty()) else {
        return refuse("A mod’s contributes.styles must name at least one control".into());
    };
    let mut out = BTreeMap::new();
    for (target, properties) in targets {
        if !StyleProperty::ALL.iter().any(|p| p.target() == target) {
            return refuse(format!(
                "contributes.styles has an unknown control “{target}”"
            ));
        }
        let Some(properties) = properties.as_object().filter(|p| !p.is_empty()) else {
            return refuse(format!("{target} must set at least one property"));
        };
        for (name, value) in properties {
            let Some(property) = StyleProperty::ALL
                .iter()
                .find(|p| p.target() == target && p.name() == name)
            else {
                return refuse(format!("{target} has an unknown property “{name}”"));
            };
            out.insert(*property, property.read(value)?);
        }
    }
    Ok(Styles(out))
}

/// Written as the manifest nests them.
impl Serialize for Styles {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut targets: BTreeMap<&str, BTreeMap<&str, Value>> = BTreeMap::new();
        for (property, value) in self.iter() {
            let value = match value {
                StyleValue::Word(word) => Value::from(word),
                StyleValue::Whole(n) => Value::from(n),
            };
            targets
                .entry(property.target())
                .or_default()
                .insert(property.name(), value);
        }
        let mut map = serializer.serialize_map(Some(targets.len()))?;
        for (target, properties) in targets {
            map.serialize_entry(target, &properties)?;
        }
        map.end()
    }
}

/// Fails on the first name an object has twice. A map keeps only the last one, so what a person reads at the top of a
/// manifest could differ from what Bay applies.
pub(crate) fn no_duplicate_names(text: &str) -> Result<(), Refusal> {
    let mut json = serde_json::Deserializer::from_str(text);
    Names
        .deserialize(&mut json)
        .map_err(|error| Refusal(format!("manifest.json: {error}")))
}

struct Names;

impl<'de> DeserializeSeed<'de> for Names {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Names {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("JSON")
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }

    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }

    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<(), A::Error> {
        while items.next_element_seed(Self)?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<(), A::Error> {
        let mut seen = HashSet::new();
        while let Some(name) = fields.next_key::<String>()? {
            if seen.contains(&name) {
                return Err(A::Error::custom(format!("“{name}” is there twice")));
            }
            seen.insert(name);
            fields.next_value_seed(Self)?;
        }
        Ok(())
    }
}
