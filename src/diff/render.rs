// ── rendering ───────────────────────────────────────────────────────────────

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;
use std::sync::Arc;

use anyhow::Result;
use serde_json::Value;

use indexmap::{IndexMap, IndexSet};

use crate::models::SecurityRequirement;
use crate::utils::cut;

use super::{
    Change, ChangeKind, ComponentRef, Deltas, Location, MoveRule, SchemaUse, SecurityChange,
    SecuritySchemeUse, Severity, SpecDiff, UseLocation, ValueChange, ValueChangeKind, locate,
    severity,
};

/// Writes the diff as Markdown: a title, a one-line summary, one table per
/// severity that has entries (breaking, non-breaking, needs review), an
/// `## Affected operations` section listing each changed shared component's
/// uses once, and the `## Deltas` section when `deltas` is given.
pub fn write_diff<W: Write>(
    writer: &mut W,
    diff: &SpecDiff,
    deltas: Option<&Deltas>,
) -> Result<()> {
    write_diff_inner(writer, diff, deltas, false, None, &[])
}

fn write_diff_inner<W: Write>(
    writer: &mut W,
    diff: &SpecDiff,
    deltas: Option<&Deltas>,
    v2_only_changes: bool,
    legacy_accepted: Option<&[bool]>,
    accept_warnings: &[String],
) -> Result<()> {
    let title = if diff.old_title == diff.new_title {
        diff.old_title.clone()
    } else {
        format!("{} → {}", diff.old_title, diff.new_title)
    };
    writeln!(
        writer,
        "# API Diff: {title} {} → {}",
        diff.old_version, diff.new_version
    )?;
    writeln!(writer)?;

    // An invalid `definitions` entry is compared as written (#188); the
    // report says so before anything else.
    for entry in &diff.unparsed_definitions {
        writeln!(writer, "> **Warning:** {entry}.")?;
        writeln!(writer)?;
    }
    for message in accept_warnings {
        writeln!(writer, "> **Warning:** {message}.")?;
        writeln!(writer)?;
    }

    if diff.changes.is_empty() {
        if v2_only_changes {
            writeln!(
                writer,
                "**Legacy summary:** No legacy changes; see contract v2 facts below."
            )?;
        } else {
            writeln!(writer, "**Summary:** No changes.")?;
        }
    } else {
        // Each change's severity, classified once: classifying walks the
        // change's pointer, which a cut walk makes very long (#196).
        let levels: Vec<Severity> = diff.changes.iter().map(severity).collect();
        let count = |level: Severity| levels.iter().filter(|&&each| each == level).count();
        // "N moved" appears only when moves were matched, so exact-path
        // reports keep their established summary line.
        let moved = match diff.endpoints_moved() {
            0 => String::new(),
            n => format!(", {n} moved"),
        };
        let accepted_count = legacy_accepted
            .map(|flags| flags.iter().filter(|&&accepted| accepted).count())
            .unwrap_or(0);
        let accepted_suffix = if accepted_count > 0 {
            format!("; {accepted_count} accepted")
        } else {
            String::new()
        };
        writeln!(
            writer,
            "**Summary:** {} added, {} removed{moved}, {} changed; {} breaking, {} non-breaking, {} to review{accepted_suffix}",
            pluralize(diff.endpoints_added(), "endpoint"),
            diff.endpoints_removed(),
            diff.endpoints_changed(),
            count(Severity::Breaking),
            count(Severity::NonBreaking),
            count(Severity::Review),
        )?;

        let sections = [
            (Severity::Breaking, "Breaking changes"),
            (Severity::NonBreaking, "Non-breaking changes"),
            (Severity::Review, "Needs review"),
        ];
        // Operations that inherit one requirement share its change, and
        // describing a long one takes a while.
        let mut security: HashMap<*const SecurityChange, String> = HashMap::new();
        for (level, heading) in sections {
            let rows: Vec<(usize, &Change)> = diff
                .changes
                .iter()
                .enumerate()
                .zip(&levels)
                .filter(|&(_, &each)| each == level)
                .map(|((index, change), _)| (index, change))
                .collect();
            if rows.is_empty() {
                continue;
            }

            writeln!(writer)?;
            writeln!(writer, "## {heading} ({})", rows.len())?;
            writeln!(writer)?;
            writeln!(writer, "| Change | Endpoint | Detail |")?;
            writeln!(writer, "|--------|----------|--------|")?;
            for (index, change) in rows {
                let subject = match &change.kind {
                    ChangeKind::ComponentSchemaChanged { component, .. } => {
                        format!("component {}", component_name(component))
                    }
                    _ => code(&change.endpoint.to_string()),
                };
                let label = change_label(&change.kind);
                let label = if legacy_accepted
                    .and_then(|flags| flags.get(index))
                    .copied()
                    .unwrap_or(false)
                {
                    format!("{label} (accepted)")
                } else {
                    label.to_string()
                };
                let detail = || escape_cell(&change_detail(&change.kind));
                let detail = match &change.kind {
                    ChangeKind::SecurityChanged { change, .. } => {
                        Cow::Borrowed(security.entry(Arc::as_ptr(change)).or_insert_with(detail))
                    }
                    _ => Cow::Owned(detail()),
                };
                writeln!(writer, "| {label} | {} | {detail} |", escape_cell(&subject))?;
            }
        }
        write_affected_operations(writer, diff)?;
    }

    write_deltas(writer, deltas)
}

