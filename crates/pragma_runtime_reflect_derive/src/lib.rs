//! `#[derive(Reflect)]` for `pragma_runtime_reflect` (DECISIONS #50).
//!
//! Use it through `pragma_runtime_reflect::Reflect` (or `pragma_runtime::reflect::Reflect`
//! with `#[reflect(crate = "pragma_runtime::reflect")]`); the attributes are documented there.
//! The generated code is plain safe Rust: field tables in `const` blocks, a `match` per
//! operation, no `unsafe`, no allocation except building `Value`s.
#![forbid(unsafe_code)]

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as Tokens};
use quote::{format_ident, quote};
use syn::spanned::Spanned;
use syn::{
    Attribute, Data, DeriveInput, Expr, Fields, GenericParam, Ident, LitInt, LitStr, Path, Type,
    parse_macro_input,
};

/// Derives `pragma_runtime_reflect::Reflect` for a struct, tuple struct, unit struct or enum.
#[proc_macro_derive(Reflect, attributes(reflect))]
pub fn derive_reflect(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match expand(&input) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

/// Type-level attributes.
struct TypeAttrs {
    name: Option<LitStr>,
    version: Option<LitInt>,
    read_only: bool,
    krate: Path,
}

/// Field-level attributes.
#[derive(Default)]
struct FieldAttrs {
    skip: bool,
    min: Option<Expr>,
    max: Option<Expr>,
    step: Option<Expr>,
    hidden: bool,
    read_only: bool,
    color: bool,
    unit: Option<LitStr>,
    label: Option<LitStr>,
    tooltip: Option<LitStr>,
}

/// One reflected (or skipped) field.
struct Field {
    /// The name in reflection: the identifier, or `"0"`, `"1"` for tuple fields.
    name: String,
    /// How to reach it: `a` or `0`.
    member: syn::Member,
    /// The binding in enum patterns.
    binding: Ident,
    ty: Type,
    attrs: FieldAttrs,
    doc: Option<String>,
}

/// The first paragraph of the doc comment, joined into one line.
fn first_doc_line(attrs: &[Attribute]) -> Option<String> {
    let mut paragraph: Vec<String> = Vec::new();
    for attr in attrs {
        if !attr.path().is_ident("doc") {
            continue;
        }
        if let syn::Meta::NameValue(nv) = &attr.meta
            && let Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(s),
                ..
            }) = &nv.value
        {
            let text = s.value();
            let line = text.trim();
            if line.is_empty() {
                if paragraph.is_empty() {
                    continue;
                }
                break;
            }
            paragraph.push(line.to_owned());
        }
    }
    if paragraph.is_empty() {
        None
    } else {
        Some(paragraph.join(" "))
    }
}

fn type_attrs(attrs: &[Attribute]) -> syn::Result<TypeAttrs> {
    let mut out = TypeAttrs {
        name: None,
        version: None,
        read_only: false,
        krate: syn::parse_quote!(::pragma_runtime_reflect),
    };
    for attr in attrs.iter().filter(|a| a.path().is_ident("reflect")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("name") {
                out.name = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("version") {
                out.version = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("read_only") {
                out.read_only = true;
            } else if meta.path.is_ident("crate") {
                let lit: LitStr = meta.value()?.parse()?;
                out.krate = lit.parse()?;
            } else {
                return Err(meta.error(
                    "unknown type attribute; expected `name`, `version`, `read_only` or `crate`",
                ));
            }
            Ok(())
        })?;
    }
    Ok(out)
}

fn field_attrs(attrs: &[Attribute]) -> syn::Result<FieldAttrs> {
    let mut out = FieldAttrs::default();
    for attr in attrs.iter().filter(|a| a.path().is_ident("reflect")) {
        attr.parse_nested_meta(|meta| {
            let p = &meta.path;
            if p.is_ident("skip") {
                out.skip = true;
            } else if p.is_ident("min") {
                out.min = Some(meta.value()?.parse()?);
            } else if p.is_ident("max") {
                out.max = Some(meta.value()?.parse()?);
            } else if p.is_ident("step") {
                out.step = Some(meta.value()?.parse()?);
            } else if p.is_ident("hidden") {
                out.hidden = true;
            } else if p.is_ident("read_only") {
                out.read_only = true;
            } else if p.is_ident("color") {
                out.color = true;
            } else if p.is_ident("unit") {
                out.unit = Some(meta.value()?.parse()?);
            } else if p.is_ident("label") {
                out.label = Some(meta.value()?.parse()?);
            } else if p.is_ident("tooltip") {
                out.tooltip = Some(meta.value()?.parse()?);
            } else {
                return Err(meta.error(
                    "unknown field attribute; expected `skip`, `min`, `max`, `step`, `hidden`, \
                     `read_only`, `color`, `unit`, `label` or `tooltip`",
                ));
            }
            Ok(())
        })?;
    }
    if out.min.is_some() != out.max.is_some() {
        return Err(syn::Error::new(
            attrs.first().map_or_else(Span::call_site, Spanned::span),
            "`min` and `max` go together: a range needs both",
        ));
    }
    Ok(out)
}

