//! Diagnostics for the exact operation selectors: `--operation` and
//! `--operation-id`, and the method-filter exceptions `--include-operation` and
//! `--include-operation-id`. The selection itself is applied in the views (see
//! [`OperationSelector::matches`]); this module reports selectors
//! that matched nothing in the spec (an error) and selectors whose operations
//! another filter removed (a warning).

use crate::markdown::removing_filters;
use crate::models::{ApiDocumentation, DocConfig, Endpoint, OperationSelector};

/// Validate exact operation and schema selections before creating any output.
/// Schema depth must be at most 24, and without schema selectors requires
/// full detail with schemas enabled. Unmatched selections return an error.
pub fn validate(doc: &ApiDocumentation, config: &DocConfig) -> anyhow::Result<()> {
    let messages: Vec<String> = selectors(config)
        .filter_map(|(flags, selector)| unmatched(doc, selector, flags))
        .collect();
    if !messages.is_empty() {
        anyhow::bail!(messages.join("\n"));
    }
    crate::markdown::schema_selection::validate(doc, config)
}

/// The spellings of one pair of exact-operation flags.
#[derive(Clone, Copy)]
struct Flags {
    operation: &'static str,
    id: &'static str,
}

const SELECT: Flags = Flags {
    operation: "--operation",
    id: "--operation-id",
};
const INCLUDE: Flags = Flags {
    operation: "--include-operation",
    id: "--include-operation-id",
};

/// Every exact-operation selector `config` carries, with its flags.
fn selectors(config: &DocConfig) -> impl Iterator<Item = (Flags, &OperationSelector)> {
    [
        (SELECT, &config.operation_selector),
        (INCLUDE, &config.method_exceptions),
    ]
    .into_iter()
    .filter_map(|(flags, selector)| Some((flags, selector.as_ref()?)))
}

/// Each selector value as the flag the user typed, with the endpoints of `doc`
/// it matches.
fn matches<'a>(
    doc: &'a ApiDocumentation,
    flags: Flags,
    selector: &'a OperationSelector,
) -> impl Iterator<Item = (String, Vec<&'a Endpoint>)> {
    let operations = selector.operations.iter().map(move |op| {
        let matched = doc.endpoints.iter().filter(|e| op.matches(e)).collect();
        (format!("{} {:?}", flags.operation, op.to_string()), matched)
    });
    let ids = selector.operation_ids.iter().map(move |id| {
        let matched = doc
            .endpoints
            .iter()
            .filter(|e| e.operation_id.as_ref() == Some(id))
            .collect();
        (format!("{} {id:?}", flags.id), matched)
    });
    operations.chain(ids)
}

/// Rejects a selected operation or schema that `exclusions` is about to remove
/// from `doc`, naming the cause: once they are applied it would only look like
/// a typo.
#[cfg(feature = "cli")]
pub(crate) fn validate_exclusions(
    doc: &ApiDocumentation,
    config: &DocConfig,
    exclusions: &[crate::diff::ExtensionFilter],
) -> anyhow::Result<()> {
    let excluded = |endpoint: &&Endpoint| exclusions.iter().any(|filter| filter.matches(endpoint));
    let mut lines: Vec<String> = selectors(config)
        .flat_map(|(flags, selector)| matches(doc, flags, selector))
        .filter(|(_, matched)| !matched.is_empty() && matched.iter().all(excluded))
        .map(|(label, _)| format!("{label} names an operation removed by --exclude-extension"))
        .collect();

    let names = config
        .schema_names
        .iter()
        .map(|name| ("--schema", name, name.as_str()));
    let fields = config
        .schema_fields
        .iter()
        .filter_map(|selector| Some(("--schema-field", selector, selector.split_once('#')?.0)));
    let selected: Vec<_> = names
        .chain(fields)
        .filter(|(_, _, name)| doc.schemas.contains_key(*name))
        .collect();
    if !selected.is_empty() {
        let kept = crate::diff::exclude_extensions(doc, exclusions);
        lines.extend(
            selected
                .into_iter()
                .filter(|(_, _, name)| !kept.schemas.contains_key(*name))
                .map(|(flag, value, _)| {
                    format!(
                        "{flag} {value:?} names a schema used only by operations removed by --exclude-extension"
                    )
                }),
        );
    }
    anyhow::ensure!(lines.is_empty(), lines.join("\n"));
    Ok(())
}

