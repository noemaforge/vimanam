//! Schemes behind a `$ref` that cannot be followed.

use std::sync::Arc;

use crate::diff::unparsed::code_span;
use crate::models::{UnresolvedReason, UnresolvedReference};
use crate::utils::cut;

/// Longest reference shown, in characters.
const MAX_REFERENCE: usize = 200;

/// A security scheme that a compared requirement uses, but whose definition is
/// behind a `$ref` that cannot be followed. Only the reference is compared, so
/// the report names it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct UnresolvedSecurityScheme {
    /// Whether the scheme is in the old spec (else the new one).
    pub old: bool,
    /// Its JSON pointer there.
    pub pointer: String,
    /// The reference that leads no further, which may be behind others.
    pub reference: Arc<UnresolvedReference>,
}

impl std::fmt::Display for UnresolvedSecurityScheme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} in the {} spec leads to {}, which {}; what it asks of a caller was not compared",
            code_span(&self.pointer),
            if self.old { "old" } else { "new" },
            code_span(&cut(&self.reference.reference, MAX_REFERENCE)),
            match self.reference.reason {
                UnresolvedReason::OtherDocument => "is in another document",
                UnresolvedReason::Missing => "does not exist",
                UnresolvedReason::Circular => "leads back to itself",
                UnresolvedReason::NotAScheme => "is not a security scheme",
                UnresolvedReason::TooLarge => "is too large for a security scheme",
            },
        )
    }
}
