//! Opt-in deprecation overlay on already classified neutral facts.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;

use crate::contract::{
    Change, ChangeKind, Contract, Entity, EntityKind, Format, NativeLocation, Severity,
};
use crate::models::{ApiDocumentation, OpenApiSpec, Parameter};

#[derive(Clone, Copy, Debug)]
pub(super) struct CalendarDate(u32);

impl CalendarDate {
    pub(super) fn parse(text: &str) -> Result<Self, &'static str> {
        const INVALID: &str = "expected a Gregorian calendar date in YYYY-MM-DD form";
        let bytes = text.as_bytes();
        if bytes.len() != 10
            || bytes[4] != b'-'
            || bytes[7] != b'-'
            || ![&bytes[..4], &bytes[5..7], &bytes[8..]]
                .into_iter()
                .flatten()
                .all(u8::is_ascii_digit)
        {
            return Err(INVALID);
        }
        let year = text[..4].parse::<u32>().map_err(|_| INVALID)?;
        let month = text[5..7].parse::<usize>().map_err(|_| INVALID)?;
        let day = text[8..].parse::<u32>().map_err(|_| INVALID)?;
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let months = [
            31,
            28 + u32::from(leap),
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ];
        if year == 0 || !(1..=12).contains(&month) || day == 0 || day > months[month - 1] {
            return Err(INVALID);
        }
        let y = year - 1;
        Ok(Self(
            365 * y + y / 4 - y / 100 + y / 400 + months[..month - 1].iter().sum::<u32>() + day,
        ))
    }

    pub(super) fn ordinal(self) -> u32 {
        self.0
    }

    pub(super) fn from_ordinal(ordinal: u32) -> Self {
        Self(ordinal)
    }

    /// Formats the ordinal back to `YYYY-MM-DD` for diagnostics.
    pub(super) fn format(self) -> String {
        let z = i64::from(self.0) - 719_163 + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
        let mut year = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = mp + if mp < 10 { 3 } else { -9 };
        if month <= 2 {
            year += 1;
        }
        format!("{year:04}-{month:02}-{day:02}")
    }
}

#[derive(Clone, Copy)]
pub(super) struct Notice {
    pub days: NonZeroU32,
    pub old_date: Option<CalendarDate>,
    pub evaluation_date: Option<CalendarDate>,
}

impl Notice {
    pub(super) fn mature(self) -> bool {
        self.evaluation_date
            .zip(self.old_date)
            .is_some_and(|(evaluation, old)| {
                evaluation
                    .0
                    .checked_sub(old.0)
                    .is_some_and(|days| days >= self.days.get())
            })
    }

    /// Native GraphQL/protobuf surfaces retain exact annotations on entities.
    pub(super) fn apply_native(self, changes: &mut [Change], old: &Contract, new: &Contract) {
        if !self.mature() {
            return;
        }
        let old_entities: HashMap<_, _> = old.entities.iter().map(|e| (e.id.as_str(), e)).collect();
        let new_entities: HashMap<_, _> = new.entities.iter().map(|e| (e.id.as_str(), e)).collect();
        let mut new_children = HashMap::<_, Vec<_>>::new();
        for e in &new.entities {
            if let Some(parent) = e.parent.as_deref() {
                new_children.entry(parent).or_default().push(e);
            }
        }
        let graphql_coordinates: HashSet<_> = new
            .entities
            .iter()
            .filter_map(|e| match &e.native {
                NativeLocation::Graphql { coordinate } => Some(coordinate.as_str()),
                _ => None,
            })
            .collect();
        for change in changes {
            let Some(old_entity) = old_entities.get(change.subject.as_str()).copied() else {
                continue;
            };
            if new_entities.contains_key(change.subject.as_str()) {
                continue;
            }
            let supported = match old.format {
                Format::Graphql => graphql_removal(change, &graphql_coordinates),
                Format::Protobuf => {
                    protobuf_removal(change, old_entity, &new_entities, &new_children)
                }
                Format::Openapi => false,
            };
            if should_review(
                change,
                supported,
                old_entity.attributes["deprecated"].as_bool() == Some(true),
            ) {
                change.severity = Severity::Review;
            }
        }
    }
}

