//! The Codex app-server messages the client reads.

/// Declares a string enum that keeps values added after the pinned CLI.
macro_rules! string_enum {
    ($name:ident { $($variant:ident = $value:literal,)* }) => {
        #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
        #[serde(from = "String")]
        pub enum $name {
            $($variant,)*
            Other(String),
        }

        impl $name {
            /// The string Codex uses on the wire.
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $value,)*
                    Self::Other(value) => value,
                }
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                match value.as_str() {
                    $($value => Self::$variant,)*
                    _ => Self::Other(value),
                }
            }
        }
    };
}

#[allow(clippy::large_enum_variant, clippy::struct_excessive_bools)]
mod generated;

pub use generated::*;
