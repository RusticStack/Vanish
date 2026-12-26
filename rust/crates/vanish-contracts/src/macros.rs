//! Macros behind the generated types.

/// A field that always holds one string.
macro_rules! literal {
    ($name:ident, $value:literal) => {
        #[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name;

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str($value)
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str($value)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                crate::de::literal_str(deserializer, $value).map(|()| Self)
            }
        }
    };
}

/// A field that always holds one boolean.
macro_rules! bool_literal {
    ($name:ident, $value:literal) => {
        #[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name;

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_bool($value)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                crate::de::literal(deserializer, $value).map(|()| Self)
            }
        }
    };
}

/// A field that always holds one integer.
macro_rules! int_literal {
    ($name:ident, $value:literal) => {
        #[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name;

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_u64($value)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                crate::de::literal(deserializer, $value).map(|()| Self)
            }
        }
    };
}

/// A closed set of strings.
macro_rules! string_enum {
    (pub enum $name:ident { $($variant:ident = $value:literal,)+ }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name {
            $($variant,)+
        }

        impl $name {
            /// Every value, in declaration order.
            pub const ALL: &'static [Self] = &[$(Self::$variant,)+];

            /// The string on the wire.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $value,)+
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl std::str::FromStr for $name {
            type Err = crate::check::Invalid;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                match value {
                    $($value => Ok(Self::$variant),)+
                    _ => Err(crate::check::Invalid::unknown_value(value, &[$($value,)+])),
                }
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                crate::de::parsed(deserializer)
            }
        }
    };
}

/// A union told apart by one string field.
///
/// Variants sharing a tag are tried in order. `other` takes any other tag,
/// `open` keeps unknown tags (decode only), `fallback` rewrites them, `check` validates the result.
macro_rules! tagged_union {
    (
        pub enum $name:ident : $tag:literal {
            $($variant:ident($ty:ty) = $($pattern:pat_param)|+,)+
        }
        $(other $other:ident($other_ty:ty);)?
        $(open $open:ident;)?
        $(fallback $fallback:path;)?
        $(check $check:path;)?
        $(wire $wire:path;)?
    ) => {
        crate::macros::tagged_union_type!($name { $($variant($ty),)+ $($other($other_ty),)? } $($open)?);

        impl crate::de::Tagged for $name {
            const TAG: &'static str = $tag;
            const HAS_OPEN: bool = crate::macros::has_open!($($open)?);

            #[allow(unreachable_patterns)]
            fn knows(tag: Option<&str>) -> bool {
                match tag {
                    $($($pattern)|+ => true,)+
                    _ => false,
                }
            }
        }

        impl $name {
            fn serialize_plain<S: serde::Serializer>(
                &self,
                serializer: S,
            ) -> Result<S::Ok, S::Error> {
                crate::macros::tagged_union_serialize!(
                    self, serializer, { $($variant)+ $($other)? } $($open)?
                )
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                crate::macros::wire_serialize!($name $($wire)?; self, serializer)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                use serde::de::Error as _;

                let finish = |decoded: Self| -> Result<Self, D::Error> {
                    $($check(&decoded).map_err(D::Error::custom)?;)?
                    Ok(decoded)
                };
                let from_value = |#[allow(unused_mut)] mut value: serde_json::Value| -> Result<Self, D::Error> {
                    $(($wire.expand)(&mut value);)?
                    let _raw = crate::json::RawGuard::set(false);
                    let tag = crate::de::tag::<D::Error>(&value, $tag)?;
                    let mut failure = None;
                    $(
                        #[allow(unreachable_patterns)]
                        let matches = match tag {
                            $($pattern)|+ => true,
                            _ => false,
                        };
                        if matches {
                            match <$ty>::deserialize(&value) {
                                Ok(decoded) => return finish(Self::$variant(decoded)),
                                Err(error) => failure = Some(error),
                            }
                        }
                    )+
                    if let Some(error) = failure {
                        return Err(D::Error::custom(error));
                    }
                    $(
                        if tag.is_some() {
                            return <$other_ty>::deserialize(&value)
                                .map(Self::$other)
                                .map_err(D::Error::custom);
                        }
                    )?
                    $(
                        if let Some(tag) = tag {
                            return Ok(Self::$open(crate::de::UnknownTag { tag: tag.into() }));
                        }
                    )?
                    $(
                        return $fallback(&value).map_err(D::Error::custom);
                    )?
                    #[allow(unreachable_code)]
                    {
                        Err(crate::de::unknown_tag($tag, tag))
                    }
                };
                if crate::json::RawGuard::allowed() {
                    let raw: &'de serde_json::value::RawValue =
                        serde::Deserialize::deserialize(deserializer)?;
                    let text = raw.get();
                    let check_wire = crate::macros::has_wire!($($wire)?);
                    let expanded = if check_wire && crate::json::might_have_wire_keys(text) {
                        if let Some(expanded) = crate::macros::expand_raw!(text; $($wire)?) {
                            Some(expanded)
                        } else {
                            let value = serde_json::from_str::<serde_json::Value>(text)
                                .map_err(D::Error::custom)?;
                            return from_value(value);
                        }
                    } else {
                        None
                    };
                    let text = expanded.as_deref().unwrap_or(text);
                    if let Some(scan) = crate::json::scan_top_level(text, Some($tag), false) {
                        let tag = scan.tag;
                        let mut failure = None;
                        $(
                            #[allow(unreachable_patterns)]
                            let matches = match tag {
                                $($pattern)|+ => true,
                                _ => false,
                            };
                            if matches {
                                match serde_json::from_str::<$ty>(text) {
                                    Ok(decoded) => return finish(Self::$variant(decoded)),
                                    Err(error) => failure = Some(error),
                                }
                            }
                        )+
                        if let Some(error) = failure {
                            return Err(D::Error::custom(error));
                        }
                        $(
                            if tag.is_some() {
                                return serde_json::from_str::<$other_ty>(text)
                                    .map(Self::$other)
                                    .map_err(D::Error::custom);
                            }
                        )?
                        $(
                            if let Some(tag) = tag {
                                return Ok(Self::$open(crate::de::UnknownTag { tag: tag.into() }));
                            }
                        )?
                        $(
                            let _ = &text;
                            let value = serde_json::from_str::<serde_json::Value>(text)
                                .map_err(D::Error::custom)?;
                            let _raw = crate::json::RawGuard::set(false);
                            return $fallback(&value).map_err(D::Error::custom);
                        )?
                        #[allow(unreachable_code)]
                        {
                            return Err(crate::de::unknown_tag($tag, tag));
                        }
                    }
                    let value = serde_json::from_str::<serde_json::Value>(text)
                        .map_err(D::Error::custom)?;
                    return from_value(value);
                }
                let value = serde_json::Value::deserialize(deserializer)?;
                from_value(value)
            }
        }
    };
}