fn write_deltas<W: Write>(writer: &mut W, deltas: Option<&Deltas>) -> Result<()> {
    if let Some(deltas) = deltas {
        writeln!(writer)?;
        writeln!(writer, "## Deltas")?;
        writeln!(writer)?;
        writeln!(writer, "| Check | Old | New | Δ |")?;
        writeln!(writer, "|-------|----:|----:|--:|")?;
        for (label, old_count, new_count) in &deltas.hygiene {
            writeln!(
                writer,
                "| {label} | {old_count} | {new_count} | {} |",
                signed_delta(*old_count, *new_count)
            )?;
        }
        writeln!(writer)?;
        writeln!(
            writer,
            "Token estimate (--detail full --include-schemas): {} → {} ({})",
            deltas.tokens_old,
            deltas.tokens_new,
            signed_delta(deltas.tokens_old, deltas.tokens_new)
        )?;
    }

    Ok(())
}

/// Escapes a Markdown table cell so user-authored text cannot create links,
/// markup, HTML or table cells. Entities are decoded after Markdown parsing,
/// preserving literal text.
#[cfg_attr(not(any(feature = "protobuf", feature = "graphql")), allow(dead_code))]
pub(crate) fn escape_markdown_cell(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\n' | '\r' => escaped.push_str("<br/>"),
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '|' => escaped.push_str("&#124;"),
            '`' => escaped.push_str("&#96;"),
            '[' => escaped.push_str("&#91;"),
            ']' => escaped.push_str("&#93;"),
            '(' => escaped.push_str("&#40;"),
            ')' => escaped.push_str("&#41;"),
            '*' => escaped.push_str("&#42;"),
            '_' => escaped.push_str("&#95;"),
            '~' => escaped.push_str("&#126;"),
            '\\' => escaped.push_str("&#92;"),
            '!' => escaped.push_str("&#33;"),
            ':' => escaped.push_str("&#58;"),
            '.' => escaped.push_str("&#46;"),
            '@' => escaped.push_str("&#64;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

#[cfg_attr(not(any(feature = "protobuf", feature = "graphql")), allow(dead_code))]
pub(crate) fn accepted_severity_label(severity: crate::contract::Severity) -> &'static str {
    match severity {
        crate::contract::Severity::Breaking => "Breaking",
        crate::contract::Severity::NonBreaking => "Non-breaking",
        crate::contract::Severity::Review => "Needs review",
    }
}

/// Writes the deterministic `## Accepted changes (N)` table for accepted v2
/// changes in `changes` order. Emits nothing when no change is accepted.
#[cfg_attr(not(any(feature = "protobuf", feature = "graphql")), allow(dead_code))]
pub(crate) fn write_accepted_changes<W: Write>(
    writer: &mut W,
    changes: &[crate::contract::Change],
    location: impl Fn(&crate::contract::Change) -> String,
) -> Result<()> {
    let accepted: Vec<_> = changes.iter().filter(|change| change.accepted).collect();
    if accepted.is_empty() {
        return Ok(());
    }
    writeln!(writer)?;
    writeln!(writer, "## Accepted changes ({})", accepted.len())?;
    writeln!(writer)?;
    writeln!(writer, "| Change ID | Severity | Location | Reason |")?;
    writeln!(writer, "|-----------|----------|----------|--------|")?;
    for change in accepted {
        let location = location(change);
        let location_cell = if location.is_empty() || location == "-" {
            "-".to_string()
        } else {
            format!("`{}`", escape_markdown_cell(&location))
        };
        let reason = change.accept_reason.as_deref().unwrap_or_default();
        writeln!(
            writer,
            "| `{}` | {} | {} | {} |",
            escape_markdown_cell(&change.id),
            accepted_severity_label(change.severity),
            location_cell,
            escape_markdown_cell(reason)
        )?;
    }
    Ok(())
}

/// CLI report supplements the legacy tables with independently computed v2 facts.
#[cfg(feature = "cli")]
pub(crate) fn write_diff_v2<W: Write>(
    writer: &mut W,
    diff: &SpecDiff,
    deltas: Option<&Deltas>,
    summary: &crate::contract::json::Summary,
    changes: &[crate::contract::Change],
    legacy_map: &[Vec<usize>],
    accept_warnings: &[String],
) -> Result<()> {
    use crate::contract::{ChangeKind, NativeLocation, Severity};

    let legacy_accepted: Vec<bool> = diff
        .changes
        .iter()
        .enumerate()
        .map(|(index, _)| {
            legacy_map.get(index).is_some_and(|indices| {
                !indices.is_empty()
                    && indices
                        .iter()
                        .all(|&idx| changes.get(idx).is_some_and(|change| change.accepted))
            })
        })
        .collect();
    write_diff_inner(
        writer,
        diff,
        deltas,
        !changes.is_empty(),
        Some(&legacy_accepted),
        accept_warnings,
    )?;
    if changes.is_empty() && diff.changes.is_empty() {
        return Ok(());
    }
    writeln!(writer)?;
    writeln!(writer, "## Contract v2 summary")?;
    writeln!(writer)?;
    writeln!(
        writer,
        "The tables above use legacy change counts and verdicts. Contract v2 counts independent type and service facts as well as operation and component facts; Markdown `--fail-on-breaking` uses the legacy verdicts; v2 JSON uses v2 verdicts."
    )?;
    writeln!(writer)?;
    let accepted_suffix = if summary.accepted.is_zero() {
        String::new()
    } else {
        format!(
            "; accepted: {} breaking, {} non-breaking, {} to review",
            summary.accepted.breaking, summary.accepted.non_breaking, summary.accepted.review
        )
    };
    writeln!(
        writer,
        "**v2 summary:** {} operations added, {} removed, {} changed; {} breaking, {} non-breaking, {} to review{accepted_suffix}",
        summary.operations_added,
        summary.operations_removed,
        summary.operations_changed,
        summary.breaking,
        summary.non_breaking,
        summary.review
    )?;
    let additional: Vec<_> = changes
        .iter()
        .filter(|change| {
            change.kind == ChangeKind::PaginationChanged
                || matches!(
                    change.kind,
                    ChangeKind::DescriptionChanged | ChangeKind::EnumValueDescriptionChanged
                )
                || (change.native_kind == "surface_changed"
                    && matches!(&change.native,
                NativeLocation::Openapi { pointer, .. } if pointer.starts_with("/types/")))
        })
        .collect();
    let has_description_facts = additional.iter().any(|change| {
        matches!(
            change.kind,
            ChangeKind::DescriptionChanged | ChangeKind::EnumValueDescriptionChanged
        )
    });
    let omitted = |severity| {
        changes.iter().filter(|c| c.severity == severity).count()
            - additional.iter().filter(|c| c.severity == severity).count()
    };
    writeln!(writer)?;
    writeln!(
        writer,
        "The v2 totals also include {} breaking, {} non-breaking, and {} review facts not listed in the independent-facts table; these include operation, component, and service facts.",
        omitted(Severity::Breaking),
        omitted(Severity::NonBreaking),
        omitted(Severity::Review)
    )?;
    if !additional.is_empty() {
        writeln!(writer)?;
        if has_description_facts {
            writeln!(
                writer,
                "### Independent type, pagination, and description facts"
            )?;
            writeln!(writer)?;
            writeln!(
                writer,
                "These v2 facts are counted independently of the legacy tables and may describe the same schema edit as a component row above. Operation-, service-, and enum-value description facts are also counted here and may describe the same edit as a component or operation row above."
            )?;
        } else {
            writeln!(writer, "### Independent type and pagination facts")?;
            writeln!(writer)?;
            writeln!(
                writer,
                "These v2 facts are counted independently of the legacy tables and may describe the same schema edit as a component row above."
            )?;
        }
        writeln!(writer)?;
        writeln!(writer, "| Verdict | Change | Subject | Detail |")?;
        writeln!(writer, "|---------|--------|---------|--------|")?;
        for change in additional {
            let verdict = match change.severity {
                Severity::Breaking => "Breaking",
                Severity::NonBreaking => "Non-breaking",
                Severity::Review => "Needs review",
            };
            let label = if change.kind == ChangeKind::PaginationChanged {
                "Pagination changed".to_string()
            } else {
                change.kind.as_str().replace('_', " ")
            };
            let subject = match &change.native {
                NativeLocation::Openapi {
                    method: Some(method),
                    path: Some(path),
                    ..
                } => format!("{method} {path}"),
                NativeLocation::Openapi { pointer, .. } => pointer.clone(),
                _ => continue,
            };
            let label_cell = if change.accepted {
                format!("{} (accepted)", v2_cell(&label))
            } else {
                v2_cell(&label)
            };
            writeln!(
                writer,
                "| {verdict} | {} | {} | {} |",
                label_cell,
                v2_cell(&subject),
                v2_cell(&change.details.to_string())
            )?;
        }
    }
    write_accepted_changes(writer, changes, openapi_accepted_location)?;
    Ok(())
}

#[cfg(feature = "cli")]
fn openapi_accepted_location(change: &crate::contract::Change) -> String {
    use crate::contract::NativeLocation;
    match &change.native {
        NativeLocation::Openapi {
            method: Some(method),
            path: Some(path),
            ..
        } => format!("{method} {path}"),
        NativeLocation::Openapi { pointer, .. } if !pointer.is_empty() => pointer.clone(),
        _ => "-".to_string(),
    }
}

/// The opt-in report uses the same effective facts and counts as v2 JSON.
#[cfg(feature = "cli")]
pub(crate) fn write_removal_policy_diff<W: Write>(
    writer: &mut W,
    diff: &SpecDiff,
    deltas: Option<&Deltas>,
    summary: &crate::contract::json::Summary,
    changes: &[crate::contract::Change],
    accept_warnings: &[String],
) -> Result<()> {
    use crate::contract::{NativeLocation, Severity};

    let title = if diff.old_title == diff.new_title {
        diff.old_title.clone()
    } else {
        format!("{} → {}", diff.old_title, diff.new_title)
    };
    writeln!(
        writer,
        "# API Diff: {} {} → {}\n",
        v2_cell(&title),
        v2_cell(&diff.old_version),
        v2_cell(&diff.new_version),
    )?;
    for entry in &diff.unparsed_definitions {
        writeln!(writer, "> **Warning:** {}.\n", v2_cell(&entry.to_string()))?;
    }
    for message in accept_warnings {
        writeln!(writer, "> **Warning:** {message}.\n")?;
    }
    writeln!(
        writer,
        "Deprecation removal policy enabled. This report and `--fail-on-breaking` use the effective contract v2 verdicts.\n"
    )?;
    let accepted_suffix = if summary.accepted.is_zero() {
        String::new()
    } else {
        format!(
            "; accepted: {} breaking, {} non-breaking, {} to review",
            summary.accepted.breaking, summary.accepted.non_breaking, summary.accepted.review
        )
    };
    writeln!(
        writer,
        "**Summary:** {} operations added, {} removed, {} changed; {} breaking, {} non-breaking, {} to review{accepted_suffix}",
        summary.operations_added,
        summary.operations_removed,
        summary.operations_changed,
        summary.breaking,
        summary.non_breaking,
        summary.review,
    )?;
    for (severity, heading, count) in [
        (Severity::Breaking, "Breaking changes", summary.breaking),
        (
            Severity::NonBreaking,
            "Non-breaking changes",
            summary.non_breaking,
        ),
        (Severity::Review, "Needs review", summary.review),
    ] {
        if count == 0 {
            continue;
        }
        writeln!(writer, "\n## {heading} ({count})\n")?;
        writeln!(writer, "| Change | Subject | Detail |")?;
        writeln!(writer, "|--------|---------|--------|")?;
        for change in changes.iter().filter(|c| c.severity == severity) {
            let subject = match &change.native {
                NativeLocation::Openapi {
                    method: Some(method),
                    path: Some(path),
                    pointer,
                    ..
                } => {
                    format!("{method} {path}{pointer}")
                }
                NativeLocation::Openapi { pointer, .. } => pointer.clone(),
                _ => continue,
            };
            let label = change.native_kind.replace('_', " ");
            let label_cell = if change.accepted {
                format!("{} (accepted)", v2_cell(&label))
            } else {
                v2_cell(&label)
            };
            writeln!(
                writer,
                "| {} | {} | {} |",
                label_cell,
                v2_cell(&subject),
                v2_cell(&change.details.to_string())
            )?;
        }
    }
    write_accepted_changes(writer, changes, openapi_accepted_location)?;
    write_affected_operations(writer, diff)?;
    write_deltas(writer, deltas)
}

#[cfg(feature = "cli")]
fn v2_cell(text: &str) -> String {
    escape_markdown_cell(text)
}

/// `` `Widget` ``, or `` `Pet` → `Dog` `` for a retargeted reference.
fn component_name(component: &ComponentRef) -> String {
    if component.renamed() {
        format!("`{}` → `{}`", component.old, component.new)
    } else {
        format!("`{}`", component.new)
    }
}

/// Lists, once per changed shared component (in report order), every
/// operation schema that reaches it. Omitted when no component changed.
fn write_affected_operations<W: Write>(writer: &mut W, diff: &SpecDiff) -> Result<()> {
    let mut components: IndexMap<&ComponentRef, IndexSet<&SchemaUse>> = IndexMap::new();
    for change in &diff.changes {
        if let ChangeKind::ComponentSchemaChanged {
            component, uses, ..
        } = &change.kind
        {
            components.entry(component).or_default().extend(uses);
        }
    }
    if components.is_empty() {
        return Ok(());
    }
    writeln!(writer)?;
    writeln!(writer, "## Affected operations")?;
    for (component, uses) in components {
        writeln!(writer)?;
        writeln!(writer, "### {}", component_name(component))?;
        writeln!(writer)?;
        for use_ in uses {
            writeln!(
                writer,
                "- `{}` {}",
                use_.endpoint,
                use_label(&use_.location)
            )?;
        }
    }
    Ok(())
}

/// `response 200`, `request body`, `parameter `limit` (query)`.
pub(crate) fn use_label(location: &UseLocation) -> String {
    match location {
        UseLocation::Parameter { name, location } => {
            format!("parameter {} ({location})", code(name))
        }
        UseLocation::RequestBody {
            media_type: None, ..
        } => "request body".to_string(),
        UseLocation::RequestBody {
            media_type: Some(media_type),
            ..
        } => format!("request body {}", code(media_type)),
        UseLocation::Response {
            status,
            media_type: None,
        } => format!("response {status}"),
        UseLocation::Response {
            status,
            media_type: Some(media_type),
        } => format!("response {status} {}", code(media_type)),
    }
}

/// `+3`, `-1` or `0`.
fn signed_delta(old: usize, new: usize) -> String {
    let delta = new as i64 - old as i64;
    if delta > 0 {
        format!("+{delta}")
    } else {
        delta.to_string()
    }
}

/// `1 endpoint`, `2 endpoints`.
fn pluralize(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("{count} {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// Escapes the characters that would break a Markdown table cell.
fn escape_cell(text: &str) -> String {
    text.replace('|', "\\|")
        .replace("\r\n", "<br/>")
        .replace(['\n', '\r'], "<br/>")
}

/// The `Change` column.
fn change_label(kind: &ChangeKind) -> &'static str {
    match kind {
        ChangeKind::EndpointAdded => "Endpoint added",
        ChangeKind::EndpointRemoved { .. } => "Endpoint removed",
        ChangeKind::EndpointMoved { .. } => "Endpoint moved",
        ChangeKind::ParameterAdded { .. } => "Parameter added",
        ChangeKind::ParameterRemoved { .. } => "Parameter removed",
        ChangeKind::ParameterRequiredChanged {
            now_required: true, ..
        } => "Parameter newly required",
        ChangeKind::ParameterRequiredChanged {
            now_required: false,
            ..
        } => "Parameter made optional",
        ChangeKind::ParameterLocationChanged { .. } => "Parameter location changed",
        ChangeKind::ParameterSchemaChanged { .. } => "Parameter schema changed",
        ChangeKind::ResponseAdded { .. } => "Response added",
        ChangeKind::ResponseRemoved { .. } => "Response removed",
        ChangeKind::OperationIdChanged { .. } => "operationId changed",
        ChangeKind::DeprecatedChanged { now: true } => "Marked deprecated",
        ChangeKind::DeprecatedChanged { now: false } => "Deprecation removed",
        ChangeKind::SecurityChanged { .. } => "Security requirement changed",
        ChangeKind::RequestSchemaChanged { .. } => "Request schema changed",
        ChangeKind::ResponseSchemaChanged { .. } => "Response schema changed",
        ChangeKind::RequestMediaTypeAdded { .. } => "Request media type added",
        ChangeKind::RequestMediaTypeRemoved { .. } => "Request media type removed",
        ChangeKind::ResponseMediaTypeAdded { .. } => "Response media type added",
        ChangeKind::ResponseMediaTypeRemoved { .. } => "Response media type removed",
        ChangeKind::ComponentSchemaChanged { .. } => "Component schema changed",
    }
}

/// The `Detail` column, plus why the change fails closed when it does
/// (only then, so other rows are unchanged).
fn change_detail(kind: &ChangeKind) -> String {
    let detail = plain_detail(kind);
    match super::fail_closed_of(kind) {
        Some(super::FailClosed::UnparsedDefinition) => {
            format!("{detail}; fails closed: invalid `definitions` entry")
        }
        Some(super::FailClosed::ExpansionCut) => {
            format!("{detail}; fails closed: `$ref` expansion limit reached")
        }
        Some(super::FailClosed::RequirementLimit) => format!("{detail}; {SECURITY_LIMIT}"),
        None => detail,
    }
}

/// Why a security change past the limit counts as it does.
pub(crate) const SECURITY_LIMIT: &str =
    "fails closed: comparison limit reached (512 schemes and scopes on each side)";

fn plain_detail(kind: &ChangeKind) -> String {
    match kind {
        ChangeKind::EndpointAdded => "-".to_string(),
        ChangeKind::EndpointRemoved { was_deprecated } => if *was_deprecated {
            "was deprecated"
        } else {
            "-"
        }
        .to_string(),
        ChangeKind::EndpointMoved {
            from, matched_by, ..
        } => format!(
            "from {} (matched by {})",
            code(&from.to_string()),
            match matched_by {
                MoveRule::OperationId => "operationId",
                MoveRule::VersionSegment => "version segment",
            }
        ),
        ChangeKind::ParameterAdded {
            name,
            location,
            required,
        } => format!(
            "{} ({location}), {}",
            code(name),
            if *required { "required" } else { "optional" }
        ),
        ChangeKind::ParameterRemoved { name, location }
        | ChangeKind::ParameterRequiredChanged { name, location, .. } => {
            format!("{} ({location})", code(name))
        }
        ChangeKind::ParameterLocationChanged {
            name,
            old_location,
            new_location,
        } => format!("{} {old_location} → {new_location}", code(name)),
        ChangeKind::ParameterSchemaChanged {
            name,
            location,
            change,
            ..
        } => format!(
            "{} ({location}) {}",
            code(name),
            describe_value_change(change)
        ),
        ChangeKind::ResponseAdded { status } | ChangeKind::ResponseRemoved { status } => {
            status.clone()
        }
        ChangeKind::OperationIdChanged { old, new } => {
            format!("{} → {}", operation_id(old), operation_id(new))
        }
        ChangeKind::DeprecatedChanged { .. } => "-".to_string(),
        ChangeKind::SecurityChanged { change, .. } => describe_security_change(change, &code),
        ChangeKind::RequestSchemaChanged {
            media_type: None,
            change,
            ..
        } => describe_value_change(change),
        ChangeKind::RequestSchemaChanged {
            media_type: Some(media_type),
            change,
            ..
        } => format!("{} {}", code(media_type), describe_value_change(change)),
        ChangeKind::ResponseSchemaChanged {
            status,
            media_type: None,
            change,
            ..
        } => format!("{status} {}", describe_value_change(change)),
        ChangeKind::ResponseSchemaChanged {
            status,
            media_type: Some(media_type),
            change,
            ..
        } => format!(
            "{status} {} {}",
            code(media_type),
            describe_value_change(change)
        ),
        ChangeKind::RequestMediaTypeAdded { media_type }
        | ChangeKind::RequestMediaTypeRemoved { media_type } => code(media_type),
        ChangeKind::ResponseMediaTypeAdded { status, media_type }
        | ChangeKind::ResponseMediaTypeRemoved { status, media_type } => {
            format!("{status} {}", code(media_type))
        }
        ChangeKind::ComponentSchemaChanged {
            direction,
            change,
            negated,
            uses,
            ..
        } => {
            let operations = uses
                .iter()
                .map(|use_| &use_.endpoint)
                .collect::<IndexSet<_>>()
                .len();
            format!(
                "{}{} {} ({})",
                direction.as_str(),
                if *negated { " under `not`" } else { "" },
                describe_value_change(change),
                pluralize(operations, "operation")
            )
        }
    }
}

fn operation_id(id: &Option<String>) -> String {
    match id {
        Some(id) => code(id),
        None => "(none)".to_string(),
    }
}

/// Most alternatives, schemes, scopes or fields shown in one list.
const MAX_SECURITY_ITEMS: usize = 10;

/// Longest name, scope or value shown, in characters.
const MAX_SECURITY_CHARS: usize = 100;

/// `` none → `api_key` or `oauth` (`read`, `write`) ``, then renames, then what
/// changed in the definition of each scheme both sides use. `code` marks a
/// piece of the spec's text. A long list starts with what the other side lacks.
pub(crate) fn describe_security_change(
    change: &SecurityChange,
    code: &dyn Fn(&str) -> String,
) -> String {
    let mut parts = Vec::new();
    if change.old != change.new {
        parts.push(format!(
            "{} → {}",
            requirement(&change.old, &change.new, code),
            requirement(&change.new, &change.old, code)
        ));
    }
    let short = |text: &str| code(&cut(text, MAX_SECURITY_CHARS));
    let renamed = change.schemes.iter().filter_map(|scheme| {
        let from = scheme.renamed_from.as_ref()?;
        Some(format!("{} is {}", short(&scheme.name), short(from)))
    });
    let renamed: Vec<String> = renamed.collect();
    if !renamed.is_empty() {
        parts.push(format!("renamed: {}", listed(&renamed, ", ")));
    }
    // Each document declares only its own names, but may use the other ones.
    let perhaps = |side: fn(&SecuritySchemeUse) -> &Option<Arc<Value>>| {
        let names: Vec<String> = change
            .schemes
            .iter()
            .filter(|scheme| scheme.perhaps_renamed)
            .filter(|scheme| side(scheme).as_ref().is_some_and(|it| !it.is_null()))
            .map(|scheme| short(&scheme.name))
            .collect();
        listed(&names, ", ")
    };
    if change.schemes.iter().any(|scheme| scheme.perhaps_renamed) {
        parts.push(format!(
            "perhaps renamed: {} → {}",
            perhaps(|scheme| &scheme.old),
            perhaps(|scheme| &scheme.new)
        ));
    }
    let changed: Vec<String> = change
        .schemes
        .iter()
        .filter(|scheme| scheme.changed)
        .map(|scheme| {
            format!(
                "scheme {}: {}",
                short(&scheme.name),
                definition_change(scheme, code)
            )
        })
        .collect();
    if !changed.is_empty() {
        parts.push(listed(&changed, "; "));
    }
    parts.join("; ")
}

/// `` `api_key` and `user` or `oauth` (`read`) ``; `none` for a requirement
/// that asks for nothing.
fn requirement(
    alternatives: &[SecurityRequirement],
    other: &[SecurityRequirement],
    code: &dyn Fn(&str) -> String,
) -> String {
    if alternatives.is_empty() {
        return "none".to_string();
    }
    let short = |text: &str| code(&cut(text, MAX_SECURITY_CHARS));
    let kept: BTreeSet<&SecurityRequirement> = other.iter().collect();
    let mut kept_scopes: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (name, scopes) in other.iter().flat_map(|alternative| alternative.iter()) {
        let scopes = scopes.iter().map(String::as_str);
        kept_scopes.entry(name).or_default().extend(scopes);
    }
    let scheme = |(name, scopes): &&(String, Vec<String>)| {
        if scopes.is_empty() {
            return short(name);
        }
        let kept = kept_scopes.get(name.as_str());
        let scopes = novel_first(scopes, |scope| {
            kept.is_some_and(|kept| kept.contains(scope.as_str()))
        });
        let scopes: Vec<String> = scopes.iter().map(|scope| short(scope)).collect();
        format!("{} ({})", short(name), listed(&scopes, ", "))
    };
    let alternatives: Vec<String> = novel_first(alternatives, |each| kept.contains(each))
        .iter()
        .take(MAX_SECURITY_ITEMS)
        .map(|alternative| {
            let schemes = novel_first(alternative, |(name, _)| {
                kept_scopes.contains_key(name.as_str())
            });
            listed(&schemes.iter().map(scheme).collect::<Vec<_>>(), " and ")
        })
        .chain(std::iter::repeat_n(
            String::new(),
            alternatives.len().saturating_sub(MAX_SECURITY_ITEMS),
        ))
        .collect();
    listed(&alternatives, " or ")
}

/// `items`, those that `kept` says the other side has too last when not all of
/// them will be shown.
fn novel_first<T>(items: &[T], kept: impl Fn(&T) -> bool) -> Vec<&T> {
    let mut items: Vec<&T> = items.iter().collect();
    if items.len() > MAX_SECURITY_ITEMS {
        items.sort_by_cached_key(|item| kept(item));
    }
    items
}

/// The first [`MAX_SECURITY_ITEMS`] of `items`, and how many more there are.
fn listed(items: &[String], separator: &str) -> String {
    let shown = items.len().min(MAX_SECURITY_ITEMS);
    let mut out = items[..shown].join(separator);
    if items.len() > shown {
        out.push_str(&format!("{separator}{} more", items.len() - shown));
    }
    out
}

/// `` `flows.password.tokenUrl` `a` → `b` `` for every field that differs.
fn definition_change(scheme: &SecuritySchemeUse, code: &dyn Fn(&str) -> String) -> String {
    /// The fields of a definition by their path, in order.
    fn fields<'a>(value: &'a Value, path: String, found: &mut IndexMap<String, Cow<'a, str>>) {
        match value {
            Value::Object(map) if path.is_empty() || !map.is_empty() => {
                for (key, value) in map {
                    let path = match path.as_str() {
                        "" => key.clone(),
                        path => format!("{path}.{key}"),
                    };
                    fields(value, path, found);
                }
            }
            Value::String(text) => {
                found.insert(path, Cow::Borrowed(text));
            }
            other => {
                found.insert(path, Cow::Owned(other.to_string()));
            }
        }
    }
    let definitions =
        [&scheme.old, &scheme.new].map(|side| side.as_deref().unwrap_or(&Value::Null));
    let [old, new] = definitions.map(|definition| {
        let mut found = IndexMap::new();
        if definition.is_object() {
            fields(definition, String::new(), &mut found);
        }
        found
    });
    if old.is_empty() || new.is_empty() {
        let shown = |definition: &Value, found: &IndexMap<String, Cow<'_, str>>| {
            let fields: Vec<String> = found
                .iter()
                .map(|(path, text)| {
                    let text = cut(text, MAX_SECURITY_CHARS);
                    format!("{} {}", code(path), code(&text))
                })
                .collect();
            match definition {
                Value::Null => "not declared".to_string(),
                _ if found.is_empty() => "no definition".to_string(),
                _ => listed(&fields, ", "),
            }
        };
        let [before, after] = definitions;
        return format!("{} → {}", shown(before, &old), shown(after, &new));
    }
    let paths: IndexSet<&String> = old.keys().chain(new.keys()).collect();
    let changed: Vec<String> = paths
        .into_iter()
        .filter(|path| old.get(*path) != new.get(*path))
        .map(|path| {
            let (old, new) = match (old.get(path), new.get(path)) {
                (Some(old), Some(new)) => {
                    let (old, new) = differing(old, new);
                    (code(&old), code(&new))
                }
                (old, new) => {
                    let shown = |text: Option<&Cow<'_, str>>| {
                        text.map_or_else(
                            || "none".to_string(),
                            |text| code(&cut(text, MAX_SECURITY_CHARS)),
                        )
                    };
                    (shown(old), shown(new))
                }
            };
            format!("{} {old} → {new}", code(path))
        })
        .collect();
    listed(&changed, ", ")
}