fn should_review(change: &Change, supported: bool, old_deprecated: bool) -> bool {
    supported && old_deprecated && change.severity == Severity::Breaking
}

fn graphql_removal(change: &Change, new_coordinates: &HashSet<&str>) -> bool {
    let NativeLocation::Graphql { coordinate } = &change.native else {
        return false;
    };
    !new_coordinates.contains(coordinate.as_str())
        && matches!(
            (change.kind, change.native_kind.as_str()),
            (
                ChangeKind::OperationRemoved | ChangeKind::FieldRemoved,
                "FIELD_REMOVED"
            ) | (ChangeKind::ArgumentRemoved, "ARG_REMOVED")
                | (ChangeKind::FieldRemoved, "INPUT_FIELD_REMOVED")
                | (ChangeKind::EnumValueRemoved, "ENUM_VALUE_REMOVED")
        )
}

#[derive(Default)]
struct NumberedRemoval {
    parent_survives: bool,
    number_reserved: bool,
    number_vacant: bool,
    name_survives: bool,
    required: bool,
}

impl NumberedRemoval {
    fn eligible(&self) -> bool {
        self.parent_survives
            && self.number_reserved
            && self.number_vacant
            && !self.name_survives
            && !self.required
    }
}

fn protobuf_source_only(supported: bool, impacts: &[String]) -> bool {
    supported && !impacts.iter().any(|impact| impact == "wire")
}

fn protobuf_removal(
    change: &Change,
    old: &Entity,
    new_entities: &HashMap<&str, &Entity>,
    new_children: &HashMap<&str, Vec<&Entity>>,
) -> bool {
    let supported = match (change.kind, change.native_kind.as_str()) {
        (ChangeKind::OperationRemoved, "RPC_NO_DELETE") => true,
        (ChangeKind::FieldRemoved, "FIELD_NO_DELETE")
        | (ChangeKind::EnumValueRemoved, "ENUM_VALUE_NO_DELETE") => {
            let NativeLocation::Protobuf {
                number: Some(number),
                ..
            } = old.native
            else {
                return false;
            };
            let parent = old.parent.as_deref();
            let owner = parent.and_then(|p| new_entities.get(p));
            let siblings = parent
                .and_then(|p| new_children.get(p))
                .map_or(&[][..], Vec::as_slice);
            let number = i64::from(number);
            NumberedRemoval {
                parent_survives: owner.is_some(),
                number_reserved: owner
                    .is_some_and(|e| crate::contract::protobuf::number_reserved(e, number)),
                number_vacant: !siblings.iter().any(|e| {
                    e.kind == old.kind
                        && matches!(e.native, NativeLocation::Protobuf {
                        number: Some(n), ..
                    } if i64::from(n) == number)
                }),
                name_survives: siblings
                    .iter()
                    .any(|e| e.kind == old.kind && e.name == old.name),
                required: old.kind == EntityKind::Field
                    && old.attributes["cardinality"] == "required",
            }
            .eligible()
        }
        _ => false,
    };
    protobuf_source_only(supported, &change.impacts)
}

type OperationKey = (String, String);

#[derive(Default)]
struct LocalOperation {
    deprecated: bool,
    /// References or ambiguous duplicate declarations can obscure parameter identity.
    parameters: Option<HashMap<(String, String), bool>>,
}

#[derive(Default)]
pub(super) struct OpenApiEvidence {
    operations: HashMap<OperationKey, LocalOperation>,
    referenced_paths: HashSet<String>,
}

fn local_parameters(
    inherited: &[Parameter],
    own: &[Parameter],
) -> Option<HashMap<(String, String), bool>> {
    fn layer(parameters: &[Parameter]) -> Option<HashMap<(&str, &str), bool>> {
        let mut result = HashMap::new();
        for parameter in parameters {
            let key = (parameter.parameter_in.as_str(), parameter.name.as_str());
            if parameter.reference.is_some()
                || result
                    .insert(
                        key,
                        parameter
                            .extensions
                            .get("deprecated")
                            .and_then(serde_json::Value::as_bool)
                            == Some(true),
                    )
                    .is_some()
            {
                return None;
            }
        }
        Some(result)
    }
    let mut effective = layer(inherited)?;
    effective.extend(layer(own)?);
    Some(
        effective
            .into_iter()
            .filter(|((location, _), _)| *location != "body")
            .map(|((location, name), deprecated)| {
                ((location.to_owned(), name.to_owned()), deprecated)
            })
            .collect(),
    )
}

