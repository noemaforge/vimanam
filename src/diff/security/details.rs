//! What a JSON record says of a security change. Everything its verdict depends
//! on is in the details, so that one ID never stands for two verdicts, and they
//! are short, because a document-level change has one record per operation.

use std::borrow::Cow;

use serde_json::{Map, Value, json};

use super::{Group, Reading, Rename};
use crate::diff::json::{canonical_json, sha256_hex};

/// Longest text that a record repeats in full, in characters.
const MAX_TEXT: usize = 200;

/// Most bytes of JSON that a record repeats of either requirement, or of the
/// other fields of one scheme.
pub(super) const MAX_REQUIREMENT_JSON: usize = 512;

/// Most bytes of JSON that a record repeats of the schemes.
const MAX_SCHEMES_JSON: usize = 1_024;

#[cfg(test)]
std::thread_local! {
    /// Steps taken by the comparison and the reports, see [`work`].
    pub(super) static WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts steps of a loop over a requirement, so that a test can tell work that
/// grows with the documents from work that grows with their product.
pub(super) fn work(steps: usize) {
    #[cfg(test)]
    WORK.set(WORK.get() + steps);
    #[cfg(not(test))]
    let _ = steps;
}

/// `text`, or its start, length and SHA-256 when it is long. No two texts share
/// a form: a shortened one is longer than any text that is kept.
pub(super) fn bounded(text: &str) -> Cow<'_, str> {
    match text.char_indices().nth(MAX_TEXT) {
        None => Cow::Borrowed(text),
        Some((end, _)) => Cow::Owned(format!(
            "{}… ({} characters, sha256 {})",
            &text[..end],
            text.chars().count(),
            sha256_hex(text.as_bytes())
        )),
    }
}

/// `value`, a text [`bounded`] and a list or object as its [`bounded`] JSON.
pub(super) fn bounded_value(value: &Value) -> Value {
    match value {
        Value::String(text) => bounded(text).into(),
        Value::Array(_) | Value::Object(_) => bounded(&canonical_json(value)).into(),
        other => other.clone(),
    }
}

/// The SHA-256 of the canonical JSON of `value`.
pub(super) fn digest(value: &Value) -> String {
    sha256_hex(canonical_json(value).as_bytes())
}

/// A list or object, or its length and SHA-256 when it is long.
pub(super) fn limited(value: Value, max: usize) -> Value {
    let text = canonical_json(&value);
    if text.len() <= max {
        return value;
    }
    let count = value.as_array().map(Vec::len);
    let count = count.or_else(|| value.as_object().map(Map::len));
    json!({"count": count, "sha256": sha256_hex(text.as_bytes())})
}

/// The `schemes` of the details: every scheme that either requirement uses, by
/// name, with its definition in the documents whose requirement uses it and
/// what is known of a rename. `renamed` and `groups` are the renames and the
/// possible ones between the two, as in [`super::Notes`]; `shared` counts the
/// names that both use.
pub(super) fn schemes(
    old: &Reading<'_>,
    new: &Reading<'_>,
    shared: usize,
    renamed: &[(usize, usize)],
    groups: &[(usize, &Group)],
) -> Value {
    /// Bytes of an entry that has neither a name nor a definition, at least:
    /// `{"name":"","after":}`.
    const EMPTY: usize = 20;
    // No more bytes than the entries have. Most requirements that are too long
    // show it here, before anything is built.
    let mut size = (old.uses.len() + new.uses.len() - shared) * EMPTY;
    if size > MAX_SCHEMES_JSON {
        return hashed(old, new, shared, renamed, groups);
    }
    let mut entries = Vec::new();
    let (mut at, mut to) = (0, 0);
    while at < old.uses.len() || to < new.uses.len() {
        work(1);
        let names = [(old, at), (new, to)]
            .map(|(side, index)| (index < side.uses.len()).then(|| side.requirement.name(index)));
        let first = names.iter().flatten().min().expect("a name is left");
        let before = (names[0] == Some(first)).then_some(at);
        let after = (names[1] == Some(first)).then_some(to);
        let mut entry = Map::new();
        let name = match (before, after) {
            (Some(at), _) => &old.requirement.json_names[at],
            (_, Some(to)) => &new.requirement.json_names[to],
            (None, None) => unreachable!("the name is one of them"),
        };
        size += name.len();
        entry.insert("name".into(), name.as_str().into());
        let definitions = [("before", old, before), ("after", new, after)];
        for (key, side, index) in definitions {
            if let Some(index) = index {
                let scheme = side.uses[index].scheme;
                size += scheme.json_size;
                if size > MAX_SCHEMES_JSON {
                    return hashed(old, new, shared, renamed, groups);
                }
                entry.insert(key.into(), scheme.json.clone());
            }
        }
        if let Some(Rename::To(from)) = after.and_then(|to| new.uses[to].rename)
            && let Some(from) = old.requirement.find(from)
        {
            entry.insert(
                "renamed_from".into(),
                old.requirement.json_names[from].as_str().into(),
            );
        }
        let not_understood: Vec<&str> = definitions
            .iter()
            .filter(|(_, side, index)| index.is_some_and(|at| side.uses[at].scheme.not_understood))
            .map(|(key, ..)| *key)
            .collect();
        if !not_understood.is_empty() {
            entry.insert("not_understood".into(), json!(not_understood));
        }
        for (side, (_, reading, index)) in definitions.into_iter().enumerate() {
            let Some(Rename::Unclear(number)) = index.and_then(|at| reading.uses[at].rename) else {
                continue;
            };
            let Some((_, group)) = groups.iter().find(|(group, _)| *group == number) else {
                continue;
            };
            entry.insert("perhaps_renamed".into(), true.into());
            if group.in_use[side] {
                entry.insert("used_by_both".into(), true.into());
            }
            if let Some(other) = &group.other_fields {
                entry.insert("other_fields".into(), other.json[side].clone());
            }
        }
        entries.push(Value::Object(entry));
        at += usize::from(before.is_some());
        to += usize::from(after.is_some());
    }
    let entries = Value::Array(entries);
    if canonical_json(&entries).len() <= MAX_SCHEMES_JSON {
        entries
    } else {
        hashed(old, new, shared, renamed, groups)
    }
}

/// The number of schemes, and a SHA-256 of all that [`schemes`] says of them.
/// The part that only depends on one side is hashed once for it.
fn hashed(
    old: &Reading<'_>,
    new: &Reading<'_>,
    shared: usize,
    renamed: &[(usize, usize)],
    groups: &[(usize, &Group)],
) -> Value {
    work(renamed.len() + groups.len());
    let name = |side: &Reading<'_>, index: usize| side.requirement.json_names[index].clone();
    let renamed: Vec<Value> = renamed
        .iter()
        .map(|&(from, to)| json!([name(old, from), name(new, to)]))
        .collect();
    let groups: Vec<Value> = groups
        .iter()
        .map(|(number, group)| {
            let other = group.other_fields.as_ref();
            json!([
                name(old, old.groups[number][0]),
                name(new, new.groups[number][0]),
                group.in_use,
                other.map(|other| &other.json)
            ])
        })
        .collect();
    let all = json!({
        "before": old.digest(),
        "after": new.digest(),
        "renamed": renamed,
        "perhaps_renamed": groups,
    });
    json!({
        "count": old.uses.len() + new.uses.len() - shared,
        "sha256": digest(&all),
    })
}