/// Two different texts, each from shortly before the first difference when one
/// of them is too long to show.
fn differing(old: &str, new: &str) -> (String, String) {
    /// Characters kept before the difference.
    const CONTEXT: usize = 20;
    let long = |text: &str| text.chars().nth(MAX_SECURITY_CHARS).is_some();
    let common = old.chars().zip(new.chars()).take_while(|(a, b)| a == b);
    let skipped = if long(old) || long(new) {
        common.count().saturating_sub(CONTEXT)
    } else {
        0
    };
    let shown = |text: &str| {
        let rest: String = text.chars().skip(skipped).collect();
        let start = if skipped > 0 { "…" } else { "" };
        format!("{start}{}", cut(&rest, MAX_SECURITY_CHARS))
    };
    (shown(old), shown(new))
}

/// `text` as Markdown code, whose fence is longer than any run of backticks in
/// it (CommonMark §6.1).
fn code(text: &str) -> String {
    if !text.contains('`') {
        return format!("`{text}`");
    }
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    format!("{fence} {text} {fence}")
}

/// A short rendering of a JSON value for the detail column: bare strings,
/// compact JSON for everything else, truncated when long.
fn brief(value: &Value) -> String {
    const MAX_CHARS: usize = 60;
    let text = match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    cut(&text, MAX_CHARS).into_owned()
}

