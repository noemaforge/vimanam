//! Conservative pagination inference from request controls and response shape.

use super::extensions::extensions_value;
use super::surface::{escape, schema_value};
use crate::contract::*;
use crate::resolve::{DocResolver, PairResolver, schemas_identical};
use crate::{Endpoint, Schema};
use serde_json::json;

pub(super) const SWAGGER_CONSTRAINT_SUFFIXES: [&str; 8] = [
    "/maximum",
    "/minimum",
    "/maxLength",
    "/minLength",
    "/maxItems",
    "/minItems",
    "/pattern",
    "/multipleOf",
];

pub(super) fn pagination_inputs_equal(
    old_ep: &Endpoint,
    new_ep: &Endpoint,
    resolver: &PairResolver,
) -> bool {
    let mut old_ctrls = old_ep
        .parameters
        .iter()
        .filter(|p| p.parameter_in == "query" && PAGINATION_CONTROLS.contains(&p.name.as_str()));
    let mut new_ctrls = new_ep
        .parameters
        .iter()
        .filter(|p| p.parameter_in == "query" && PAGINATION_CONTROLS.contains(&p.name.as_str()));
    loop {
        match (old_ctrls.next(), new_ctrls.next()) {
            (None, None) => break,
            (Some(a), Some(b)) => {
                if a.name != b.name {
                    return false;
                }
                let same_schema = match (&a.schema, &b.schema) {
                    (Some(sa), Some(sb)) => schemas_identical(sa, sb),
                    (None, None) => a.extensions == b.extensions,
                    _ => false,
                };
                if !same_schema {
                    return false;
                }
            }
            _ => return false,
        }
    }
    let mut old_2xx = old_ep
        .responses
        .iter()
        .filter(|(s, _)| s.starts_with('2'))
        .filter_map(|(s, r)| crate::markdown::response_schema(r).map(|schema| (s, schema)));
    let mut new_2xx = new_ep
        .responses
        .iter()
        .filter(|(s, _)| s.starts_with('2'))
        .filter_map(|(s, r)| crate::markdown::response_schema(r).map(|schema| (s, schema)));
    loop {
        match (old_2xx.next(), new_2xx.next()) {
            (None, None) => return true,
            (Some((sa, schema_a)), Some((sb, schema_b))) => {
                if sa != sb || !resolver.schemas_equal(schema_a, schema_b) {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

/// Request controls that establish an endpoint as possibly paginated. Names are
/// exact (unchanged since 2.0.0, so existing evidence and IDs are stable).
pub(super) const PAGINATION_CONTROLS: &[&str] = &[
    "page",
    "size",
    "pageSize",
    "page_size",
    "pageToken",
    "page_token",
    "cursor",
    "limit",
    "offset",
];
/// The exact top-level continuation names 2.0.0 recognised. A match on these
/// keeps the 2.0.0 evidence shape (see [`pagination`]).
pub(super) const LEGACY_CONTINUATIONS: &[&str] = &[
    "nextPageToken",
    "next_page_token",
    "nextPage",
    "next_page",
    "nextCursor",
    "next_cursor",
];
/// Controls that carry a continuation token back to the server; they
/// corroborate a generically named continuation field.
pub(super) const TOKEN_CONTROLS: &[&str] = &["cursor", "pageToken", "page_token"];
/// Continuation field names that are specific enough on their own, compared
/// after [`pagination_key`] normalisation.
pub(super) const SPECIFIC_CONTINUATIONS: &[&str] = &[
    "nextpagetoken",
    "nextpage",
    "nextcursor",
    "nextpagecursor",
    "nexttoken",
    "nextmarker",
    "nextlink",
    "nexturl",
    "nextpageurl",
    "nextpagelink",
    "aftercursor",
    "continuationtoken",
    "continuation",
    "lastevaluatedkey",
    "odatanextlink",
];
/// Common words that are continuations only with corroboration: a string
/// field (not a date) plus a token request control or an end-of-results flag.
pub(super) const GENERIC_CONTINUATIONS: &[&str] = &["cursor", "next", "after", "marker"];
/// Boolean end-of-results (or more-results) flags: supporting evidence only.
pub(super) const END_FLAGS: &[&str] = &[
    "hasmore",
    "hasnext",
    "hasnextpage",
    "hasmoreresults",
    "moreresults",
    "endofstream",
    "endofresults",
    "islast",
    "islastpage",
    "lastpage",
    "complete",
    "iscomplete",
    "done",
    "drained",
    "truncated",
    "istruncated",
];

/// Case-insensitive name key ignoring `_`, `-`, `@` and `.` separators, so
/// `next_cursor`, `nextCursor` and `@odata.nextLink` compare by their words.
pub(super) fn pagination_key(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '_' | '-' | '@' | '.'))
        .flat_map(char::to_lowercase)
        .collect()
}

pub(super) fn schema_has_type(schema: &Value, ty: &str) -> bool {
    match schema.get("type") {
        Some(Value::String(t)) => t == ty,
        Some(Value::Array(types)) => types.iter().any(|t| t == ty),
        _ => false,
    }
}

/// A generic continuation must be an opaque string, not a timestamp filter.
pub(super) fn opaque_string(schema: &Value) -> bool {
    schema_has_type(schema, "string")
        && !schema
            .get("format")
            .and_then(Value::as_str)
            .is_some_and(|f| matches!(f, "date" | "date-time" | "time"))
}

/// JSON levels of a 2xx response schema that [`pagination`] reads: the root's
/// `properties` (level 1) map property schemas (level 2), whose `type` and
/// `properties` (level 3) it reads, and those child schemas (level 4), whose
/// `type` and `format` it reads. Objects at level 5 and below are never
/// inspected, so they are left unresolved: fully inlining a list response
/// (`data: array of a cross-linked object`) can be enormous. Raise this if
/// `pagination` ever reads deeper; `pagination_reads_only_the_shallow_levels`
/// fails if the two drift apart.
#[cfg(test)]
pub(super) const PAGINATION_LEVELS: usize = 5;

/// Inferred OpenAPI pagination evidence for one operation, or `None`.
///
/// Requires at least one exact [`PAGINATION_CONTROLS`] query parameter and a
/// 2xx response whose ref-resolved schema has a direct array property and a
/// continuation field, at the top level or one object level down
/// (`links/next`). Specific names qualify alone; generic names need a token
/// control or an end flag. Evidence records the controls and, per response,
/// the matched continuation paths (top-level names bare, nested ones as
/// pointer tokens joined by `/`), plus `generic_continuation` and `end_flags`
/// keys only when present.
///
/// Stability: when the 2.0.0 rule (a top-level property whose `type` is the
/// string `"array"` plus one of [`LEGACY_CONTINUATIONS`] at the top level)
/// matches any response, the evidence is exactly the 2.0.0 evidence, built from
/// only the responses that rule matched. The broader rules apply only when it
/// matches none. This is per side: a 2.0.0 fact keeps its `vc2_` ID when the
/// rule matches both sides, or one side while this returns `None` for the
/// other. If the other side has broader-only evidence, it replaces 2.0.0's
/// `null` and the fact's ID changes (pinned by
/// `evidence_2_0_0_on_one_side_with_broader_evidence_on_the_other_changes_the_id`).
pub(super) fn pagination(e: &Endpoint, resolver: &DocResolver) -> Option<Value> {
    pagination_with(e, &|name| resolver.declares(name), &|schema| {
        resolver.resolve_for_pagination(schema)
    })
}

/// [`pagination`] with the 2xx response resolution supplied by the caller,
/// so `pagination_reads_only_the_shallow_levels` can check that full and
/// shallow resolution yield the same evidence.
pub(super) fn pagination_with(
    e: &Endpoint,
    declares: &dyn Fn(&str) -> bool,
    resolve: &dyn Fn(&Schema) -> Value,
) -> Option<Value> {
    let query = || e.parameters.iter().filter(|p| p.parameter_in == "query");
    let mut controls: Vec<Value> = query()
        .filter(|p| PAGINATION_CONTROLS.contains(&p.name.as_str()))
        .map(|p| {
            json!({"name":p.name,"schema":semantic_attributes(&p.schema.as_ref().map(schema_value).unwrap_or_else(||extensions_value(&p.extensions)), declares)})
        })
        .collect();
    controls.sort_by_key(canonical_json);
    if controls.is_empty() {
        return None;
    }
    let resolved: Vec<(&String, Value)> = e
        .responses
        .iter()
        .filter(|(s, _)| s.starts_with('2'))
        .filter_map(|(s, r)| crate::markdown::response_schema(r).map(|schema| (s, resolve(schema))))
        .collect();
    let mut legacy: Vec<Value> = resolved
        .iter()
        .filter_map(|(s, value)| {
            let properties = value.get("properties")?.as_object()?;
            let list = properties
                .values()
                .any(|v| v.get("type").is_some_and(|t| t == "array"));
            let mut continuation: Vec<&String> = properties
                .keys()
                .filter(|key| LEGACY_CONTINUATIONS.contains(&key.as_str()))
                .collect();
            continuation.sort();
            (list && !continuation.is_empty())
                .then(|| json!({"status":s,"continuation":continuation}))
        })
        .collect();
    if !legacy.is_empty() {
        legacy.sort_by_key(canonical_json);
        return Some(json!({"controls":controls,"responses":legacy}));
    }
    let token_control = query().any(|p| TOKEN_CONTROLS.contains(&p.name.as_str()));
    let mut responses: Vec<Value> = resolved
        .iter()
        .filter_map(|(s, value)| {
            let properties = value.get("properties")?.as_object()?;
            let list = properties.values().any(|v| schema_has_type(v, "array"));
            if !list {
                return None;
            }
            // Candidate `(path, key, schema)`: direct properties, then one
            // object level down.
            let mut fields: Vec<(String, String, &Value)> = vec![];
            for (name, schema) in properties {
                fields.push((name.clone(), pagination_key(name), schema));
                if let Some(inner) = schema.get("properties").and_then(Value::as_object) {
                    for (child, schema) in inner {
                        let path = format!("{}/{}", escape(name), escape(child));
                        fields.push((path, pagination_key(child), schema));
                    }
                }
            }
            let select = |accept: &dyn Fn(&str, &Value) -> bool| -> Vec<String> {
                let mut paths: Vec<String> = fields
                    .iter()
                    .filter(|(_, key, schema)| accept(key, schema))
                    .map(|(path, _, _)| path.clone())
                    .collect();
                paths.sort();
                paths
            };
            let end_flags = select(&|key, schema| {
                schema_has_type(schema, "boolean") && END_FLAGS.contains(&key)
            });
            let mut specific = select(&|key, _| SPECIFIC_CONTINUATIONS.contains(&key));
            let corroborated = token_control || !end_flags.is_empty();
            let generic = select(&|key, schema| {
                corroborated && opaque_string(schema) && GENERIC_CONTINUATIONS.contains(&key)
            });
            if specific.is_empty() && generic.is_empty() {
                return None;
            }
            specific.extend(generic.iter().cloned());
            specific.sort();
            let mut evidence = json!({"status":s,"continuation":specific});
            if !generic.is_empty() {
                evidence["generic_continuation"] = json!(generic);
            }
            if !end_flags.is_empty() {
                evidence["end_flags"] = json!(end_flags);
            }
            Some(evidence)
        })
        .collect();
    responses.sort_by_key(canonical_json);
    (!responses.is_empty()).then(|| json!({"controls":controls,"responses":responses}))
}

/// `(confidence, evidence_rule)` for one side's evidence. A generic
/// continuation needs one corroboration to be inferred at all; an end-of-results
/// flag beyond that minimum raises confidence to `corroborated`. Never
/// `declared`: OpenAPI has no pagination declaration.
pub(super) fn pagination_strength(evidence: &Value) -> (&'static str, String) {
    let responses = evidence["responses"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    // The strongest response: specific names beat generic-only ones.
    let specific = responses.iter().any(|r| {
        r["continuation"].as_array().map_or(0, Vec::len)
            > r["generic_continuation"].as_array().map_or(0, Vec::len)
    });
    let end_flag = responses.iter().any(|r| r.get("end_flags").is_some());
    let token = evidence["controls"].as_array().is_some_and(|controls| {
        controls.iter().any(|c| {
            c["name"]
                .as_str()
                .is_some_and(|n| TOKEN_CONTROLS.contains(&n))
        })
    });
    let mut rule = String::from("list+request_controls+");
    rule.push_str(if specific {
        "continuation"
    } else {
        "generic_continuation"
    });
    if !specific && token {
        rule.push_str("+token_control");
    }
    if end_flag {
        rule.push_str("+end_flag");
    }
    let corroborated = end_flag && (specific || token);
    (
        if corroborated {
            "corroborated"
        } else {
            "inferred"
        },
        rule,
    )
}