impl LocalOperation {
    fn deprecated_parameter_removed(&self, after: &Self, location: &str, name: &str) -> bool {
        let Some((old, new)) = self.parameters.as_ref().zip(after.parameters.as_ref()) else {
            return false;
        };
        let key = (location.to_owned(), name.to_owned());
        old.get(&key) == Some(&true)
            && !new.contains_key(&key)
            && !new.keys().any(|candidate| {
                // A newly introduced location under the same name can be a move.
                // A same-name parameter that already existed is a separate subject.
                candidate.1 == name && !old.contains_key(candidate)
            })
    }
}

/// Retain literal path text while forgetting the names of template variables.
fn template_shape(path: &str) -> Option<String> {
    let mut remainder = path;
    let mut shape = String::new();
    while let Some(start) = remainder.find('{') {
        let (name, after) = remainder[start + 1..].split_once('}')?;
        if name.is_empty() || name.contains(['{', '/']) {
            return None;
        }
        shape.push_str(&remainder[..start]);
        shape.push_str("{}");
        remainder = after;
    }
    if shape.is_empty() {
        return None;
    }
    shape.push_str(remainder);
    Some(shape)
}

/// Compare template names and whole version segments independently of the
/// default matcher. The boolean keeps a literal version wildcard distinct
/// from an actual version segment.
fn move_path_pattern(path: &str) -> Option<(bool, String)> {
    let template = template_shape(path);
    match crate::diff::version_normalized_path(template.as_deref().unwrap_or(path)) {
        Some(versioned) => Some((true, versioned)),
        None => template.map(|shape| (false, shape)),
    }
}

impl OpenApiEvidence {
    pub(super) fn read(spec: &OpenApiSpec) -> Self {
        let mut evidence = Self::default();
        // A webhook's evidence is keyed by its identity string `webhooks/NAME`,
        // exactly as its `Endpoint.path` is (#167).
        let items = spec
            .paths
            .routes()
            .map(|(path, item)| (path.to_owned(), item))
            .chain(
                spec.webhooks
                    .iter()
                    .map(|(name, item)| (format!("webhooks/{name}"), item)),
            );
        for (path, item) in items {
            if item.reference.is_some() {
                evidence.referenced_paths.insert(path);
                continue;
            }
            for (method, operation) in item.operations() {
                if let Some(operation) = operation {
                    evidence.operations.insert(
                        (method.to_ascii_uppercase(), path.clone()),
                        LocalOperation {
                            deprecated: operation.deprecated == Some(true),
                            parameters: local_parameters(
                                item.parameters.as_deref().unwrap_or_default(),
                                operation.parameters.as_deref().unwrap_or_default(),
                            ),
                        },
                    );
                }
            }
        }
        evidence
    }