macro_rules! tagged_union_type {
    ($name:ident { $($variant:ident($ty:ty),)+ }) => {
        #[derive(Debug, Clone, PartialEq)]
        pub enum $name {
            $($variant($ty),)+
        }
    };
    ($name:ident { $($variant:ident($ty:ty),)+ } $open:ident) => {
        #[derive(Debug, Clone, PartialEq)]
        pub enum $name {
            $($variant($ty),)+
            /// A tag this build does not know. It can be read but not written.
            $open(crate::de::UnknownTag),
        }
    };
}

macro_rules! tagged_union_serialize {
    ($this:ident, $serializer:ident, { $($variant:ident)+ }) => {
        match $this {
            $(Self::$variant(value) => serde::Serialize::serialize(value, $serializer),)+
        }
    };
    ($this:ident, $serializer:ident, { $($variant:ident)+ } $open:ident) => {
        match $this {
            $(Self::$variant(value) => serde::Serialize::serialize(value, $serializer),)+
            Self::$open(unknown) => Err(serde::ser::Error::custom(format_args!(
                "cannot encode unknown tag {:?}",
                unknown.tag
            ))),
        }
    };
}

/// A string id that is valid by construction.
macro_rules! text_newtype {
    ($name:ident, $rules:expr) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// Normalises and validates an id.
            ///
            /// # Errors
            /// Returns [`crate::check::Invalid`] when the value breaks the rules of this id.
            pub fn new(value: impl Into<String>) -> Result<Self, crate::check::Invalid> {
                let mut value = value.into();
                crate::check::text(&mut value, $rules)?;
                Ok(Self(value))
            }

            /// For values written in this crate.
            #[allow(dead_code)]
            pub(crate) fn trusted(value: &str) -> Self {
                Self(value.to_owned())
            }

            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }

            #[must_use]
            pub fn into_string(self) -> String {
                self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl std::borrow::Borrow<str> for $name {
            fn borrow(&self) -> &str {
                &self.0
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let value = String::deserialize(deserializer)?;
                Self::new(value).map_err(serde::de::Error::custom)
            }
        }
    };
}

/// Expands a compact wire object into a plain JSON string when supported.
macro_rules! expand_raw {
    ($text:expr;) => {
        ::core::option::Option::<::std::string::String>::None
    };
    ($text:expr; $wire:path) => {
        $wire.expand_raw.and_then(|expand| expand($text))
    };
}

/// Whether a `tagged_union!` declares an open unknown-tag variant.
macro_rules! has_open {
    () => {
        false
    };
    ($open:ident) => {
        true
    };
}

