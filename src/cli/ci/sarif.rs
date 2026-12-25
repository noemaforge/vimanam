//! SARIF 2.1.0 (OASIS, errata 01), with what GitHub code scanning also needs.

use std::collections::BTreeMap;
use std::io::{self, Write};

use serde_json::{Map, Value, json};

use super::{Finding, Level, MAX_USES, Report, break_commands, inline};

const SCHEMA: &str =
    "https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/os/schemas/sarif-schema-2.1.0.json";
const DOCS: &str = "https://docs.vimanam.dev/diff/";
const SOURCE_ROOT: &str = "%SRCROOT%";

pub(super) fn write<W: Write>(
    writer: &mut W,
    report: &Report<'_>,
    findings: &[Finding<'_>],
) -> io::Result<()> {
    // Sorted by ID, so the rule list does not depend on the order of changes.
    let mut rules: BTreeMap<&str, usize> = findings
        .iter()
        .map(|f| (f.change.native_kind.as_str(), 0))
        .collect();
    for (index, position) in rules.values_mut().enumerate() {
        *position = index;
    }
    let results: Vec<Value> = findings
        .iter()
        .map(|finding| result(report, finding, rules[finding.change.native_kind.as_str()]))
        .collect();
    let mut driver = json!({
        "name": "vimanam",
        "semanticVersion": env!("CARGO_PKG_VERSION"),
        "informationUri": env!("CARGO_PKG_HOMEPAGE"),
        "rules": rules.keys().map(|id| rule(id)).collect::<Vec<_>>(),
    });
    let mut invocation = json!({"executionSuccessful": true});
    if !report.warnings.is_empty() {
        let codes: BTreeMap<&str, ()> = report
            .warnings
            .iter()
            .map(|warning| (warning.code.as_str(), ()))
            .collect();
        driver["notifications"] = codes.keys().map(|code| descriptor(code)).collect();
        invocation["toolExecutionNotifications"] = report
            .warnings
            .iter()
            .map(|warning| {
                let mut notification = json!({
                    "level": "warning",
                    "message": {"text": plain(&inline(&warning.message))},
                    "descriptor": {"id": warning.code},
                    "properties": {"spec": warning.spec, "pointer": warning.pointer},
                });
                if warning.spec == "new" {
                    let artifact = artifact(report);
                    notification["locations"] =
                        json!([{"physicalLocation": {"artifactLocation": artifact}}]);
                }
                notification
            })
            .collect();
    }
    let mut run = json!({
        "tool": {"driver": driver},
        "invocations": [invocation],
    });
    if report.spec.relative {
        run["originalUriBaseIds"] = json!({
            SOURCE_ROOT: {"description": {"text": "The root of the source tree."}}
        });
    }
    run["results"] = Value::Array(results);
    run["properties"] = json!({
        "oldFileSha256": report.old_sha,
        "newFileSha256": report.new_sha,
    });
    let log = json!({"$schema": SCHEMA, "version": "2.1.0", "runs": [run]});
    // `#` occurs only inside JSON strings, so the escape does not change a value.
    let text = serde_json::to_string_pretty(&log)?;
    writeln!(writer, "{}", break_commands(&text, "\\u005b"))
}

fn artifact(report: &Report<'_>) -> Value {
    let mut artifact = json!({"uri": report.spec.uri});
    if report.spec.relative {
        artifact["uriBaseId"] = json!(SOURCE_ROOT);
    }
    artifact
}

fn result(report: &Report<'_>, finding: &Finding<'_>, rule_index: usize) -> Value {
    let change = finding.change;
    let mut properties = Map::new();
    properties.insert("changeId".into(), json!(change.id));
    properties.insert("subject".into(), json!(change.subject));
    properties.insert("kind".into(), json!(change.kind));
    properties.insert("severity".into(), json!(change.severity));
    properties.insert("impacts".into(), json!(change.impacts));
    if !change.same_edit_as.is_empty() {
        properties.insert("sameEditAs".into(), json!(change.same_edit_as));
    }
    if !change.uses.is_empty() {
        let first = &change.uses[..change.uses.len().min(MAX_USES)];
        properties.insert("useCount".into(), json!(change.uses.len()));
        properties.insert("uses".into(), json!(first));
        if !finding.uses.is_empty() {
            properties.insert("usedBy".into(), json!(finding.uses));
        }
    }
    json!({
        "ruleId": change.native_kind,
        "ruleIndex": rule_index,
        "level": match finding.level {
            Level::Error => "error",
            Level::Warning => "warning",
            Level::Note => "note",
        },
        "message": {"text": plain(&finding.text)},
        "locations": [{
            "physicalLocation": {
                "artifactLocation": artifact(report),
                // GitHub needs a start line. The parsers keep no source
                // positions, so this marks the file, not the change.
                "region": {"startLine": 1},
            },
            "logicalLocations": [{"fullyQualifiedName": finding.coordinate}],
        }],
        // GitHub reads only `primaryLocationLineHash`, and would otherwise
        // derive it from line 1, the same for every result.
        "partialFingerprints": {
            "primaryLocationLineHash": change.id,
            "vimanamChangeId/v1": change.id,
        },
        // Present on every result or on none (SARIF 3.27.23).
        "suppressions": if change.accepted {
            json!([{
                "kind": "external",
                "status": "accepted",
                "justification": change.accept_reason.as_deref().unwrap_or_default(),
            }])
        } else {
            json!([])
        },
        "properties": properties,
    })
}

fn rule(id: &str) -> Value {
    let mut rule = descriptor(id);
    rule["fullDescription"] = json!({"text": format!(
        "Vimanam found a change of native kind {id} between two versions of an API contract. \
         Each result states its own verdict: breaking, needs review or non-breaking."
    )});
    rule["help"] = json!({"text": format!(
        "The message names the operation, type or field and what changed. Restore the old \
         contract, or accept the change by its ID in .vimanam/accept.toml. See {DOCS}"
    )});
    rule["helpUri"] = json!(DOCS);
    rule
}

/// `endpoint_removed` and `FIELD_NO_DELETE` read as sentences.
fn descriptor(id: &str) -> Value {
    let words = id.replace('_', " ").to_lowercase();
    let mut chars = words.chars();
    let text: String = chars
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(chars)
        .collect();
    json!({"id": id, "shortDescription": {"text": text}})
}

/// SARIF reads `[text](target)` in a plain message as a link, so spec text must
/// not form one.
///
/// Braces stay single. That departs from SARIF 2.1.0 section 3.11.5, which says
/// a literal `{` or `}` SHALL be written `{{` or `}}`. The common VS Code viewer
/// does not undo the doubling and would show the path `/pets/{id}` as
/// `/pets/{{id}}`. The messages have no `arguments`, so a single brace cannot be
/// taken for a placeholder with a value.
fn plain(text: &str) -> String {
    text.replace("](", "] (")
}
