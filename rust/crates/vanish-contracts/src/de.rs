//! Deserialization helpers for the ways a field may be absent or unreadable.

use std::fmt;
use std::str::FromStr;

use serde::de::{DeserializeOwned, Error, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::check::Checked;

/// A union whose variants are named by one string field.
pub trait Tagged {
    /// The field that names the variant.
    const TAG: &'static str;
    /// Whether unknown tags decode into an open variant instead of failing.
    const HAS_OPEN: bool = false;
    /// Whether some variant accepts this tag (`None` when the field is missing).
    fn knows(tag: Option<&str>) -> bool;
}

/// A tag from a newer peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownTag {
    pub tag: Box<str>,
}

pub(crate) fn tag<'a, E: Error>(value: &'a Value, field: &str) -> Result<Option<&'a str>, E> {
    let Value::Object(object) = value else {
        return Err(E::custom("expected an object"));
    };
    match object.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(tag)) => Ok(Some(tag)),
        Some(_) => Err(E::custom(format_args!("expected `{field}` to be a string"))),
    }
}

pub(crate) fn unknown_tag<E: Error>(field: &str, tag: Option<&str>) -> E {
    match tag {
        Some(tag) => E::custom(format_args!("unknown `{field}` {tag:?}")),
        None => E::custom(format_args!("missing field `{field}`")),
    }
}

/// A field that may be left out but must not be `null`.
pub(crate) fn some<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// A field that must be present and may be `null`.
pub(crate) fn required<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    Option::deserialize(deserializer)
}

/// A field whose unreadable values count as absent.
pub(crate) fn lenient<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    deserializer: D,
    check: impl FnOnce(&mut T) -> Checked,
) -> Result<Option<T>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    let _raw = crate::json::RawGuard::set(false);
    Ok(T::deserialize(value)
        .ok()
        .and_then(|mut decoded| check(&mut decoded).ok().map(|()| decoded)))
}

/// A list that drops the items it cannot read.
pub(crate) struct Readable<T>(pub Vec<T>);

impl<'de, T: DeserializeOwned> Deserialize<'de> for Readable<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if crate::json::RawGuard::allowed() {
            struct RawReadable<T>(std::marker::PhantomData<T>);
            impl<'de, T: DeserializeOwned> Visitor<'de> for RawReadable<T> {
                type Value = Vec<T>;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("a sequence")
                }
                fn visit_seq<A: serde::de::SeqAccess<'de>>(
                    self,
                    mut seq: A,
                ) -> Result<Vec<T>, A::Error> {
                    let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                    while let Some(raw) = seq.next_element::<&'de serde_json::value::RawValue>()? {
                        if let Ok(item) = serde_json::from_str::<T>(raw.get()) {
                            out.push(item);
                        }
                    }
                    Ok(out)
                }
            }
            return deserializer
                .deserialize_seq(RawReadable(std::marker::PhantomData))
                .map(Self);
        }
        let items = Vec::<Value>::deserialize(deserializer)?;
        let _raw = crate::json::RawGuard::set(false);
        Ok(Self(
            items
                .into_iter()
                .filter_map(|item| T::deserialize(item).ok())
                .collect(),
        ))
    }
}

/// Whether `value` names a variant this build does not have.
pub(crate) fn has_unknown_tag<T: Tagged>(value: &Value) -> bool {
    value
        .get(T::TAG)
        .and_then(Value::as_str)
        .is_some_and(|tag| !T::knows(Some(tag)))
}

/// A list that drops unknown variants; a malformed known one still fails.
pub(crate) struct KnownTags<T>(pub Vec<T>);

impl<'de, T: Tagged + DeserializeOwned> Deserialize<'de> for KnownTags<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if crate::json::RawGuard::allowed() {
            struct RawKnownTags<T>(std::marker::PhantomData<T>);
            impl<'de, T: Tagged + DeserializeOwned> Visitor<'de> for RawKnownTags<T> {
                type Value = Vec<T>;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("a sequence")
                }
                fn visit_seq<A: serde::de::SeqAccess<'de>>(
                    self,
                    mut seq: A,
                ) -> Result<Vec<T>, A::Error> {
                    let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                    while let Some(raw) = seq.next_element::<&'de serde_json::value::RawValue>()? {
                        let text = raw.get();
                        if !T::HAS_OPEN {
                            match serde_json::from_str::<T>(text) {
                                Ok(item) => {
                                    out.push(item);
                                    continue;
                                }
                                Err(err) => {
                                    let item: Value =
                                        serde_json::from_str(text).map_err(A::Error::custom)?;
                                    if has_unknown_tag::<T>(&item) {
                                        continue;
                                    }
                                    return Err(A::Error::custom(err));
                                }
                            }
                        }
                        if let Some(scan) = crate::json::scan_top_level(text, Some(T::TAG), false) {
                            if scan.tag.is_some_and(|tag| !T::knows(Some(tag))) {
                                continue;
                            }
                            out.push(serde_json::from_str::<T>(text).map_err(A::Error::custom)?);
                        } else {
                            let item: Value =
                                serde_json::from_str(text).map_err(A::Error::custom)?;
                            if !has_unknown_tag::<T>(&item) {
                                let _raw = crate::json::RawGuard::set(false);
                                out.push(T::deserialize(item).map_err(A::Error::custom)?);
                            }
                        }
                    }
                    Ok(out)
                }
            }
            return deserializer
                .deserialize_seq(RawKnownTags(std::marker::PhantomData))
                .map(Self);
        }
        let items = Vec::<Value>::deserialize(deserializer)?;
        let _raw = crate::json::RawGuard::set(false);
        items
            .into_iter()
            .filter(|item| !has_unknown_tag::<T>(item))
            .map(|item| T::deserialize(item).map_err(D::Error::custom))
            .collect::<Result<_, _>>()
            .map(Self)
    }
}