    /// Match raw local declarations, but use the original unfiltered IR to
    /// detect operations the report filters out and moves exact mode renders
    /// as removal/addition. Also respect moves paired in the filtered report.
    pub(super) fn apply(
        &self,
        after: &Self,
        old: &ApiDocumentation,
        new: &ApiDocumentation,
        reported_changes: &[crate::diff::Change],
        summary: &mut crate::contract::json::Summary,
        changes: &mut [Change],
    ) {
        let old_endpoints: HashSet<_> = old
            .endpoints
            .iter()
            .map(|e| (e.method.as_str(), e.path.as_str()))
            .collect();
        // A nonempty ID can move onto a previously occupied or excluded
        // coordinate. Store None when it appears at multiple coordinates.
        let mut new_operation_ids = HashMap::new();
        for endpoint in &new.endpoints {
            if let Some(id) = endpoint.operation_id.as_deref().filter(|id| !id.is_empty()) {
                let coordinate = (endpoint.method.as_str(), endpoint.path.as_str());
                new_operation_ids
                    .entry(id)
                    .and_modify(|holder| {
                        if *holder != Some(coordinate) {
                            *holder = None;
                        }
                    })
                    .or_insert(Some(coordinate));
            }
        }
        let reused_ids: HashSet<_> = old
            .endpoints
            .iter()
            .filter_map(|endpoint| {
                let coordinate = (endpoint.method.as_str(), endpoint.path.as_str());
                let holder = new_operation_ids.get(endpoint.operation_id.as_deref()?)?;
                (*holder != Some(coordinate)).then_some(coordinate)
            })
            .collect();
        let new_path_patterns: HashSet<_> = new
            .endpoints
            .iter()
            .filter(|e| !old_endpoints.contains(&(e.method.as_str(), e.path.as_str())))
            .filter_map(|e| move_path_pattern(&e.path).map(|path| (e.method.as_str(), path)))
            .collect();
        let reported_moves: HashSet<_> = reported_changes
            .iter()
            .filter_map(|change| {
                if let crate::diff::ChangeKind::EndpointMoved { from, .. } = &change.kind {
                    Some((from.method.as_str(), from.path.as_str()))
                } else {
                    None
                }
            })
            .collect();
        let new_endpoints: HashSet<_> = new
            .endpoints
            .iter()
            .map(|e| (e.method.as_str(), e.path.as_str()))
            .collect();
        for change in changes {
            let NativeLocation::Openapi {
                method: Some(method),
                path: Some(path),
                parameter_in,
                ..
            } = &change.native
            else {
                continue;
            };
            let key = (method.as_str(), path.as_str());
            if reported_moves.contains(&key)
                || reused_ids.contains(&key)
                || after.referenced_paths.contains(path)
            {
                continue;
            }
            let owned_key = (method.clone(), path.clone());
            let Some(local) = self.operations.get(&owned_key) else {
                continue;
            };
            let old_deprecated = match (change.kind, change.native_kind.as_str()) {
                (ChangeKind::OperationRemoved, "endpoint_removed") => {
                    !new_endpoints.contains(&key)
                        && !move_path_pattern(path).is_some_and(|pattern| {
                            new_path_patterns.contains(&(method.as_str(), pattern))
                        })
                        && local.deprecated
                }
                (ChangeKind::ArgumentRemoved, "parameter_removed") => {
                    let (Some(location), Some(name)) =
                        (parameter_in.as_ref(), change.details["name"].as_str())
                    else {
                        continue;
                    };
                    after
                        .operations
                        .get(&owned_key)
                        .is_some_and(|new| local.deprecated_parameter_removed(new, location, name))
                }
                _ => false,
            };
            if should_review(change, true, old_deprecated) {
                change.severity = Severity::Review;
                summary.breaking -= 1;
                summary.review += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn protobuf_removal_guards_match_lean_in_isolation() {
        let file =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("formal/oracle/Removal.json");
        if !file.is_file() && std::env::var_os("CI").is_none() {
            return; // A packaged crate can omit development oracles.
        }
        let vectors: Value =
            serde_json::from_slice(&std::fs::read(file).expect("Lean removal oracle")).unwrap();
        let function = vectors["functions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["rust"] == "protobuf removal safeguards")
            .unwrap();
        let cases = function["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 7);
        for vector in cases {
            let input = &vector["input"];
            let flag = |name: &str| input[name].as_bool().unwrap();
            let numbered = NumberedRemoval {
                parent_survives: flag("parent"),
                number_reserved: flag("reserved"),
                number_vacant: flag("vacant"),
                name_survives: flag("name_survives"),
                required: flag("required"),
            };
            let impacts = if flag("wire") {
                vec!["wire".into(), "source".into()]
            } else {
                vec!["source".into()]
            };
            let verdict = if protobuf_source_only(numbered.eligible(), &impacts) {
                "review"
            } else {
                "breaking"
            };
            assert_eq!(verdict, vector["output"], "{}", input["name"]);
        }
    }
}
