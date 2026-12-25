//! `diff --format sarif|github|junit` (#210): the v2 facts of one comparison
//! in the formats CI systems show to reviewers.
//!
//! Every format is derived from contract v2 changes, so verdicts, `vc2_` IDs
//! and accepted flags are the ones `--format json` reports. A change ID is
//! reported once, never once per use. All text taken from a spec, a path or an
//! accept file is untrusted: [`inline`] keeps it on one line without control
//! characters, and each writer adds the escaping of its own format.

mod github;
mod junit;
mod location;
mod sarif;

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{BufWriter, Write};

use anyhow::{Context, Result};
use indexmap::IndexMap;
use indexmap::map::Entry;
use serde_json::Value;

pub(super) use location::SpecLocation;

use super::config::{CiFormat, DiffArgs};
use crate::contract::json::JsonWarning;
use crate::contract::{Change, Contract, Entity, EntityKind, NativeLocation, Severity};
use crate::diff::{self, ChangeKind, SpecDiff};

/// Longest coordinate, value or reason quoted in a message, in characters.
const MAX_QUOTE: usize = 200;
/// Longest list of remaining details in a message, in characters.
const MAX_DETAILS: usize = 600;
/// Named uses kept per change (`properties.usedBy` in SARIF).
const MAX_USES: usize = 20;
/// Named uses in a message.
const MAX_MESSAGE_USES: usize = 3;

/// One comparison, as the CI writers read it.
pub(super) struct Report<'a> {
    /// The new spec: where every finding is located.
    pub spec: SpecLocation,
    pub changes: &'a [Change],
    pub warnings: &'a [JsonWarning],
    /// New and old surface (GraphQL, protobuf); OpenAPI facts carry their
    /// operation or type in the native location.
    pub surfaces: Option<[&'a Contract; 2]>,
    /// Names of the operation schemas a shared-type change reaches, by index
    /// in `changes` ([`openapi_uses`]).
    pub uses: HashMap<usize, Vec<String>>,
    pub old_sha: &'a str,
    pub new_sha: &'a str,
}

/// How a finding is shown: the v2 verdict, or [`Level::Note`] once accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Error,
    Warning,
    Note,
}

/// One change ID, with its readable text.
struct Finding<'a> {
    change: &'a Change,
    level: Level,
    /// `Breaking: operation removed`.
    title: String,
    /// `GET /legacy`, `Query.user(id:)`, `pkg.Message.field #3`.
    coordinate: String,
    /// The title and coordinate as a sentence, then the bounded details.
    text: String,
    uses: &'a [String],
}

/// Writes `report` to `--output` or `output`, flushed before returning.
pub(super) fn write<W: Write>(args: &DiffArgs, report: &Report<'_>, output: &mut W) -> Result<()> {
    let format = args.format.ci().expect("a CI format was chosen");
    match &args.output {
        Some(path) => render(format, report, &mut super::create_output_file(path)?),
        None => render(format, report, output),
    }
}

fn render<W: Write>(format: CiFormat, report: &Report<'_>, output: &mut W) -> Result<()> {
    let findings = findings(report);
    let mut writer = BufWriter::with_capacity(super::DIFF_BUF_CAPACITY, output);
    match format {
        CiFormat::Sarif => sarif::write(&mut writer, report, &findings),
        CiFormat::Github => github::write(&mut writer, report, &findings),
        CiFormat::Junit => junit::write(&mut writer, report, &findings),
    }
    .and_then(|()| writer.flush())
    .context("Failed to write diff")
}

/// One finding per change ID, in report order. Facts that share an ID are the
/// same edit; the one that weighs most stands for them, so an unaccepted or
/// breaking one is never hidden.
fn findings<'a>(report: &'a Report<'_>) -> Vec<Finding<'a>> {
    let weight = |change: &Change| {
        let severity = match change.severity {
            Severity::Breaking => 2,
            Severity::Review => 1,
            Severity::NonBreaking => 0,
        };
        (!change.accepted, severity)
    };
    let mut by_id: IndexMap<&str, usize> = IndexMap::with_capacity(report.changes.len());
    for (index, change) in report.changes.iter().enumerate() {
        match by_id.entry(change.id.as_str()) {
            Entry::Vacant(entry) => {
                entry.insert(index);
            }
            Entry::Occupied(mut entry) => {
                if weight(change) > weight(&report.changes[*entry.get()]) {
                    entry.insert(index);
                }
            }
        }
    }
    by_id
        .into_values()
        .map(|index| {
            let uses = report.uses.get(&index).map_or(&[][..], Vec::as_slice);
            finding(&report.changes[index], uses)
        })
        .collect()
}