fn display_pointer(pointer: &str) -> &str {
    if pointer.is_empty() { "/" } else { pointer }
}

/// Human wording for one value change, e.g.
/// `` `/properties/pricing` added to `required` `` or
/// `` `/type` changed `string` → `integer` ``.
fn describe_value_change(change: &ValueChange) -> String {
    use ValueChangeKind::{Added, Changed, Removed};

    let pointer = &change.pointer;
    match (locate(pointer), &change.kind) {
        // Written the same on both sides, and reported because what it
        // references could not be compared (`LocalWalk::cut`).
        (_, Changed { old, new }) if old == new => {
            format!("`{pointer}` `{}` not compared", brief(old))
        }
        (Location::RequiredElement, Added(_)) => {
            format!("`{}` added to `required`", required_member_pointer(pointer))
        }
        (Location::RequiredElement, Removed(_)) => {
            format!(
                "`{}` removed from `required`",
                required_member_pointer(pointer)
            )
        }
        (Location::EnumElement, Added(value)) => {
            format!(
                "`{}` value `{}` added",
                parent_pointer(pointer),
                brief(value)
            )
        }
        (Location::EnumElement, Removed(value)) => {
            format!(
                "`{}` value `{}` removed",
                parent_pointer(pointer),
                brief(value)
            )
        }
        (Location::Const, Added(value)) => format!("`const` added `{}`", brief(value)),
        (Location::Const, Removed(value)) => format!("`const` removed `{}`", brief(value)),
        (Location::Const, Changed { old, new }) => {
            format!("`const` changed `{}` → `{}`", brief(old), brief(new))
        }
        (_, Added(value)) if !value.is_object() && !value.is_array() => {
            format!("`{}` added (`{}`)", display_pointer(pointer), brief(value))
        }
        (_, Added(_)) => format!("`{}` added", display_pointer(pointer)),
        (_, Removed(_)) => format!("`{}` removed", display_pointer(pointer)),
        (_, Changed { old, .. }) if pointer.is_empty() && old.is_null() => {
            "schema added".to_string()
        }
        (_, Changed { new, .. }) if pointer.is_empty() && new.is_null() => {
            "schema removed".to_string()
        }
        (_, Changed { old, new }) => format!(
            "`{}` changed `{}` → `{}`",
            display_pointer(pointer),
            brief(old),
            brief(new)
        ),
    }
}

