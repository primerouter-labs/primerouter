//! Declaration tooling only. Product catalogues and translations live in their owning repositories.
use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{Attribute, Data, DeriveInput, Expr, Fields, LitInt, LitStr, Type, parse_macro_input};

#[derive(Default)]
struct Declaration {
    http: Option<LitInt>,
    biz: Option<LitInt>,
    code: Option<LitStr>,
    message: Option<LitStr>,
    status: Option<Expr>,
    delegate: bool,
}

fn declaration(attrs: &[Attribute], name: &str) -> syn::Result<Declaration> {
    let mut out = Declaration::default();
    for attr in attrs.iter().filter(|attr| attr.path().is_ident(name)) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("delegate") {
                out.delegate = true;
                return Ok(());
            }
            if meta.path.is_ident("http") {
                out.http = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("biz") {
                out.biz = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("code") {
                out.code = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("message") {
                out.message = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("status") {
                out.status = Some(meta.value()?.parse()?);
            } else {
                return Err(meta.error("unknown error declaration attribute"));
            }
            Ok(())
        })?;
    }
    Ok(out)
}

fn descriptor(
    decl: &Declaration,
    at: impl quote::ToTokens,
) -> syn::Result<proc_macro2::TokenStream> {
    if let Some(status) = &decl.status {
        return Ok(quote!((#status).descriptor_value()));
    }
    let missing = || {
        syn::Error::new_spanned(
            &at,
            "declare http, biz, code and message (or status/delegate)",
        )
    };
    let http = decl.http.as_ref().ok_or_else(missing)?;
    let biz = decl.biz.as_ref().ok_or_else(missing)?;
    let code = decl.code.as_ref().ok_or_else(missing)?;
    let message = decl.message.as_ref().ok_or_else(missing)?;
    let h = http.base10_parse::<u16>()?;
    let b = biz.base10_parse::<i32>()?;
    let c = code.value();
    if !(100..=599).contains(&h)
        || b <= 0
        || message.value().trim().is_empty()
        || c.len() > 128
        || !c.starts_with(|c: char| c.is_ascii_uppercase())
        || c.split('_').any(|part| {
            part.is_empty()
                || !part
                    .bytes()
                    .all(|v| v.is_ascii_uppercase() || v.is_ascii_digit())
        })
    {
        return Err(syn::Error::new_spanned(at, "invalid stable error identity"));
    }
    Ok(quote!(::primerouter_error_contract::ApiStatusDescriptor::new(#http, #biz, #code, #message)))
}

fn definition(
    desc: &proc_macro2::TokenStream,
    params: &[proc_macro2::TokenStream],
) -> proc_macro2::TokenStream {
    quote!(::primerouter_error_contract::ErrorDefinition {
        status: #desc,
        params: &[#(#params),*],
        source: ::primerouter_error_contract::ErrorSource { path: file!(), line: line!() },
    })
}

#[proc_macro_derive(ApiStatus, attributes(api_status))]
pub fn api_status(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand_status(input)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn expand_status(input: DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let Data::Enum(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input,
            "ApiStatus requires an enum",
        ));
    };
    let name = &input.ident;
    let mut arms = Vec::new();
    let mut defs = Vec::new();
    let mut refs = Vec::new();
    for variant in &data.variants {
        let id = &variant.ident;
        let decl = declaration(&variant.attrs, "api_status")?;
        if decl.delegate {
            if !matches!(&variant.fields, Fields::Unnamed(fields) if fields.unnamed.len()==1) {
                return Err(syn::Error::new_spanned(
                    variant,
                    "delegate requires one tuple field",
                ));
            }
            arms.push(quote!(Self::#id(value) => value.descriptor_value()));
        } else {
            if !matches!(variant.fields, Fields::Unit) {
                return Err(syn::Error::new_spanned(
                    variant,
                    "ApiStatus variants must be unit or delegate",
                ));
            }
            let desc = descriptor(&decl, variant)?;
            arms.push(quote!(Self::#id => #desc));
            if decl.status.is_none() {
                defs.push(definition(&desc, &[]));
            } else {
                refs.push(definition(&desc, &[]));
            }
        }
    }
    Ok(quote! {
        impl #name { pub const fn descriptor_value(self) -> ::primerouter_error_contract::ApiStatusDescriptor { match self { #(#arms),* } } }
        impl ::primerouter_error_contract::ApiStatus for #name {
            fn descriptor(self) -> ::primerouter_error_contract::ApiStatusDescriptor { self.descriptor_value() }
        }
        impl ::primerouter_error_contract::ErrorCatalog for #name {
            const DEFINITIONS: &'static [::primerouter_error_contract::ErrorDefinition] = &[#(#defs),*];
            const REFERENCES: &'static [::primerouter_error_contract::ErrorDefinition] = &[#(#refs),*];
        }
        const _: () = ::primerouter_error_contract::validate_definitions(<#name as ::primerouter_error_contract::ErrorCatalog>::DEFINITIONS);
        impl From<#name> for ::primerouter_error_contract::RemoteErrorIdentity {
            fn from(value: #name) -> Self { value.descriptor_value().identity() }
        }
    })
}

#[proc_macro_derive(
    ErrorContract,
    attributes(error_contract, error_param, error_source, error_causes, error_context)
)]
pub fn error_contract(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand_contract(input)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn expand_contract(input: DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let name = &input.ident;
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &input,
            "declare concrete error types",
        ));
    }
    let mut arms = Vec::new();
    let mut defs = Vec::new();
    let mut refs = Vec::new();
    let variants: Vec<_> = match &input.data {
        Data::Enum(data) => data
            .variants
            .iter()
            .map(|v| (quote!(Self::#v), &v.attrs, &v.fields, Some(&v.ident)))
            .collect(),
        Data::Struct(data) => vec![(quote!(Self), &input.attrs, &data.fields, None)],
        _ => {
            return Err(syn::Error::new_spanned(
                &input,
                "ErrorContract requires struct or enum",
            ));
        }
    };
    for (_, attrs, fields, variant) in variants {
        let head = if let Some(v) = variant {
            quote!(Self::#v)
        } else {
            quote!(Self)
        };
        let decl = declaration(attrs, "error_contract")?;
        let mut bindings = Vec::new();
        let mut inserts = Vec::new();
        let mut params = Vec::new();
        let mut causes = Vec::new();
        for (i, field) in fields.iter().enumerate() {
            let binding = field
                .ident
                .clone()
                .unwrap_or_else(|| format_ident!("field_{i}"));
            bindings.push(binding.clone());
            if let Some(attr) = field
                .attrs
                .iter()
                .find(|a| a.path().is_ident("error_param"))
            {
                let mut key = field
                    .ident
                    .as_ref()
                    .map(ToString::to_string)
                    .ok_or_else(|| {
                        syn::Error::new_spanned(field, "parameter requires a named field")
                    })?;
                if !matches!(attr.meta, syn::Meta::Path(_)) {
                    attr.parse_nested_meta(|meta| {
                        if !meta.path.is_ident("name") {
                            return Err(meta.error("expected name"));
                        }
                        key = meta.value()?.parse::<LitStr>()?.value();
                        Ok(())
                    })?;
                }
                let ty: &Type = &field.ty;
                inserts.push(quote!(record.params.insert(#key.into(), ::primerouter_error_contract::ErrorParameter::to_value(#binding));));
                params.push(quote!(::primerouter_error_contract::ErrorParameterDefinition { name: #key, value_type: <#ty as ::primerouter_error_contract::ErrorParameter>::TYPE }));
            }
            if field
                .attrs
                .iter()
                .any(|a| a.path().is_ident("error_causes"))
            {
                causes.push(quote!(for cause in #binding { record.causes.push(::primerouter_error_contract::ErrorContract::failure_record(cause)); }));
            }
            if field
                .attrs
                .iter()
                .any(|a| a.path().is_ident("error_context"))
            {
                causes.push(quote!(record.contexts.push(#binding.clone());));
            }
            if field
                .attrs
                .iter()
                .any(|a| a.path().is_ident("error_source"))
            {
                causes.push(quote!(if let Some(cause) = #binding.record() { record.causes.push(cause.clone()); }));
            }
        }
        let pattern = match fields {
            Fields::Unit => quote!(#head),
            Fields::Named(_) => quote!(#head { #(#bindings),* }),
            Fields::Unnamed(_) => quote!(#head(#(#bindings),*)),
        };
        if decl.delegate {
            if bindings.len() != 1 {
                return Err(syn::Error::new_spanned(
                    fields,
                    "delegate requires exactly one field",
                ));
            }
            let field = &bindings[0];
            arms.push(quote!(#pattern => ::primerouter_error_contract::ErrorContract::failure_record(#field)));
        } else {
            let desc = descriptor(&decl, name)?;
            arms.push(quote!(#pattern => { let mut record = ::primerouter_error_contract::FailureRecord::new((#desc).identity()); #(#inserts)* #(#causes)* record }));
            // An inline declaration owns its definition. A status reference is not a second owner.
            if decl.status.is_none() {
                defs.push(definition(&desc, &params));
            } else {
                refs.push(definition(&desc, &params));
            }
        }
    }
    Ok(quote! {
        impl ::primerouter_error_contract::ErrorContract for #name {
            fn identity(&self) -> ::primerouter_error_contract::RemoteErrorIdentity { self.failure_record().identity }
            fn parameters(&self) -> ::primerouter_error_contract::ErrorParameters { self.failure_record().params }
            #[allow(unused_variables, unused_mut)]
            fn failure_record(&self) -> ::primerouter_error_contract::FailureRecord { match self { #(#arms),* } }
        }
        impl ::primerouter_error_contract::ErrorCatalog for #name {
            const DEFINITIONS: &'static [::primerouter_error_contract::ErrorDefinition] = &[#(#defs),*];
            const REFERENCES: &'static [::primerouter_error_contract::ErrorDefinition] = &[#(#refs),*];
        }
        const _: () = ::primerouter_error_contract::validate_definitions(<#name as ::primerouter_error_contract::ErrorCatalog>::DEFINITIONS);
        impl From<#name> for ::primerouter_error_contract::FailureRecord {
            fn from(value: #name) -> Self { ::primerouter_error_contract::ErrorContract::failure_record(&value) }
        }
    })
}