fn finding<'a>(change: &'a Change, uses: &'a [String]) -> Finding<'a> {
    let level = match change.severity {
        _ if change.accepted => Level::Note,
        Severity::Breaking => Level::Error,
        Severity::Review => Level::Warning,
        Severity::NonBreaking => Level::Note,
    };
    let verdict = diff::accepted_severity_label(change.severity);
    let kind = change.kind.as_str().replace('_', " ");
    let title = if change.accepted {
        format!("Accepted ({}): {kind}", verdict.to_lowercase())
    } else {
        format!("{verdict}: {kind}")
    };
    let coordinate = coordinate(change);
    let mut text = format!("{title} at {coordinate}.");
    for sentence in details(change) {
        text.push(' ');
        text.push_str(&sentence);
    }
    if !change.uses.is_empty() {
        let total = change.uses.len();
        text.push_str(&format!(
            " Affects {total} {}",
            if total == 1 { "use" } else { "uses" }
        ));
        let named: Vec<String> = uses
            .iter()
            .take(MAX_MESSAGE_USES)
            .map(|name| quote(name))
            .collect();
        if !named.is_empty() {
            text.push_str(&format!(": {}", named.join(", ")));
            if total > named.len() {
                text.push_str(&format!(" and {} more", total - named.len()));
            }
        }
        text.push('.');
    }
    text.push_str(&format!(" Native kind: {}", inline(&change.native_kind)));
    if !change.impacts.is_empty() {
        text.push_str(&format!("; impacts: {}", change.impacts.join(", ")));
    }
    text.push('.');
    if let Some(id) = change.same_edit_as.first() {
        text.push_str(&format!(" Same edit as {id}."));
    }
    if let Some(reason) = &change.accept_reason {
        text.push_str(&format!(" Accepted: {}.", quote(reason)));
    }
    text.push_str(&format!(" Change ID: {}.", change.id));
    Finding {
        change,
        level,
        title,
        coordinate,
        text,
        uses,
    }
}

/// Where a change is, in the notation of its format.
fn coordinate(change: &Change) -> String {
    match &change.native {
        NativeLocation::Openapi {
            method,
            path,
            parameter_in,
            status,
            pointer,
            ..
        } => {
            let mut parts = Vec::new();
            if let (Some(method), Some(path)) = (method, path) {
                parts.push(format!("{} {}", inline(method), quote(path)));
            }
            match parameter_in.as_deref() {
                Some("body") => parts.push("request body".into()),
                Some(place) => {
                    let name = change.details.get("name").and_then(Value::as_str);
                    let name = name.map(|name| format!(" {}", quote(name)));
                    parts.push(format!(
                        "{} parameter{}",
                        inline(place),
                        name.unwrap_or_default()
                    ));
                }
                None => {}
            }
            if let Some(status) = status {
                parts.push(format!("response {}", quote(status)));
            }
            if !pointer.is_empty() || parts.is_empty() {
                parts.push(if pointer.is_empty() {
                    "the document root".into()
                } else {
                    quote(pointer)
                });
            }
            parts.join(" ")
        }
        NativeLocation::Graphql { coordinate } => quote(coordinate),
        NativeLocation::Protobuf {
            full_name,
            number: Some(number),
        } => format!("{} #{number}", quote(full_name)),
        NativeLocation::Protobuf { full_name, .. } => quote(full_name),
    }
}

/// `Before: 1; after: 2.` and `Details: ….`, for what the change records.
fn details(change: &Change) -> Vec<String> {
    let Some(details) = change.details.as_object() else {
        return Vec::new();
    };
    let mut sentences = Vec::new();
    // GraphQL and protobuf name the changed keyword or option only here.
    let pointer = details.get("pointer").and_then(Value::as_str).unwrap_or("");
    let located = match &change.native {
        NativeLocation::Openapi { pointer: at, .. } => at.ends_with(pointer),
        _ => pointer.is_empty(),
    };
    if !located {
        sentences.push(format!("Changed: {}.", quote(pointer)));
    }
    // `structural` facts list hashed entity IDs, which mean nothing to a reader.
    let values = if details.contains_key("structural") {
        None
    } else {
        let source = details
            .get("schema_change")
            .and_then(Value::as_object)
            .unwrap_or(details);
        Some((source.get("before"), source.get("after")))
    };
    match values {
        Some((Some(before), Some(after))) => {
            sentences.push(format!("Before: {}; after: {}.", side(before), side(after)))
        }
        Some((Some(before), None)) => sentences.push(format!("Before: {}.", side(before))),
        Some((None, Some(after))) => sentences.push(format!("After: {}.", side(after))),
        _ => {}
    }
    let is_parameter = matches!(
        &change.native,
        NativeLocation::Openapi {
            parameter_in: Some(_),
            ..
        }
    );
    let rest: Vec<String> = details
        .iter()
        .filter(|(key, value)| match key.as_str() {
            "pointer" | "before" | "after" | "schema_change" => false,
            // Already part of the coordinate.
            "name" | "location" => !is_parameter,
            "component" => !value.is_string(),
            "status" => !matches!(&change.native, NativeLocation::Openapi { .. }),
            _ => true,
        })
        .map(|(key, value)| format!("{}: {}", inline(&key.replace('_', " ")), json_text(value)))
        .collect();
    if !rest.is_empty() {
        sentences.push(format!(
            "Details: {}.",
            cut(rest.join("; ").into(), MAX_DETAILS)
        ));
    }
    sentences
}

