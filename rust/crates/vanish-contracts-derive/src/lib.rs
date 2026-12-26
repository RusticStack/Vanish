//! `#[derive(Read)]`: `Deserialize` for a struct with named fields, written as a map visitor
//! only. serde's own derive also writes an array form, a field name visitor and two wrappers per
//! custom field, which was most of the time and memory `vanish-contracts` took to compile.
//!
//! It reads the `#[serde]` attributes the contracts use and refuses any other; derive
//! `Deserialize` for a type that needs one. The code it writes calls `crate::read`.

use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use quote::{format_ident, quote};
use syn::ext::IdentExt as _;
use syn::meta::ParseNestedMeta;
use syn::{Attribute, Data, DeriveInput, Error, ExprPath, Fields, LitStr, Result, Token};

#[proc_macro_derive(Read, attributes(serde))]
pub fn read(input: TokenStream) -> TokenStream {
    let input = syn::parse_macro_input!(input as DeriveInput);
    expand(&input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// What a field is when the JSON does not have it.
enum Absent {
    Error,
    Default,
    Call(ExprPath),
}

fn expand(input: &DeriveInput) -> Result<Tokens> {
    let name = &input.ident;
    let Data::Struct(data) = &input.data else {
        return Err(Error::new_spanned(name, "`Read` is for structs"));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(Error::new_spanned(name, "`Read` needs named fields"));
    };
    if !input.generics.params.is_empty() {
        return Err(Error::new_spanned(name, "`Read` has no generics"));
    }

    let (mut camel_case, mut remote) = (false, false);
    serde_attributes(&input.attrs, |meta| {
        if meta.path.is_ident("rename_all") && text(&meta)?.value() == "camelCase" {
            camel_case = true;
        } else if meta.path.is_ident("remote") && text(&meta)?.value() == "Self" {
            remote = true;
        } else {
            return Err(meta.error("`Read` does not support this; derive `Deserialize`"));
        }
        Ok(())
    })?;

    let (mut keys, mut seeds, mut slots, mut arms, mut values) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (index, field) in fields.named.iter().enumerate() {
        let Some(ident) = &field.ident else { continue };
        let ty = &field.ty;
        let plain = ident.unraw().to_string();
        let mut key = if camel_case { camel(&plain) } else { plain };
        let (mut absent, mut with) = (Absent::Error, None);
        serde_attributes(&field.attrs, |meta| {
            if meta.path.is_ident("default") {
                absent = if meta.input.peek(Token![=]) {
                    Absent::Call(text(&meta)?.parse()?)
                } else {
                    Absent::Default
                };
            } else if meta.path.is_ident("deserialize_with") {
                with = Some(text(&meta)?.parse::<ExprPath>()?);
            } else if meta.path.is_ident("rename") {
                key = text(&meta)?.value();
            } else if meta.path.is_ident("skip_serializing_if")
                || meta.path.is_ident("serialize_with")
            {
                text(&meta)?;
            } else {
                return Err(meta.error("`Read` does not support this; derive `Deserialize`"));
            }
            Ok(())
        })?;

        let slot = format_ident!("field{index}");
        slots.push(
            quote!(let mut #slot: ::core::option::Option<#ty> = ::core::option::Option::None;),
        );
        match &with {
            None => arms.push(quote!(#index => crate::read::field(&mut #slot, #key, &mut map)?,)),
            Some(path) => {
                let seed = format_ident!("With{index}");
                seeds.push(quote! {
                    struct #seed;
                    impl<'de> ::serde::de::DeserializeSeed<'de> for #seed {
                        type Value = #ty;
                        fn deserialize<D: ::serde::Deserializer<'de>>(
                            self,
                            deserializer: D,
                        ) -> ::core::result::Result<#ty, D::Error> {
                            #path(deserializer)
                        }
                    }
                });
                arms.push(quote! {
                    #index => crate::read::field_with(&mut #slot, #key, &mut map, #seed)?,
                });
            }
        }
        let value = match absent {
            Absent::Error if with.is_some() => quote!(crate::read::required(#slot, #key)?),
            Absent::Error => quote!(crate::read::or_missing(#slot, #key)?),
            Absent::Default => quote!(#slot.unwrap_or_default()),
            Absent::Call(path) => quote!(#slot.unwrap_or_else(#path)),
        };
        values.push(quote!(#ident: #value));
        keys.push(key);
    }

    let expecting = format!("struct {name}");
    let key_count = keys.len();
    let indices: Vec<usize> = (0..key_count).collect();
    let body = quote! {
        #(#seeds)*
        const KEYS: &[&str] = &[#(#keys),*];
        struct Key;
        impl<'de> ::serde::de::DeserializeSeed<'de> for Key {
            type Value = usize;

            fn deserialize<D: ::serde::Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> ::core::result::Result<usize, D::Error> {
                deserializer.deserialize_identifier(self)
            }
        }
        impl ::serde::de::Visitor<'_> for Key {
            type Value = usize;

            fn expecting(&self, out: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                out.write_str("field identifier")
            }

            fn visit_str<E: ::serde::de::Error>(
                self,
                key: &str,
            ) -> ::core::result::Result<usize, E> {
                ::core::result::Result::Ok(match key {
                    #(#keys => #indices,)*
                    _ => #key_count,
                })
            }
        }
        struct Visit;
        impl<'de> ::serde::de::Visitor<'de> for Visit {
            type Value = #name;

            fn expecting(&self, out: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                out.write_str(#expecting)
            }

            fn visit_map<A: ::serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> ::core::result::Result<#name, A::Error> {
                #(#slots)*
                while let ::core::option::Option::Some(index) = map.next_key_seed(Key)? {
                    match index {
                        #(#arms)*
                        _ => crate::read::skip(&mut map)?,
                    }
                }
                ::core::result::Result::Ok(#name { #(#values),* })
            }
        }
        deserializer.deserialize_struct(stringify!(#name), KEYS, Visit)
    };
    let signature = quote! {
        fn deserialize<D: ::serde::Deserializer<'de>>(
            deserializer: D,
        ) -> ::core::result::Result<Self, D::Error>
    };
    Ok(if remote {
        let visibility = &input.vis;
        let signature = quote! {
            #visibility fn deserialize<'de, D: ::serde::Deserializer<'de>>(
                deserializer: D,
            ) -> ::core::result::Result<Self, D::Error>
        };
        quote!(#[automatically_derived] impl #name { #signature { #body } })
    } else {
        quote! {
            #[automatically_derived]
            impl<'de> ::serde::Deserialize<'de> for #name { #signature { #body } }
        }
    })
}

fn serde_attributes(
    attributes: &[Attribute],
    mut each: impl FnMut(ParseNestedMeta<'_>) -> Result<()>,
) -> Result<()> {
    attributes
        .iter()
        .filter(|attribute| attribute.path().is_ident("serde"))
        .try_for_each(|attribute| attribute.parse_nested_meta(&mut each))
}

/// The `"..."` of `name = "..."`.
fn text(meta: &ParseNestedMeta<'_>) -> Result<LitStr> {
    meta.value()?.parse()
}

/// serde's `camelCase` of a field name.
fn camel(field: &str) -> String {
    let mut out = String::with_capacity(field.len());
    let mut upper = false;
    for character in field.chars() {
        if character == '_' {
            upper = !out.is_empty();
        } else if upper {
            out.push(character.to_ascii_uppercase());
            upper = false;
        } else {
            out.push(character);
        }
    }
    out
}
