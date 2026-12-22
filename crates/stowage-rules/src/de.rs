//! Deserialisation helpers shared by the config's value types.

use std::fmt;
use std::marker::PhantomData;
use std::ops::Range;

use serde::de::{Error, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use toml::Spanned;

/// A list of strings, or a string written on its own as shorthand for a list of one. Includes the
/// spans of the list and of each string.
pub(crate) type Strings = Spanned<Vec<Spanned<String>>>;

/// What a string-or-list value accepts, as worded in error messages.
///
/// A trait on marker types rather than a value, since [`Spanned`] only deserialises a type
/// implementing [`Deserialize`], which can't be passed a value.
pub(crate) trait Expected {
    /// What one item is, such as "a glob string".
    const ITEM: &'static str;
    /// The whole value, such as "a glob string or a list of them".
    const VALUE: &'static str;
    /// The error for a table. Tables are reserved for matchers or combinators, so none is
    /// accepted.
    const TABLE: &'static str;
}

/// A string or a list of strings, as written.
pub(crate) enum StringOrList {
    /// A string on its own. It has the same span as the whole value, but a visitor isn't told the
    /// span of the value it visits. [`into_strings`](Self::into_strings) adds it.
    String(String),
    List(Vec<Spanned<String>>),
}

impl StringOrList {
    /// Returns the strings, given that the whole value is at `span`.
    pub(crate) fn into_strings(self, span: Range<usize>) -> Strings {
        let strings = match self {
            Self::String(string) => vec![Spanned::new(span.clone(), string)],
            Self::List(strings) => strings,
        };
        Spanned::new(span, strings)
    }
}

/// Deserialises a string, or a list of strings, into a list.
///
/// Uses hand-written visitors rather than an untagged enum, so that a table gets `E::TABLE` as its
/// error, instead of "data did not match any variant of untagged enum".
pub(crate) fn strings<'de, E: Expected, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Strings, D::Error> {
    let value = Spanned::<Value<E>>::deserialize(deserializer)?;
    let span = value.span();
    Ok(value.into_inner().value.into_strings(span))
}

/// Reads the rest of `seq` as a list of strings.
pub(crate) fn list<'de, E: Expected, A: SeqAccess<'de>>(
    mut seq: A,
) -> Result<Vec<Spanned<String>>, A::Error> {
    let mut items = Vec::new();
    while let Some(item) = seq.next_element::<Spanned<Item<E>>>()? {
        items.push(Spanned::new(item.span(), item.into_inner().string));
    }
    Ok(items)
}

/// A string-or-list value, with the errors worded by `E`.
struct Value<E> {
    value: StringOrList,
    expected: PhantomData<E>,
}

/// A string in a list, with the errors worded by `E`.
struct Item<E> {
    string: String,
    expected: PhantomData<E>,
}

struct ValueVisitor<E>(PhantomData<E>);

struct ItemVisitor<E>(PhantomData<E>);

impl<'de, E: Expected> Deserialize<'de> for Value<E> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = deserializer.deserialize_any(ValueVisitor::<E>(PhantomData))?;
        Ok(Self {
            value,
            expected: PhantomData,
        })
    }
}

impl<'de, E: Expected> Deserialize<'de> for Item<E> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let string = deserializer.deserialize_any(ItemVisitor::<E>(PhantomData))?;
        Ok(Self {
            string,
            expected: PhantomData,
        })
    }
}

impl<'de, E: Expected> Visitor<'de> for ValueVisitor<E> {
    type Value = StringOrList;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(E::VALUE)
    }

    fn visit_str<Err: Error>(self, value: &str) -> Result<StringOrList, Err> {
        Ok(StringOrList::String(value.to_owned()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<StringOrList, A::Error> {
        list::<E, A>(seq).map(StringOrList::List)
    }

    fn visit_map<A: MapAccess<'de>>(self, _map: A) -> Result<StringOrList, A::Error> {
        Err(Error::custom(E::TABLE))
    }
}

impl<'de, E: Expected> Visitor<'de> for ItemVisitor<E> {
    type Value = String;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(E::ITEM)
    }

    fn visit_str<Err: Error>(self, value: &str) -> Result<String, Err> {
        Ok(value.to_owned())
    }

    fn visit_map<A: MapAccess<'de>>(self, _map: A) -> Result<String, A::Error> {
        Err(Error::custom(E::TABLE))
    }
}
