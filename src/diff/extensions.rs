//! Operation-level vendor-extension filtering (`diff --exclude-extension`).

use std::collections::HashMap;

use anyhow::{Context, Result};
use indexmap::IndexSet;
use serde_json::Value;

use crate::models::{ApiDocumentation, Endpoint, Service};

/// An operation-level vendor-extension filter (`KEY=VALUE`), used to exclude
/// matching OpenAPI operations before comparing specs (`diff --exclude-extension`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionFilter {
    /// Extension key (for example `"x-internal"`).
    pub key: String,
    /// Extension value to match.
    pub value: Value,
}

impl ExtensionFilter {
    /// Creates an extension filter matching `key` equal to `value`.
    pub fn new(key: impl Into<String>, value: Value) -> Self {
        Self {
            key: key.into(),
            value,
        }
    }

    /// Parses a `KEY=VALUE` argument. Rejects a missing `=` or invalid `x-*`
    /// vendor-extension key; parses `VALUE` as a JSON scalar (`true`, `false`,
    /// `null`, number, or quoted string), falling back to a plain JSON string
    /// when `VALUE` is not valid scalar JSON.
    pub fn parse(raw: &str) -> Result<Self> {
        let Some((key, raw_value)) = raw.split_once('=') else {
            anyhow::bail!(
                "Invalid --exclude-extension '{raw}': expected KEY=VALUE (for example x-internal=true)"
            );
        };
        crate::contract::validate_extension_name(key)
            .with_context(|| format!("Invalid --exclude-extension '{raw}'"))?;
        let value = match serde_json::from_str::<Value>(raw_value) {
            Ok(v @ (Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_))) => v,
            _ => Value::String(raw_value.to_owned()),
        };
        Ok(Self {
            key: key.to_owned(),
            value,
        })
    }

    /// Whether `endpoint` declares [`Self::key`] with a value equal to [`Self::value`].
    pub fn matches(&self, endpoint: &Endpoint) -> bool {
        endpoint.extensions.get(&self.key) == Some(&self.value)
    }
}

impl std::str::FromStr for ExtensionFilter {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        Self::parse(s)
    }
}

/// Returns `doc` with any operation matching `exclude` removed, rebuilding
/// `services` in post-filter declaration and first-appearance order (matching
/// `parser::extract_services` without the excluded operations) and recomputing
/// the default service of surviving untagged operations. Borrows `doc` without
/// cloning when `exclude` is empty.
pub fn exclude_extensions<'a>(
    doc: &'a ApiDocumentation,
    exclude: &[ExtensionFilter],
) -> std::borrow::Cow<'a, ApiDocumentation> {
    if exclude.is_empty() {
        return std::borrow::Cow::Borrowed(doc);
    }
    let mut filtered = doc.clone();
    filtered
        .endpoints
        .retain(|endpoint| !exclude.iter().any(|filter| filter.matches(endpoint)));

    let mut descriptions: HashMap<&str, &Option<String>> = HashMap::new();
    for service in &doc.services {
        descriptions
            .entry(service.name.as_str())
            .or_insert(&service.description);
    }

    let mut new_services = Vec::new();
    let mut seen: IndexSet<String> = IndexSet::new();

    for service in &doc.services {
        if doc.declared_services.contains(&service.name) && seen.insert(service.name.clone()) {
            new_services.push(service.clone());
        }
    }

    for endpoint in &filtered.endpoints {
        if endpoint.untagged {
            continue;
        }
        for tag in &endpoint.services {
            if seen.insert(tag.clone()) {
                new_services.push(Service {
                    name: tag.clone(),
                    description: descriptions
                        .get(tag.as_str())
                        .and_then(|desc| (*desc).clone()),
                });
            }
        }
    }

    if new_services.is_empty() {
        new_services.push(Service {
            name: "API".to_string(),
            description: None,
        });
    }

    filtered.services = new_services;

    let default_service = filtered.services[0].name.clone();
    for endpoint in &mut filtered.endpoints {
        if endpoint.untagged {
            endpoint.services = vec![default_service.clone()];
        }
    }

    std::borrow::Cow::Owned(filtered)
}
