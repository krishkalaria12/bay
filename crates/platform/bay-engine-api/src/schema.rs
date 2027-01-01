//! What an engine call takes and answers, described once for both sides: `calls` declares each call as Rust types, and
//! `cargo xtask engine-calls` writes the C++ ones from the descriptions here.

use std::collections::BTreeMap;

use serde_json::Value;

/// A value as JSON carries it.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Bool,
    /// A whole number that fits 32 bits.
    Integer,
    Number,
    Text,
    /// JSON the call passes on without looking into it here.
    Any,
    List(&'static Kind),
    /// An object whose keys are data (hosts, addresses), each with this.
    Map(&'static Kind),
    Choice(&'static Choice),
    Record(&'static Record),
}

/// A text that is one of a few.
#[derive(Debug)]
pub struct Choice {
    pub name: &'static str,
    /// Each one's name in code, and as it's sent.
    pub values: &'static [(&'static str, &'static str)],
}

/// An object with known keys.
#[derive(Debug)]
pub struct Record {
    pub name: &'static str,
    pub doc: &'static str,
    pub fields: &'static [Field],
}

#[derive(Debug)]
pub struct Field {
    /// The name in code, and the key it's sent under.
    pub name: &'static str,
    pub key: &'static str,
    pub kind: Kind,
    pub required: bool,
}

/// A call: its exported name, its arguments and what it answers.
#[derive(Debug)]
pub struct Service {
    pub name: &'static str,
    pub args: &'static Record,
    pub answer: Kind,
}

/// A Rust type's place in JSON.
pub trait Shape {
    const KIND: Kind;
    /// Whether the key has to be there.
    const REQUIRED: bool = true;
}

/// A type sent to the engine. It's moved into its JSON, so a secret isn't left behind in a copy.
pub trait Sent: Shape + Sized {
    /// None leaves the key out.
    fn json(self) -> Option<Value>;
}

macro_rules! plain {
    ($($ty:ty => $kind:expr),* $(,)?) => {
        $(
            impl Shape for $ty {
                const KIND: Kind = $kind;
            }

            impl Sent for $ty {
                fn json(self) -> Option<Value> {
                    Some(Value::from(self))
                }
            }
        )*
    };
}

plain! {
    bool => Kind::Bool,
    i32 => Kind::Integer,
    u32 => Kind::Integer,
    f64 => Kind::Number,
    String => Kind::Text,
    Value => Kind::Any,
}

impl<T: Shape> Shape for Option<T> {
    const KIND: Kind = T::KIND;
    const REQUIRED: bool = false;
}

impl<T: Sent> Sent for Option<T> {
    fn json(self) -> Option<Value> {
        self.and_then(T::json)
    }
}

impl<T: Shape> Shape for Vec<T> {
    const KIND: Kind = Kind::List(&T::KIND);
}

impl<T: Sent> Sent for Vec<T> {
    fn json(self) -> Option<Value> {
        Some(self.into_iter().filter_map(T::json).collect())
    }
}

impl<T: Shape> Shape for BTreeMap<String, T> {
    const KIND: Kind = Kind::Map(&T::KIND);
}

impl<T: Sent> Sent for BTreeMap<String, T> {
    fn json(self) -> Option<Value> {
        let sent = |(key, value): (String, T)| Some((key, value.json()?));
        Some(Value::Object(self.into_iter().filter_map(sent).collect()))
    }
}

/// The key a field is sent under: its own name, unless another is given.
macro_rules! key {
    ($field:ident) => {
        stringify!($field)
    };
    ($field:ident $key:literal) => {
        $key
    };
}
pub(crate) use key;

/// The parts of a record both directions share: the struct and its description.
macro_rules! record {
    (
        $(#[doc = $doc:literal])*
        #[derive($($derive:ident),*)]
        $name:ident {
            $($(#[$meta:meta])* $field:ident $(as $key:literal)? : $ty:ty),* $(,)?
        }
    ) => {
        $(#[doc = $doc])*
        #[derive($($derive),*)]
        pub struct $name {
            $($(#[$meta])* pub $field: $ty,)*
        }

        impl $name {
            pub const RECORD: Record = Record {
                name: stringify!($name),
                doc: concat!($($doc, "\n"),*),
                fields: &[$(Field {
                    name: stringify!($field),
                    key: key!($field $($key)?),
                    kind: <$ty as Shape>::KIND,
                    required: <$ty as Shape>::REQUIRED,
                }),*],
            };
        }

        impl Shape for $name {
            const KIND: Kind = Kind::Record(&Self::RECORD);
        }
    };
}
pub(crate) use record;

/// An object the app sends: arguments, or a row in them.
macro_rules! sent {
    (
        $(#[doc = $doc:literal])*
        $name:ident { $($field:ident $(as $key:literal)? : $ty:ty),* $(,)? }
    ) => {
        record! {
            $(#[doc = $doc])*
            #[derive(Clone, Default, PartialEq)]
            $name { $($field $(as $key)? : $ty),* }
        }

        impl Sent for $name {
            fn json(self) -> Option<Value> {
                #[allow(unused_mut)]
                let mut object = Map::new();
                $(
                    if let Some(value) = self.$field.json() {
                        object.insert(key!($field $($key)?).to_owned(), value);
                    }
                )*
                Some(Value::Object(object))
            }
        }
    };
}
pub(crate) use sent;

/// An object the engine answers with, or a row in one. A key that isn't an `Option` has to be there.
macro_rules! answered {
    (
        $(#[doc = $doc:literal])*
        $(#[derive($($also:ident),*)])?
        $name:ident {
            $($(#[$meta:meta])* $field:ident $(as $key:literal)? : $ty:ty),* $(,)?
        }
    ) => {
        record! {
            $(#[doc = $doc])*
            #[derive(Clone, Debug, Default, PartialEq, Deserialize $($(, $also)*)?)]
            $name { $($(#[$meta])* $(#[serde(rename = $key)])? $field $(as $key)? : $ty),* }
        }
    };
}
pub(crate) use answered;

/// A text that is one of a few, each with the name it's sent as.
macro_rules! choice {
    (
        $(#[$enum_meta:meta])*
        $name:ident { $($(#[$meta:meta])* $value:ident = $text:literal),* $(,)? }
    ) => {
        $(#[$enum_meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
        pub enum $name {
            $($(#[$meta])* #[serde(rename = $text)] $value,)*
        }

        impl $name {
            pub const CHOICE: Choice = Choice {
                name: stringify!($name),
                values: &[$((stringify!($value), $text)),*],
            };

            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$value => $text,)*
                }
            }

            pub fn named(text: &str) -> Option<Self> {
                match text {
                    $($text => Some(Self::$value),)*
                    _ => None,
                }
            }
        }

        impl Shape for $name {
            const KIND: Kind = Kind::Choice(&Self::CHOICE);
        }

        impl Sent for $name {
            fn json(self) -> Option<Value> {
                Some(Value::from(self.as_str()))
            }
        }
    };
}
pub(crate) use choice;

/// The calls of a list, each with its arguments and answer.
macro_rules! services {
    (
        $(#[$list_meta:meta])*
        $list:ident;
        $(
            $(#[doc = $doc:literal])*
            $call:ident($name:ident { $($body:tt)* }) -> $answer:ty;
        )*
    ) => {
        $(
            sent! { $(#[doc = $doc])* $name { $($body)* } }

            impl crate::Service for $name {
                const NAME: &'static str = stringify!($call);
                type Answer = $answer;
            }
        )*

        $(#[$list_meta])*
        pub const $list: &[schema::Service] = &[
            $(schema::Service {
                name: stringify!($call),
                args: &$name::RECORD,
                answer: <$answer as Shape>::KIND,
            }),*
        ];
    };
}
pub(crate) use services;
