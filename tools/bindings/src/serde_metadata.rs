//! Preserve serde input defaults that ts-rs intentionally omits from output types.
use serde_json::{json, Map, Value};
use std::{fs, path::Path};
use syn::{punctuated::Punctuated, Attribute, Fields, Item, LitStr, Path as SynPath, Token};

#[derive(Default)]
struct Options {
    default: bool,
    rename: Option<String>,
    rename_all: Option<String>,
    tag: Option<String>,
    content: Option<String>,
}

fn options(attributes: &[Attribute]) -> syn::Result<Options> {
    let mut options = Options::default();
    for attribute in attributes.iter().filter(|a| a.path().is_ident("serde")) {
        attribute.parse_nested_meta(|meta| {
            if meta.path.is_ident("default") {
                options.default = true;
            }
            if meta.input.peek(Token![=]) {
                let value: LitStr = meta.value()?.parse()?;
                let target = if meta.path.is_ident("rename") {
                    Some(&mut options.rename)
                } else if meta.path.is_ident("rename_all") {
                    Some(&mut options.rename_all)
                } else if meta.path.is_ident("tag") {
                    Some(&mut options.tag)
                } else if meta.path.is_ident("content") {
                    Some(&mut options.content)
                } else {
                    None
                };
                if let Some(target) = target {
                    *target = Some(value.value());
                }
            } else if meta.input.peek(syn::token::Paren) {
                return Err(
                    meta.error("nested serde rename metadata needs explicit generator support")
                );
            }
            Ok(())
        })?;
    }
    Ok(options)
}

fn is_exported(attributes: &[Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        attribute.path().is_ident("derive")
            && attribute
                .parse_args_with(Punctuated::<SynPath, Token![,]>::parse_terminated)
                .is_ok_and(|paths| {
                    paths.iter().any(|path| {
                        path.segments
                            .last()
                            .is_some_and(|segment| segment.ident == "TS")
                    })
                })
    })
}

fn wire_name(name: &str, case: Option<&str>) -> Result<String, Box<dyn std::error::Error>> {
    match case {
        None | Some("PascalCase") => Ok(name.to_owned()),
        Some("snake_case") => {
            let mut result = String::new();
            // Match serde's enum-variant snake_case conversion.
            for (index, character) in name.chars().enumerate() {
                if index > 0 && character.is_uppercase() {
                    result.push('_');
                }
                result.push(character.to_ascii_lowercase());
            }
            Ok(result)
        }
        Some(other) => Err(format!("unsupported serde rename_all: {other}").into()),
    }
}

fn fields(fields: &Fields, defaults: bool) -> Result<Value, Box<dyn std::error::Error>> {
    let mut optional = Vec::new();
    for field in fields {
        let attributes = options(&field.attrs)?;
        if defaults || attributes.default {
            if let Some(name) = &field.ident {
                optional.push(attributes.rename.unwrap_or_else(|| name.to_string()));
            }
        }
    }
    optional.sort();
    Ok(json!({"optional": optional}))
}

fn collect_items(
    nodes: &[Item],
    output: &mut Map<String, Value>,
) -> Result<(), Box<dyn std::error::Error>> {
    for item in nodes {
        match item {
            Item::Struct(item) if is_exported(&item.attrs) => {
                let attributes = options(&item.attrs)?;
                let metadata = fields(&item.fields, attributes.default)?;
                if !metadata["optional"].as_array().unwrap().is_empty() {
                    output.insert(item.ident.to_string(), metadata);
                }
            }
            Item::Enum(item) if is_exported(&item.attrs) => {
                let attributes = options(&item.attrs)?;
                let mut variants = Map::new();
                for variant in &item.variants {
                    let attrs = options(&variant.attrs)?;
                    let metadata = fields(&variant.fields, attrs.default)?;
                    if !metadata["optional"].as_array().unwrap().is_empty() {
                        let name = attrs.rename.unwrap_or(wire_name(
                            &variant.ident.to_string(),
                            attributes.rename_all.as_deref(),
                        )?);
                        variants.insert(name, metadata);
                    }
                }
                if !variants.is_empty() {
                    output.insert(
                        item.ident.to_string(),
                        json!({"tag":attributes.tag,"content":attributes.content,"variants":variants}),
                    );
                }
            }
            Item::Mod(module) => {
                if let Some((_, children)) = &module.content {
                    collect_items(children, output)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn directory(
    path: &Path,
    output: &mut Map<String, Value>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut files = fs::read_dir(path)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?;
    files.sort();
    for path in files {
        if path.is_dir() {
            directory(&path, output)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            collect_items(&syn::parse_file(&fs::read_to_string(path)?)?.items, output)?;
        }
    }
    Ok(())
}

pub fn generate() -> Result<Value, Box<dyn std::error::Error>> {
    let mut output = Map::new();
    directory(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/core/src"),
        &mut output,
    )?;
    Ok(Value::Object(output))
}

#[cfg(test)]
#[path = "../tests/unit/serde_metadata.rs"]
mod tests;