/// One side of a change: `absent` for `{"present": false}`, else its value.
fn side(value: &Value) -> String {
    match value.get("present").and_then(Value::as_bool) {
        Some(false) => "absent".into(),
        Some(true) => json_text(value.get("value").unwrap_or(&Value::Null)),
        None => json_text(value),
    }
}

fn json_text(value: &Value) -> String {
    quote(&value.to_string())
}

/// [`inline`], cut to [`MAX_QUOTE`] characters.
fn quote(text: &str) -> String {
    cut(inline(text), MAX_QUOTE)
}

fn cut(text: Cow<'_, str>, chars: usize) -> String {
    match text.char_indices().nth(chars) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.into_owned(),
    }
}

/// `text` on one line: control characters, line separators and bidirectional
/// overrides are written as escapes (`\n`, `\u{1b}`).
fn inline(text: &str) -> Cow<'_, str> {
    let unsafe_char = |c: char| {
        c.is_control()
            || matches!(
                c,
                '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
            )
    };
    if !text.contains(unsafe_char) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if unsafe_char(c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// Makes a stderr line safe beside CI output. The GitHub runner reads workflow
/// commands from stderr too: `::name::` at the start of a line, or the older
/// `##[name]` anywhere in one. Notices and errors can quote spec text, so later
/// lines are prefixed and the older form is broken up.
pub(super) fn log_safe(text: &str) -> String {
    text.split(['\n', '\r'])
        .map(inline)
        .collect::<Vec<_>>()
        .join("\n  | ")
        .replace("##[", "## [")
}

/// The changed operation, type or service a finding belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Subject {
    /// `openapi.operation`, `graphql.type`, ...
    class: String,
    name: String,
}

/// Finds the [`Subject`] of a change: its nearest operation, type or service.
struct Subjects<'a> {
    entities: HashMap<&'a str, &'a Entity>,
}

impl<'a> Subjects<'a> {
    fn new(report: &Report<'a>) -> Self {
        let mut entities = HashMap::new();
        for contract in report.surfaces.iter().flatten() {
            for entity in &contract.entities {
                entities.entry(entity.id.as_str()).or_insert(entity);
            }
        }
        Self { entities }
    }

    fn of(&self, change: &Change) -> Subject {
        let (format, kind, name) = match &change.native {
            NativeLocation::Openapi {
                method,
                path,
                pointer,
                ..
            } => {
                let (kind, name) = openapi_subject(method, path, pointer);
                ("openapi", kind, name)
            }
            NativeLocation::Graphql { coordinate } => {
                let (kind, name) = self.owner(change).unwrap_or(("schema", coordinate));
                ("graphql", kind, name.to_string())
            }
            NativeLocation::Protobuf { full_name, .. } => {
                let (kind, name) = self.owner(change).unwrap_or(("schema", full_name));
                ("protobuf", kind, name.to_string())
            }
        };
        Subject {
            class: format!("{format}.{kind}"),
            name: inline(&name).into_owned(),
        }
    }

    fn owner(&self, change: &Change) -> Option<(&'static str, &'a str)> {
        let mut entity = *self.entities.get(change.subject.as_str())?;
        // Parent links form a forest; the bound only guards a broken surface.
        for _ in 0..self.entities.len() {
            if matches!(
                entity.kind,
                EntityKind::Operation | EntityKind::Type | EntityKind::Service
            ) {
                break;
            }
            match entity
                .parent
                .as_deref()
                .and_then(|id| self.entities.get(id))
            {
                Some(parent) => entity = parent,
                None => break,
            }
        }
        let name = match &entity.native {
            NativeLocation::Graphql { coordinate } => coordinate,
            NativeLocation::Protobuf { full_name, .. } => full_name,
            NativeLocation::Openapi { .. } => &entity.name,
        };
        Some((entity.kind.as_str(), name))
    }
}