fn collect_fields(fields: &Fields) -> syn::Result<(Vec<Field>, bool)> {
    let tuple = matches!(fields, Fields::Unnamed(_));
    let mut out = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let (name, member) = match &field.ident {
            Some(ident) => (ident.to_string(), syn::Member::Named(ident.clone())),
            None => (
                index.to_string(),
                syn::Member::Unnamed(syn::Index::from(index)),
            ),
        };
        out.push(Field {
            name,
            member,
            binding: format_ident!("__reflect_f{}", index),
            ty: field.ty.clone(),
            attrs: field_attrs(&field.attrs)?,
            doc: first_doc_line(&field.attrs),
        });
    }
    Ok((out, tuple))
}

fn meta_tokens(krate: &Path, field: &Field) -> Tokens {
    let a = &field.attrs;
    let mut tokens = quote!(#krate::FieldMeta::new());
    if let (Some(min), Some(max)) = (&a.min, &a.max) {
        tokens = quote!(#tokens.with_range((#min) as f64, (#max) as f64));
    }
    if let Some(step) = &a.step {
        tokens = quote!(#tokens.with_step((#step) as f64));
    }
    if a.hidden {
        tokens = quote!(#tokens.hidden());
    }
    if a.read_only {
        tokens = quote!(#tokens.read_only());
    }
    if a.color {
        tokens = quote!(#tokens.color());
    }
    if let Some(unit) = &a.unit {
        tokens = quote!(#tokens.with_unit(#unit));
    }
    if let Some(label) = &a.label {
        tokens = quote!(#tokens.with_label(#label));
    }
    let tooltip = a
        .tooltip
        .as_ref()
        .map(LitStr::value)
        .or_else(|| field.doc.clone());
    if let Some(tooltip) = tooltip {
        tokens = quote!(#tokens.with_tooltip(#tooltip));
    }
    tokens
}

fn field_table(krate: &Path, fields: &[Field]) -> Tokens {
    let entries = fields.iter().filter(|f| !f.attrs.skip).map(|f| {
        let name = &f.name;
        let ty = &f.ty;
        let meta = meta_tokens(krate, f);
        quote!(#krate::FieldInfo::new(#name, <#ty as #krate::Reflect>::type_info, #meta))
    });
    quote!(&[#(#entries),*])
}

/// `Value` field list of the reflected fields, each read through `access(field)`.
fn to_value_fields(krate: &Path, fields: &[Field], access: impl Fn(&Field) -> Tokens) -> Tokens {
    let p = quote!(#krate::__private);
    let entries = fields.iter().filter(|f| !f.attrs.skip).map(|f| {
        let name = &f.name;
        let get = access(f);
        quote!((#p::ToOwned::to_owned(#name), #krate::Reflect::to_value(#get)))
    });
    quote!(#p::Vec::from([#(#entries),*]))
}

/// The `match` arms applying a `Value` field list to fields reached through `access(field)`.
fn apply_fields(krate: &Path, fields: &[Field], access: impl Fn(&Field) -> Tokens) -> Tokens {
    let p = quote!(#krate::__private);
    let arms = fields.iter().filter(|f| !f.attrs.skip).map(|f| {
        let name = &f.name;
        let get = access(f);
        quote!(#name => #krate::Reflect::apply(#get, __reflect_v)?,)
    });
    quote! {
        for (__reflect_name, __reflect_v) in __reflect_fields {
            match __reflect_name.as_str() {
                #(#arms)*
                __reflect_other => return #p::Err(#p::unknown_field(__reflect_other)),
            }
        }
    }
}

/// The initializers building every field (skipped ones from `Default`).
fn build_fields(krate: &Path, fields: &[Field], tuple: bool) -> Tokens {
    let p = quote!(#krate::__private);
    let inits = fields.iter().map(|f| {
        let ty = &f.ty;
        let value = if f.attrs.skip {
            quote!(<#ty as #p::Default>::default())
        } else {
            let name = &f.name;
            quote!(<#ty as #krate::Reflect>::from_value(
                #p::require_field(__reflect_fields, __REFLECT_NAME, #name)?
            )?)
        };
        if tuple {
            value
        } else {
            let member = &f.member;
            quote!(#member: #value)
        }
    });
    if tuple {
        quote!((#(#inits),*))
    } else {
        quote!({ #(#inits),* })
    }
}

fn field_lookup(
    krate: &Path,
    fields: &[Field],
    access: impl Fn(&Field) -> Tokens,
    mutable: bool,
) -> Vec<Tokens> {
    fields
        .iter()
        .filter(|f| !f.attrs.skip)
        .map(|f| {
            let name = &f.name;
            let get = access(f);
            if mutable {
                quote!(#name => #krate::__private::Some(#krate::Reflect::as_reflect_mut(#get)),)
            } else {
                quote!(#name => #krate::__private::Some(#krate::Reflect::as_reflect(#get)),)
            }
        })
        .collect()
}

fn expand(input: &DeriveInput) -> syn::Result<Tokens> {
    let attrs = type_attrs(&input.attrs)?;
    let krate = &attrs.krate;
    let p = quote!(#krate::__private);
    let ident = &input.ident;
    let stable_name = attrs
        .name
        .as_ref()
        .map_or_else(|| ident.to_string(), LitStr::value);
    let mut info_mods = Tokens::new();
    if let Some(version) = &attrs.version {
        info_mods = quote!(#info_mods.with_version(#version));
    }
    if attrs.read_only {
        info_mods = quote!(#info_mods.read_only());
    }
    if let Some(doc) = first_doc_line(&input.attrs) {
        info_mods = quote!(#info_mods.with_doc(#doc));
    }

    let mut generics = input.generics.clone();
    for param in &mut generics.params {
        if let GenericParam::Type(ty) = param {
            ty.bounds.push(syn::parse_quote!(#krate::Reflect));
        }
    }
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();

    let body = match &input.data {
        Data::Struct(data) => {
            let (fields, tuple) = collect_fields(&data.fields)?;
            let table = field_table(krate, &fields);
            let self_access = |f: &Field| {
                let m = &f.member;
                quote!(&self.#m)
            };
            let self_access_mut = |f: &Field| {
                let m = &f.member;
                quote!(&mut self.#m)
            };
            let to_value = to_value_fields(krate, &fields, self_access);
            let apply = apply_fields(krate, &fields, self_access_mut);
            let build = match &data.fields {
                Fields::Unit => Tokens::new(),
                _ => build_fields(krate, &fields, tuple),
            };
            let lookup = field_lookup(krate, &fields, self_access, false);
            let lookup_mut = field_lookup(krate, &fields, self_access_mut, true);
            quote! {
                fn type_info() -> #krate::TypeInfo {
                    let fields: &'static [#krate::FieldInfo] = const { #table };
                    #krate::TypeInfo::new::<Self>(
                        __REFLECT_NAME,
                        #krate::TypeKind::Struct { fields, tuple: #tuple },
                    ) #info_mods
                }
                fn to_value(&self) -> #krate::Value {
                    #krate::Value::Struct(#to_value)
                }
                fn apply(&mut self, value: &#krate::Value) -> #p::Result<(), #krate::ReflectError> {
                    let __reflect_fields = #p::expect_struct(value, __REFLECT_NAME)?;
                    #apply
                    #p::Ok(())
                }
                fn from_value(value: &#krate::Value) -> #p::Result<Self, #krate::ReflectError> {
                    let __reflect_fields = #p::expect_struct(value, __REFLECT_NAME)?;
                    #p::Ok(Self #build)
                }
                fn field(&self, name: &str) -> #p::Option<&dyn #krate::Reflect> {
                    match name {
                        #(#lookup)*
                        _ => #p::None,
                    }
                }
                fn field_mut(&mut self, name: &str) -> #p::Option<&mut dyn #krate::Reflect> {
                    match name {
                        #(#lookup_mut)*
                        _ => #p::None,
                    }
                }
            }
        }
        Data::Enum(data) => {
            if data.variants.is_empty() {
                return Err(syn::Error::new(
                    ident.span(),
                    "Reflect cannot be derived for an enum without variants",
                ));
            }
            let mut variant_infos = Vec::new();
            let mut to_value_arms = Vec::new();
            let mut apply_arms = Vec::new();
            let mut build_arms = Vec::new();
            let mut field_arms = Vec::new();
            let mut field_mut_arms = Vec::new();
            let mut variant_arms = Vec::new();
            for variant in &data.variants {
                let vident = &variant.ident;
                let vname = vident.to_string();
                let (fields, tuple) = collect_fields(&variant.fields)?;
                let table = field_table(krate, &fields);
                variant_infos
                    .push(quote!(#krate::VariantInfo::new(#vname, const { #table }, #tuple)));
                // The pattern binding every field (skipped ones too, unused).
                let pattern = match &variant.fields {
                    Fields::Unit => quote!(Self::#vident),
                    Fields::Unnamed(_) => {
                        let binds = fields.iter().map(|f| &f.binding);
                        quote!(Self::#vident(#(#binds),*))
                    }
                    Fields::Named(_) => {
                        let binds = fields.iter().map(|f| {
                            let m = &f.member;
                            let b = &f.binding;
                            quote!(#m: #b)
                        });
                        quote!(Self::#vident { #(#binds),* })
                    }
                };
                let bind_access = |f: &Field| {
                    let b = &f.binding;
                    quote!(#b)
                };
                let to_value = to_value_fields(krate, &fields, bind_access);
                to_value_arms.push(quote! {
                    #pattern => #krate::Value::Enum {
                        variant: #p::ToOwned::to_owned(#vname),
                        fields: #to_value,
                    },
                });
                let apply = apply_fields(krate, &fields, bind_access);
                apply_arms.push(quote! {
                    #pattern if __reflect_variant == #vname => {
                        #apply
                        return #p::Ok(());
                    }
                });
                let build = match &variant.fields {
                    Fields::Unit => Tokens::new(),
                    _ => build_fields(krate, &fields, tuple),
                };
                build_arms.push(quote!(#vname => #p::Ok(Self::#vident #build),));
                for f in fields.iter().filter(|f| !f.attrs.skip) {
                    let name = &f.name;
                    let b = &f.binding;
                    field_arms.push(quote! {
                        (#pattern, #name) => #p::Some(#krate::Reflect::as_reflect(#b)),
                    });
                    field_mut_arms.push(quote! {
                        (#pattern, #name) => #p::Some(#krate::Reflect::as_reflect_mut(#b)),
                    });
                }
                let wildcard = match &variant.fields {
                    Fields::Unit => quote!(Self::#vident),
                    Fields::Unnamed(_) => quote!(Self::#vident(..)),
                    Fields::Named(_) => quote!(Self::#vident { .. }),
                };
                variant_arms.push(quote!(#wildcard => #p::Some(#vname),));
            }
            quote! {
                fn type_info() -> #krate::TypeInfo {
                    let variants: &'static [#krate::VariantInfo] = const { &[#(#variant_infos),*] };
                    #krate::TypeInfo::new::<Self>(
                        __REFLECT_NAME,
                        #krate::TypeKind::Enum { variants },
                    ) #info_mods
                }
                fn to_value(&self) -> #krate::Value {
                    match self {
                        #(#to_value_arms)*
                    }
                }
                fn apply(&mut self, value: &#krate::Value) -> #p::Result<(), #krate::ReflectError> {
                    let (__reflect_variant, __reflect_fields) = #p::expect_enum(value, __REFLECT_NAME)?;
                    match self {
                        #(#apply_arms)*
                        _ => {}
                    }
                    // Another variant: build it whole.
                    *self = <Self as #krate::Reflect>::from_value(value)?;
                    #p::Ok(())
                }
                fn from_value(value: &#krate::Value) -> #p::Result<Self, #krate::ReflectError> {
                    let (__reflect_variant, __reflect_fields) = #p::expect_enum(value, __REFLECT_NAME)?;
                    match __reflect_variant {
                        #(#build_arms)*
                        __reflect_other => #p::Err(#p::unknown_variant(__REFLECT_NAME, __reflect_other)),
                    }
                }
                fn field(&self, name: &str) -> #p::Option<&dyn #krate::Reflect> {
                    match (self, name) {
                        #(#field_arms)*
                        _ => #p::None,
                    }
                }
                fn field_mut(&mut self, name: &str) -> #p::Option<&mut dyn #krate::Reflect> {
                    match (self, name) {
                        #(#field_mut_arms)*
                        _ => #p::None,
                    }
                }
                fn variant(&self) -> #p::Option<&'static str> {
                    match self {
                        #(#variant_arms)*
                    }
                }
            }
        }
        Data::Union(data) => {
            return Err(syn::Error::new(
                data.union_token.span,
                "Reflect cannot be derived for a union",
            ));
        }
    };

    Ok(quote! {
        #[automatically_derived]
        #[allow(
            unused_variables,
            unreachable_patterns,
            clippy::match_single_binding,
            clippy::needless_return,
            clippy::unnecessary_cast
        )]
        impl #impl_generics #krate::Reflect for #ident #ty_generics #where_clause {
            #body
            fn info(&self) -> #krate::TypeInfo {
                <Self as #krate::Reflect>::type_info()
            }
            fn as_any(&self) -> &dyn #p::Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn #p::Any {
                self
            }
            fn as_reflect(&self) -> &dyn #krate::Reflect {
                self
            }
            fn as_reflect_mut(&mut self) -> &mut dyn #krate::Reflect {
                self
            }
        }
    })
    .map(|tokens| {
        // The stable name as an associated-free constant visible to every method.
        let tokens_with_name = quote! {
            const _: () = {
                const __REFLECT_NAME: &str = #stable_name;
                #tokens
            };
        };
        tokens_with_name
    })
}