/// `/x/required/name` → `/x/properties/name`: names the property a `required`
/// membership change is about.
pub(super) fn required_member_pointer(pointer: &str) -> String {
    match pointer.rsplit_once('/') {
        Some((set, member)) => {
            let base = set.strip_suffix("/required").unwrap_or(set);
            format!("{base}/properties/{member}")
        }
        None => pointer.to_string(),
    }
}

fn parent_pointer(pointer: &str) -> &str {
    pointer
        .rsplit_once('/')
        .map(|(parent, _)| parent)
        .unwrap_or(pointer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::test_support::{added, changed, removed};
    use serde_json::json;

    // ── rendering helpers ────────────────────────────────────────────────

    #[test]
    fn describe_value_change_wording() {
        assert_eq!(
            describe_value_change(&added("/required/pricing", json!("pricing"))),
            "`/properties/pricing` added to `required`"
        );
        assert_eq!(
            describe_value_change(&removed("/items/required/id", json!("id"))),
            "`/items/properties/id` removed from `required`"
        );
        assert_eq!(
            describe_value_change(&removed(
                "/properties/status/enum/archived",
                json!("archived")
            )),
            "`/properties/status/enum` value `archived` removed"
        );
        assert_eq!(
            describe_value_change(&changed("/type", json!("string"), json!("integer"))),
            "`/type` changed `string` → `integer`"
        );
        assert_eq!(
            describe_value_change(&added("/properties/pricing", json!({"type": "object"}))),
            "`/properties/pricing` added"
        );
        assert_eq!(
            describe_value_change(&added("/minimum", json!(0))),
            "`/minimum` added (`0`)"
        );
        assert_eq!(
            describe_value_change(&changed("", Value::Null, json!({}))),
            "schema added"
        );
    }

    #[test]
    fn signed_delta_formats_sign() {
        assert_eq!(signed_delta(3, 5), "+2");
        assert_eq!(signed_delta(5, 3), "-2");
        assert_eq!(signed_delta(4, 4), "0");
    }

    #[test]
    fn write_diff_with_no_changes_says_so() {
        let diff = SpecDiff {
            old_title: "API".into(),
            old_version: "1".into(),
            new_title: "API".into(),
            new_version: "2".into(),
            changes: Vec::new(),
            unparsed_definitions: Vec::new(),
        };
        let mut buffer = Vec::new();
        write_diff(&mut buffer, &diff, None).unwrap();
        assert_eq!(
            String::from_utf8(buffer).unwrap(),
            "# API Diff: API 1 → 2\n\n**Summary:** No changes.\n"
        );
    }

    #[test]
    fn write_diff_names_unparsed_definitions() {
        let diff = SpecDiff {
            old_title: "API".into(),
            old_version: "1".into(),
            new_title: "API".into(),
            new_version: "2".into(),
            changes: Vec::new(),
            unparsed_definitions: vec![super::super::UnparsedDefinition {
                old: false,
                name: "Bad".into(),
                error: "invalid type".into(),
            }],
        };
        let mut buffer = Vec::new();
        write_diff(&mut buffer, &diff, None).unwrap();
        assert_eq!(
            String::from_utf8(buffer).unwrap(),
            "# API Diff: API 1 → 2\n\n> **Warning:** `/definitions/Bad` in the new spec is not \
             a valid schema (invalid type); it was compared as written.\n\n\
             **Summary:** No changes.\n"
        );
    }

    #[test]
    fn write_diff_shows_both_titles_when_they_differ() {
        let diff = SpecDiff {
            old_title: "Old".into(),
            old_version: "1".into(),
            new_title: "New".into(),
            new_version: "2".into(),
            changes: Vec::new(),
            unparsed_definitions: Vec::new(),
        };
        let mut buffer = Vec::new();
        write_diff(&mut buffer, &diff, None).unwrap();
        assert!(
            String::from_utf8(buffer)
                .unwrap()
                .starts_with("# API Diff: Old → New 1 → 2\n")
        );
    }
}