/// Whether a `tagged_union!` declares a compact wire transform.
macro_rules! has_wire {
    () => {
        false
    };
    ($wire:path) => {
        true
    };
}

/// Serializes through the compact form when the type requests one.
macro_rules! wire_serialize {
    ($name:ident; $this:ident, $serializer:ident) => {
        $name::serialize_plain($this, $serializer)
    };
    ($name:ident $wire:path; $this:ident, $serializer:ident) => {{
        if !crate::wire::UsesWire::uses_wire($this) {
            return $name::serialize_plain($this, $serializer);
        }
        let plain = $name::serialize_plain($this, serde_json::value::Serializer)
            .map_err(serde::ser::Error::custom)?;
        serde::Serialize::serialize(&($wire.compact)(plain), $serializer)
    }};
}

/// Expands the compact form before decoding a struct derived with `remote = "Self"`
/// and applies it after encoding.
macro_rules! wire_form {
    ($name:ident, $wire:path) => {
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                if !crate::wire::UsesWire::uses_wire(self) {
                    return $name::serialize(self, serializer);
                }
                let plain = $name::serialize(self, serde_json::value::Serializer)
                    .map_err(serde::ser::Error::custom)?;
                serde::Serialize::serialize(&($wire.compact)(plain), serializer)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                if crate::json::RawGuard::allowed() {
                    let raw: &'de serde_json::value::RawValue =
                        serde::Deserialize::deserialize(deserializer)?;
                    let text = raw.get();
                    if !crate::json::might_have_wire_keys(text)
                        || matches!(
                            crate::json::scan_top_level(text, None, true),
                            Some(scan) if !scan.has_wire
                        )
                    {
                        let mut de = serde_json::Deserializer::from_str(text);
                        let value =
                            $name::deserialize(&mut de).map_err(serde::de::Error::custom)?;
                        de.end().map_err(serde::de::Error::custom)?;
                        return Ok(value);
                    }
                    if let Some(expand_raw) = $wire.expand_raw
                        && let Some(expanded) = expand_raw(text)
                    {
                        let mut de = serde_json::Deserializer::from_str(&expanded);
                        let value =
                            $name::deserialize(&mut de).map_err(serde::de::Error::custom)?;
                        de.end().map_err(serde::de::Error::custom)?;
                        return Ok(value);
                    }
                    let mut value: serde_json::Value =
                        serde_json::from_str(text).map_err(serde::de::Error::custom)?;
                    ($wire.expand)(&mut value);
                    let _raw = crate::json::RawGuard::set(false);
                    return $name::deserialize(value).map_err(serde::de::Error::custom);
                }
                let mut value =
                    <serde_json::Value as serde::Deserialize>::deserialize(deserializer)?;
                ($wire.expand)(&mut value);
                let _raw = crate::json::RawGuard::set(false);
                $name::deserialize(value).map_err(serde::de::Error::custom)
            }
        }
    };
}

/// Runs a cross-field check after decoding a struct derived with `remote = "Self"`.
macro_rules! checked {
    ($name:ident, $check:path) => {
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                $name::serialize(self, serializer)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let value = $name::deserialize(deserializer)?;
                $check(&value).map_err(serde::de::Error::custom)?;
                Ok(value)
            }
        }
    };
}

/// The table of RPC methods: a `Method` to dispatch on and one marker type per method.
macro_rules! rpc_methods {
    ($(
        $(#[$doc:meta])*
        $name:ident = $method:literal, $kind:ident, $input:ty => $output:ty, $error:ty;
    )+) => {
        /// Every method of the WebSocket RPC group.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Method {
            $($(#[$doc])* $name,)+
        }

        impl Method {
            pub const ALL: &'static [Self] = &[$(Self::$name,)+];

            /// The method tag on the wire.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$name => $method,)+
                }
            }

            #[must_use]
            pub fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($method => Some(Self::$name),)+
                    _ => None,
                }
            }

            /// Whether the method answers once or streams values.
            #[must_use]
            pub const fn kind(self) -> crate::RpcKind {
                match self {
                    $(Self::$name => crate::RpcKind::$kind,)+
                }
            }
        }

        /// One type per method, naming its input, output and error.
        pub mod methods {
            $(
                $(#[$doc])*
                #[derive(Debug, Clone, Copy)]
                pub struct $name;
            )+
        }

        $(
            impl crate::Rpc for methods::$name {
                const METHOD: Method = Method::$name;
                type Input = $input;
                type Output = $output;
                type Error = $error;
            }
        )+
    };
}

pub(crate) use {
    expand_raw, has_open, has_wire, tagged_union_serialize, tagged_union_type, wire_serialize,
};
