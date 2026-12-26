//! `definitions` entries that do not deserialise as a schema (#188).

use crate::models::ApiDocumentation;

/// A `definitions` entry of one spec that does not deserialise as a schema
/// (#188). `diff` compares it as written, like any other component, so a
/// change inside it is still reported and rated.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct UnparsedDefinition {
    /// Whether the entry is in the old spec (else the new one).
    pub old: bool,
    /// The entry's name under `definitions`.
    pub name: String,
    /// Why it does not deserialise.
    pub error: String,
}

impl UnparsedDefinition {
    /// The entry's JSON pointer in its spec (`/definitions/<name>`, the name
    /// encoded).
    pub fn pointer(&self) -> String {
        super::value::pointer_of(&["definitions".to_string(), self.name.clone()])
    }
}

/// `text` as a Markdown code span on one line: control characters escaped
/// (`\n`, `\u{..}`) and fenced with more backticks than any run inside it.
pub(super) fn code_span(text: &str) -> String {
    let text: String = text
        .chars()
        .map(|c| {
            if c.is_control() {
                c.escape_default().collect()
            } else {
                c.to_string()
            }
        })
        .collect();
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat(longest + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// Single-input wording for a standalone surface warning (no old/new side).
#[cfg_attr(not(feature = "cli"), allow(dead_code))]
pub(crate) fn input_warning_message(name: &str, error: &str) -> String {
    let error: String = error
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let pointer = super::value::pointer_of(&["definitions".to_string(), name.to_string()]);
    format!(
        "{} in the input spec is not a valid schema ({error}); it was kept as written and is not included as a contract type",
        code_span(&pointer)
    )
}

impl std::fmt::Display for UnparsedDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let error: String = self
            .error
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        write!(
            f,
            "{} in the {} spec is not a valid schema ({error}); it was compared as written",
            code_span(&self.pointer()),
            if self.old { "old" } else { "new" },
        )
    }
}

/// The `definitions` entries of `old` then `new` that do not deserialise as
/// a schema.
pub(super) fn unparsed_definitions(
    old: &ApiDocumentation,
    new: &ApiDocumentation,
) -> Vec<UnparsedDefinition> {
    [(true, old), (false, new)]
        .into_iter()
        .flat_map(|(is_old, doc)| {
            doc.unparsed_schemas
                .iter()
                .map(move |(name, entry)| UnparsedDefinition {
                    old: is_old,
                    name: name.clone(),
                    error: entry.error.clone(),
                })
        })
        .collect()
}