/// A row wrapping a tagged union in its `item` field.
pub(crate) trait Row {
    type Item: Tagged;
}

/// A list that drops rows whose item is an unknown variant.
pub(crate) struct KnownRows<T>(pub Vec<T>);

impl<'de, T: Row + DeserializeOwned> Deserialize<'de> for KnownRows<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if crate::json::RawGuard::allowed() {
            struct RawKnownRows<T>(std::marker::PhantomData<T>);
            impl<'de, T: Row + DeserializeOwned> Visitor<'de> for RawKnownRows<T> {
                type Value = Vec<T>;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("a sequence")
                }
                fn visit_seq<A: serde::de::SeqAccess<'de>>(
                    self,
                    mut seq: A,
                ) -> Result<Vec<T>, A::Error> {
                    let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                    while let Some(raw) = seq.next_element::<&'de serde_json::value::RawValue>()? {
                        let text = raw.get();
                        if !T::Item::HAS_OPEN {
                            match serde_json::from_str::<T>(text) {
                                Ok(row) => {
                                    out.push(row);
                                    continue;
                                }
                                Err(err) => {
                                    let row: Value =
                                        serde_json::from_str(text).map_err(A::Error::custom)?;
                                    if row.get("item").is_some_and(has_unknown_tag::<T::Item>) {
                                        continue;
                                    }
                                    return Err(A::Error::custom(err));
                                }
                            }
                        }
                        match crate::json::top_field_raw(text, "item") {
                            Some(Some(item_raw)) => {
                                if let Some(scan) =
                                    crate::json::scan_top_level(item_raw, Some(T::Item::TAG), false)
                                {
                                    if scan.tag.is_some_and(|tag| !T::Item::knows(Some(tag))) {
                                        continue;
                                    }
                                    out.push(
                                        serde_json::from_str::<T>(text)
                                            .map_err(A::Error::custom)?,
                                    );
                                    continue;
                                }
                            }
                            Some(None) => {
                                out.push(
                                    serde_json::from_str::<T>(text).map_err(A::Error::custom)?,
                                );
                                continue;
                            }
                            None => {}
                        }
                        let row: Value = serde_json::from_str(text).map_err(A::Error::custom)?;
                        if !row.get("item").is_some_and(has_unknown_tag::<T::Item>) {
                            let _raw = crate::json::RawGuard::set(false);
                            out.push(T::deserialize(row).map_err(A::Error::custom)?);
                        }
                    }
                    Ok(out)
                }
            }
            return deserializer
                .deserialize_seq(RawKnownRows(std::marker::PhantomData))
                .map(Self);
        }
        let rows = Vec::<Value>::deserialize(deserializer)?;
        let _raw = crate::json::RawGuard::set(false);
        rows.into_iter()
            .filter(|row| !row.get("item").is_some_and(has_unknown_tag::<T::Item>))
            .map(|row| T::deserialize(row).map_err(D::Error::custom))
            .collect::<Result<_, _>>()
            .map(Self)
    }
}

pub(crate) fn literal_str<'de, D: Deserializer<'de>>(
    deserializer: D,
    expected: &'static str,
) -> Result<(), D::Error> {
    struct Literal(&'static str);

    impl serde::de::Visitor<'_> for Literal {
        type Value = ();

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "{:?}", self.0)
        }

        fn visit_str<E: Error>(self, value: &str) -> Result<(), E> {
            if value == self.0 {
                Ok(())
            } else {
                Err(E::invalid_value(serde::de::Unexpected::Str(value), &self))
            }
        }
    }

    deserializer.deserialize_str(Literal(expected))
}

pub(crate) fn literal<'de, D, T>(deserializer: D, expected: T) -> Result<(), D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + PartialEq + std::fmt::Display,
{
    if T::deserialize(deserializer)? == expected {
        Ok(())
    } else {
        Err(D::Error::custom(format_args!("expected {expected}")))
    }
}

pub(crate) fn parsed<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: FromStr,
    T::Err: std::fmt::Display,
{
    struct Parsed<T>(std::marker::PhantomData<T>);

    impl<T> serde::de::Visitor<'_> for Parsed<T>
    where
        T: FromStr,
        T::Err: std::fmt::Display,
    {
        type Value = T;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a string")
        }

        fn visit_str<E: Error>(self, value: &str) -> Result<T, E> {
            value.parse().map_err(E::custom)
        }
    }

    deserializer.deserialize_str(Parsed(std::marker::PhantomData))
}