/// An OpenAPI change belongs to its operation, else to the component or tag
/// its pointer starts with (`/types/NAME/...`, `/services/NAME`).
fn openapi_subject(
    method: &Option<String>,
    path: &Option<String>,
    pointer: &str,
) -> (&'static str, String) {
    if let (Some(method), Some(path)) = (method, path) {
        return ("operation", format!("{method} {path}"));
    }
    let named = |prefix: &str| {
        let name = pointer.strip_prefix(prefix)?.split('/').next()?;
        Some(name.replace("~1", "/").replace("~0", "~"))
    };
    if let Some(name) = named("/types/") {
        ("type", name)
    } else if let Some(name) = named("/services/") {
        ("service", name)
    } else {
        ("schema", pointer.to_string())
    }
}

/// Names the operation schemas behind each shared-component fact, from the
/// OpenAPI diff rows it was built from.
pub(super) fn openapi_uses(
    spec_diff: &SpecDiff,
    legacy_map: &[Vec<usize>],
    changes: &[Change],
) -> HashMap<usize, Vec<String>> {
    let mut named = HashMap::new();
    for (row, facts) in spec_diff.changes.iter().zip(legacy_map) {
        let ChangeKind::ComponentSchemaChanged { uses, .. } = &row.kind else {
            continue;
        };
        for &index in facts {
            if changes.get(index).is_some_and(|fact| !fact.uses.is_empty()) {
                named.entry(index).or_insert_with(|| {
                    uses.iter()
                        .take(MAX_USES)
                        .map(|use_| {
                            format!("{} {}", use_.endpoint, diff::use_label(&use_.location))
                                .replace('`', "")
                        })
                        .collect::<Vec<_>>()
                });
            }
        }
    }
    named
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::ChangeKind as Kind;
    use serde_json::json;

    fn change(id: &str, severity: Severity, accepted: bool) -> Change {
        Change {
            id: id.into(),
            subject: "ve2_x".into(),
            kind: Kind::FieldRemoved,
            severity,
            impacts: vec!["source".into()],
            native: NativeLocation::Graphql {
                coordinate: "Query.a".into(),
            },
            native_kind: "FIELD_REMOVED".into(),
            details: json!({}),
            uses: Vec::new(),
            same_edit_as: Vec::new(),
            extensions: None,
            accepted,
            accept_reason: None,
        }
    }

    #[test]
    fn a_change_id_is_reported_once_and_never_hides_a_blocking_fact() {
        let changes = [
            change("vc2_a", Severity::NonBreaking, false),
            change("vc2_b", Severity::Breaking, true),
            change("vc2_a", Severity::Breaking, false),
            change("vc2_b", Severity::Review, false),
        ];
        let report = Report {
            spec: SpecLocation::in_repository("api.graphql".as_ref()),
            changes: &changes,
            warnings: &[],
            surfaces: None,
            uses: HashMap::new(),
            old_sha: "",
            new_sha: "",
        };
        let shown: Vec<_> = findings(&report)
            .iter()
            .map(|f| (f.change.id.clone(), f.level))
            .collect();
        assert_eq!(
            shown,
            [
                ("vc2_a".to_string(), Level::Error),
                ("vc2_b".to_string(), Level::Warning)
            ]
        );
    }

    #[test]
    fn log_lines_cannot_start_or_embed_a_workflow_command() {
        assert_eq!(
            log_safe("vimanam: bad\n::error::x\r::stop-commands::t\u{1b}[31m ##[add-mask]y"),
            "vimanam: bad\n  | ::error::x\n  | ::stop-commands::t\\u{1b}[31m ## [add-mask]y"
        );
        assert_eq!(log_safe("plain text"), "plain text");
    }

    #[test]
    fn quoted_text_is_bounded_and_on_one_line() {
        let long = "é".repeat(MAX_QUOTE + 1);
        assert_eq!(quote(&long).chars().count(), MAX_QUOTE + 1);
        assert!(quote(&long).ends_with('…'));
        assert_eq!(quote("a\nb\u{202e}c"), "a\\nb\\u{202e}c");
    }

    #[test]
    fn openapi_subjects_decode_the_component_name() {
        assert_eq!(
            openapi_subject(&None, &None, "/types/a~1b~0c/properties/x"),
            ("type", "a/b~c".to_string())
        );
        assert_eq!(
            openapi_subject(&None, &None, "/services/Pets"),
            ("service", "Pets".to_string())
        );
        assert_eq!(
            openapi_subject(&Some("GET".into()), &Some("/x".into()), "/properties/y"),
            ("operation", "GET /x".to_string())
        );
    }
}
