//! Type labels, description preference and composition indices for schema rows.

use std::fmt;

use crate::models::Schema;
use crate::utils::decode_json_pointer_token;

/// Whether a GraphQL argument schema is (a list of) a `$ref` to a schema type.
pub(super) fn names_schema_type(schema: &Schema) -> bool {
    schema.reference.is_some() || schema.items.as_deref().is_some_and(names_schema_type)
}

/// Internal schema extension flag requesting that a `$ref` row prefer its own
/// field-level `description` over the referenced target's description (used by
/// non-OpenAPI adapters such as Protobuf without altering OpenAPI rendering or
/// breaking public struct literals).
pub(crate) const PREFER_REF_DESCRIPTION_EXT: &str = "x-vimanam-prefer-ref-description";

pub(super) fn prefer_ref_description(schema: &Schema) -> bool {
    schema
        .extensions
        .get(PREFER_REF_DESCRIPTION_EXT)
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

pub(super) fn inlined_ref_description(schema: &Schema, resolved: &Schema) -> Option<String> {
    let field_desc = schema.description.as_deref()?;
    match resolved.description.as_deref() {
        Some(target) if !target.is_empty() && target != "Protocol Buffers message" => {
            Some(format!("{field_desc}\n\n{target}"))
        }
        _ => Some(field_desc.to_owned()),
    }
}

pub(super) fn composition_source_index(variant: &Schema, index: usize, selected: bool) -> usize {
    if selected {
        variant
            .extensions
            .get("x-vimanam-selected-index")
            .and_then(serde_json::Value::as_u64)
            .map(|index| index as usize)
            .unwrap_or(index)
    } else {
        index
    }
}

pub(super) fn append_enum(description: &mut String, schema: &Schema, enabled: bool) {
    if enabled && let Some(values) = &schema.enum_values {
        description.push_str("; Enum: ");
        description.push_str(
            &values
                .iter()
                .map(serde_json::Value::to_string)
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
}

/// A compact one-line type name for a nested schema inside a keyword suffix.
fn keyword_schema_name(schema: &Schema) -> String {
    if let Some(reference) = &schema.reference {
        return format!("ref {}", short_schema_reference(reference));
    }
    schema_type_label(schema).to_string()
}

/// Append the 3.1 keyword constraints that the field table has no column for
/// (#167), in a stable order. Description-suffix rows keep the existing four
/// columns and golden Markdown unchanged for documents without these keys.
pub(super) fn append_keyword_details(description: &mut String, schema: &Schema) {
    use crate::models::AdditionalProperties;

    fn push_detail(description: &mut String, detail: &str) {
        if description.is_empty() || description == "-" {
            description.clear();
            description.push_str(detail);
        } else {
            description.push_str("; ");
            description.push_str(detail);
        }
    }

    if let Some(value) = schema.const_value() {
        push_detail(description, &format!("Always `{value}`"));
    }
    if let Some(examples) = schema.examples() {
        let rendered = serde_json::to_string(examples).unwrap_or_else(|_| "[]".into());
        push_detail(description, &format!("Examples: {rendered}"));
    } else if let Some(example) = schema.extensions.get("example") {
        push_detail(description, &format!("Example: {example}"));
    }
    match (schema.content_encoding(), schema.content_media_type()) {
        (Some(encoding), Some(media)) => {
            push_detail(description, &format!("Content: {encoding} of {media}"));
        }
        (Some(encoding), None) => push_detail(description, &format!("Content: {encoding}")),
        (None, Some(media)) => push_detail(description, &format!("Content: {media}")),
        (None, None) => {}
    }
    if let Some(value) = schema.exclusive_minimum()
        && value.is_number()
    {
        push_detail(description, &format!("> {value}"));
    }
    if let Some(value) = schema.exclusive_maximum()
        && value.is_number()
    {
        push_detail(description, &format!("< {value}"));
    }
    for (extra, noun) in [
        (schema.unevaluated_properties(), "properties"),
        (schema.unevaluated_items(), "items"),
    ] {
        match extra {
            Some(AdditionalProperties::Bool(false)) => {
                push_detail(
                    description,
                    &format!("No other {noun} (including through allOf)"),
                );
            }
            Some(AdditionalProperties::Bool(true)) | None => {}
            Some(AdditionalProperties::Schema(child)) => {
                push_detail(
                    description,
                    &format!("No other {noun} except {}", keyword_schema_name(child)),
                );
            }
        }
    }
    if let Some(dependencies) = schema.dependent_required() {
        for (property, required) in dependencies {
            if required.is_empty() {
                continue;
            }
            let names = required
                .iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ");
            let verb = if required.len() == 1 { "is" } else { "are" };
            push_detail(
                description,
                &format!("If `{property}` then {names} {verb} required"),
            );
        }
    }
    if schema.if_schema().is_some()
        || schema.then_schema().is_some()
        || schema.else_schema().is_some()
    {
        let mut parts = Vec::new();
        if let Some(condition) = schema.if_schema() {
            parts.push(format!("if {}", keyword_schema_name(condition)));
        }
        if let Some(then) = schema.then_schema() {
            parts.push(format!("then {}", keyword_schema_name(then)));
        }
        if let Some(otherwise) = schema.else_schema() {
            parts.push(format!("else {}", keyword_schema_name(otherwise)));
        }
        push_detail(description, &format!("Conditional: {}", parts.join(", ")));
    }
    if let Some(not) = schema.not() {
        push_detail(
            description,
            &format!("Must not match {}", keyword_schema_name(not)),
        );
    }
}

/// Returns a `Display` adapter for the schema type label, writing directly into
/// the formatter without an intermediate `String` allocation (#74).
///
/// Examples: `"string"`, `"integer(int64)"`, `"array<string>"`, `"object"`,
/// `"enum[3]"`, `"boolean | null"`.
pub(super) fn schema_type_label(schema: &Schema) -> impl fmt::Display + '_ {
    fmt::from_fn(move |f| {
        // A boolean schema has no `type`, no rows and no description: `true`
        // is the empty schema and `false` accepts nothing (#167).
        if let Some(value) = schema.bool_schema {
            f.write_str(if value { "any" } else { "never" })?;
            return Ok(());
        }
        // Core type token — each branch writes directly into the formatter.
        if let Some(schema_type) = &schema.schema_type {
            if schema_type == "array" {
                f.write_str("array<")?;
                if let Some(items) = schema.items.as_deref() {
                    write!(f, "{}", schema_type_hint(items))?;
                } else if schema.prefix_items().is_some_and(|items| !items.is_empty()) {
                    f.write_str("tuple")?;
                } else {
                    f.write_str("unknown")?;
                }
                f.write_str(">")?;
            } else if let Some(format) = &schema.format {
                write!(f, "{schema_type}({format})")?;
            } else {
                f.write_str(schema_type)?;
            }
        } else if schema.properties.is_some() {
            f.write_str("object")?;
        } else if let Some(items) = schema.items.as_deref() {
            write!(f, "array<{}>", schema_type_hint(items))?;
        } else if schema.all_of.as_ref().is_some_and(|v| !v.is_empty()) {
            f.write_str("allOf")?;
        } else if schema.one_of.as_ref().is_some_and(|v| !v.is_empty()) {
            f.write_str("oneOf")?;
        } else if schema.any_of.as_ref().is_some_and(|v| !v.is_empty()) {
            f.write_str("anyOf")?;
        } else if let Some(enum_values) = &schema.enum_values {
            write!(f, "enum[{}]", enum_values.len())?;
        } else {
            f.write_str("unknown")?;
        }

        // Nullable suffix.
        if schema.nullable.unwrap_or(false) && schema.schema_type.as_deref() != Some("null") {
            f.write_str(" | null")?;
        }

        Ok(())
    })
}

/// Returns a `Display` adapter for a compact one-word type hint used inside
/// `array<…>` labels, writing directly into the formatter (#74).
pub(super) fn schema_type_hint(schema: &Schema) -> impl fmt::Display + '_ {
    fmt::from_fn(move |f| {
        if let Some(value) = schema.bool_schema {
            f.write_str(if value { "any" } else { "never" })
        } else if let Some(reference) = &schema.reference {
            write!(f, "ref {}", short_schema_reference(reference))
        } else if let Some(schema_type) = &schema.schema_type {
            f.write_str(schema_type)
        } else if schema.properties.is_some() {
            f.write_str("object")
        } else if schema.items.is_some() {
            f.write_str("array")
        } else {
            f.write_str("unknown")
        }
    })
}

pub(crate) fn short_schema_reference(reference: &str) -> String {
    reference
        .rsplit('/')
        .next()
        .map(|token| decode_json_pointer_token(token).into_owned())
        .unwrap_or_else(|| reference.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_type_does_not_repeat_the_nullable_suffix() {
        let schema = Schema {
            schema_type: Some("null".into()),
            nullable: Some(true),
            ..Schema::default()
        };
        assert_eq!(schema_type_label(&schema).to_string(), "null");
    }
}