/// The error message for every selector value that matches no endpoint in the
/// whole spec, before any other filter is applied, or `None` when all of them
/// match. Values are listed per flag in the order given; `--operation` values
/// carry a "did you mean" suggestion when a close enough endpoint exists.
pub fn unmatched_selectors(doc: &ApiDocumentation, selector: &OperationSelector) -> Option<String> {
    unmatched(doc, selector, SELECT)
}

fn unmatched(doc: &ApiDocumentation, selector: &OperationSelector, flags: Flags) -> Option<String> {
    let mut lines = Vec::new();

    let unmatched_ops: Vec<String> = selector
        .operations
        .iter()
        .filter(|op| !doc.endpoints.iter().any(|e| op.matches(e)))
        .map(|op| {
            let wanted = op.to_string();
            let candidates = doc
                .endpoints
                .iter()
                .map(|e| format!("{} {}", e.method, e.path));
            match suggest(&wanted, candidates) {
                Some(hint) => format!("{wanted:?} (did you mean {hint:?}?)"),
                None => format!("{wanted:?}"),
            }
        })
        .collect();
    if !unmatched_ops.is_empty() {
        lines.push(format!(
            "{} matched no endpoint: {}",
            flags.operation,
            unmatched_ops.join(", ")
        ));
    }

    let unmatched_ids: Vec<String> = selector
        .operation_ids
        .iter()
        .filter(|id| {
            !doc.endpoints
                .iter()
                .any(|e| e.operation_id.as_ref() == Some(*id))
        })
        .map(|id| {
            let candidates = doc.endpoints.iter().filter_map(|e| e.operation_id.clone());
            match suggest(id, candidates) {
                Some(hint) => format!("{id:?} (did you mean {hint:?}?)"),
                None => format!("{id:?}"),
            }
        })
        .collect();
    if !unmatched_ids.is_empty() {
        lines.push(format!(
            "{} matched no endpoint: {}",
            flags.id,
            unmatched_ids.join(", ")
        ));
    }

    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// One stderr warning per selector value that matched endpoints in the spec
/// but none that survive the other filters, naming the filters that removed
/// them. Values that matched nothing at all are the error case
/// ([`unmatched_selectors`]) and are skipped here.
pub fn filtered_out_warnings(doc: &ApiDocumentation, config: &DocConfig) -> Vec<String> {
    selectors(config)
        .flat_map(|(flags, selector)| matches(doc, flags, selector))
        .filter_map(|(label, matched)| {
            if matched.is_empty() {
                return None;
            }
            let mut removed_by: Vec<&str> = Vec::new();
            for endpoint in &matched {
                let filters = removing_filters(endpoint, config);
                if filters.is_empty() {
                    // At least one matched endpoint is rendered.
                    return None;
                }
                for filter in filters {
                    if !removed_by.contains(&filter) {
                        removed_by.push(filter);
                    }
                }
            }
            Some(format!(
                "vimanam: {label} matched an operation removed by {}; nothing is rendered for it.",
                removed_by.join(", ")
            ))
        })
        .collect()
}

/// The candidate closest to `wanted` by edit distance, when it is close enough
/// to be a plausible typo (at most a third of `wanted`'s length, minimum 2).
/// Ties go to the first candidate in spec order, so the hint is deterministic.
fn suggest(wanted: &str, candidates: impl Iterator<Item = String>) -> Option<String> {
    let limit = (wanted.chars().count() / 3).max(2);
    let mut best: Option<(usize, String)> = None;
    for candidate in candidates {
        let distance = levenshtein(wanted, &candidate);
        if distance <= limit && best.as_ref().is_none_or(|(d, _)| distance < *d) {
            best = Some((distance, candidate));
        }
    }
    best.map(|(_, candidate)| candidate)
}

/// Edit distance between two strings, counted in chars.
fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if ca == *cb {
                diagonal
            } else {
                1 + diagonal.min(above).min(row[j])
            };
            diagonal = above;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levenshtein_counts_edits() {
        assert_eq!(levenshtein("", ""), 0);
        assert_eq!(levenshtein("GET /user", "GET /users"), 1);
        assert_eq!(levenshtein("kitten", "sitting"), 3);
        assert_eq!(levenshtein("abc", ""), 3);
    }

    #[test]
    fn suggest_prefers_closest_then_spec_order() {
        let candidates = || {
            ["GET /users", "GET /usurs", "DELETE /users/{id}"]
                .into_iter()
                .map(String::from)
        };
        // Both first candidates are one edit away; the first in order wins.
        assert_eq!(
            suggest("GET /user", candidates()).as_deref(),
            Some("GET /users")
        );
        assert_eq!(suggest("POST /completely/else", candidates()), None);
    }
}
