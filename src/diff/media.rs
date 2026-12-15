//! Media-type matching and the per-media comparison steps.

use crate::models::{Endpoint, Parameter, Schema};

use super::operations::is_body;

/// The key a media type is matched by (RefDiff.lean's `mediaKey`): RFC 9110
/// §8.3.1 makes the type, the subtype and parameter names case-insensitive
/// and allows optional whitespace around `;`, so the `type/subtype` is
/// trimmed and ASCII lower-cased, and each `;`-separated parameter is trimmed
/// with its name (before the first `=`) lower-cased. Parameter values
/// (`charset=UTF-8`), wildcards (`*/*`, `application/*`) and which
/// parameters there are stay as written, so changing one is a removal plus
/// an addition. A `;` inside a quoted value is not special.
pub(crate) fn media_key(media_type: &str) -> String {
    fn trim(s: &str) -> &str {
        s.trim_matches([' ', '\t'])
    }
    let mut parts = media_type.split(';');
    let mut out = trim(parts.next().unwrap_or("")).to_ascii_lowercase();
    for part in parts {
        out.push(';');
        match trim(part).split_once('=') {
            Some((name, value)) => {
                out.push_str(&name.to_ascii_lowercase());
                out.push('=');
                out.push_str(value);
            }
            None => out.push_str(&trim(part).to_ascii_lowercase()),
        }
    }
    out
}

/// Whether two entries name the same media type (both none, or the same
/// [`media_key`]).
pub(super) fn same_media(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a == b || media_key(a) == media_key(b),
        _ => false,
    }
}

/// `entries` with the first entry per media type ([`same_media`]) only.
pub(super) fn dedup_media<'k, T>(
    entries: impl IntoIterator<Item = (Option<&'k str>, T)>,
) -> Vec<(Option<&'k str>, T)> {
    let mut out: Vec<(Option<&'k str>, T)> = Vec::new();
    for (key, value) in entries {
        if !out.iter().any(|(seen, _)| same_media(*seen, key)) {
            out.push((key, value));
        }
    }
    out
}

/// The body parameters of an endpoint with their media types (the parser's
/// synthetic OpenAPI 3 body parameters carry one each; a declared `in: body`
/// parameter has none), one per media type, the first winning.
pub(super) fn body_entries(endpoint: &Endpoint) -> Vec<(Option<&str>, &Parameter)> {
    dedup_media(
        endpoint
            .parameters
            .iter()
            .filter(|p| is_body(p))
            .map(|parameter| (parameter.media_type.as_deref(), parameter)),
    )
}

/// A response's media types with their schemas: its own `schema` (Swagger
/// 2, no media type), else every `content` entry in spec order, one per
/// media type, the first winning.
pub(super) fn response_entries(
    response: &crate::models::Response,
) -> Vec<(Option<&str>, Option<&Schema>)> {
    if let Some(schema) = &response.schema {
        return vec![(None, Some(schema))];
    }
    dedup_media(
        response
            .content
            .iter()
            .flatten()
            .map(|(key, media)| (Some(key.as_str()), media.schema.as_ref())),
    )
}

/// Whether the two sides of a body or response are compared media type by
/// media type (see the module docs, "Media types"; RefDiff.lean's
/// `perMedia`): not when a side names no media type, has none, or both have
/// exactly the same single one.
pub(super) fn per_media<T>(old: &[(Option<&str>, T)], new: &[(Option<&str>, T)]) -> bool {
    let unkeyed = old.iter().chain(new).any(|(key, _)| key.is_none());
    let same_single = old.len() == 1 && new.len() == 1 && same_media(old[0].0, new[0].0);
    !unkeyed && !old.is_empty() && !new.is_empty() && !same_single
}

/// One step of a per-media comparison, in report order: a media type both
/// sides declare (old order, named as the old side writes it), one only the
/// old side declares (in its place), then those only the new side declares
/// (new order). Media types match by [`media_key`].
pub(super) enum MediaStep<'s, 'k, T> {
    Both(&'k str, &'s T, &'s T),
    Removed(&'k str),
    Added(&'k str),
}

pub(super) fn media_steps<'s, 'k, T>(
    old: &'s [(Option<&'k str>, T)],
    new: &'s [(Option<&'k str>, T)],
) -> Vec<MediaStep<'s, 'k, T>> {
    let mut steps = Vec::new();
    for (key, old_value) in old {
        let Some(key) = key else { continue };
        match new.iter().find(|(other, _)| same_media(*other, Some(key))) {
            Some((_, new_value)) => steps.push(MediaStep::Both(key, old_value, new_value)),
            None => steps.push(MediaStep::Removed(key)),
        }
    }
    for (key, _) in new {
        let Some(key) = key else { continue };
        if !old.iter().any(|(other, _)| same_media(*other, Some(key))) {
            steps.push(MediaStep::Added(key));
        }
    }
    steps
}

/// The media types both sides declare, in old order with both values, or
/// `None` when the two sides are not compared per media type.
#[cfg(feature = "openapi")]
pub(super) fn shared_media<'k, T: Copy>(
    old: &[(Option<&'k str>, T)],
    new: &[(Option<&'k str>, T)],
) -> Option<Vec<(&'k str, T, T)>> {
    if !per_media(old, new) {
        return None;
    }
    Some(
        media_steps(old, new)
            .into_iter()
            .filter_map(|step| match step {
                MediaStep::Both(key, a, b) => Some((key, *a, *b)),
                _ => None,
            })
            .collect(),
    )
}

/// The body parameters a per-media comparison pairs, by media type in old
/// order, or `None` when the two bodies are compared by their first ones
/// (see the module docs, "Media types").
#[cfg(feature = "openapi")]
pub(crate) fn media_body_pairs<'a>(
    old: &'a Endpoint,
    new: &'a Endpoint,
) -> Option<Vec<(&'a str, &'a Parameter, &'a Parameter)>> {
    shared_media(&body_entries(old), &body_entries(new))
}

/// One media type's schemas on both sides (`None` when it has none).
#[cfg(feature = "openapi")]
pub(crate) type MediaSchemas<'a> = (&'a str, Option<&'a Schema>, Option<&'a Schema>);

/// The response schemas a per-media comparison pairs, by media type in old
/// order, or `None` when the response is compared by its first schemas.
#[cfg(feature = "openapi")]
pub(crate) fn media_response_pairs<'a>(
    old: &'a crate::models::Response,
    new: &'a crate::models::Response,
) -> Option<Vec<MediaSchemas<'a>>> {
    shared_media(&response_entries(old), &response_entries(new))
}
