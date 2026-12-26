//! SARIF 2.1.0 (OASIS, errata 01), with what GitHub code scanning also needs.

use std::collections::BTreeMap;
use std::io::{self, Write};

use serde::{Serialize, Serializer};
use serde_json::{Map, Value, json};

use super::{Finding, Level, MAX_USES, Report, break_commands, inline};

const SCHEMA: &str =
    "https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/os/schemas/sarif-schema-2.1.0.json";
const DOCS: &str = "https://docs.vimanam.dev/diff/";
const SOURCE_ROOT: &str = "%SRCROOT%";

#[derive(Serialize)]
struct Log<'a> {
    #[serde(rename = "$schema")]
    schema: &'static str,
    version: &'static str,
    runs: [Run<'a>; 1],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Run<'a> {
    tool: Value,
    invocations: [Value; 1],
    #[serde(skip_serializing_if = "Option::is_none")]
    original_uri_base_ids: Option<Value>,
    results: Results<'a>,
    properties: Value,
}

/// Builds each result only while it is written: a large diff has thousands,
/// and each one as a [`Value`] takes many times the space of its text.
struct Results<'a> {
    report: &'a Report<'a>,
    findings: &'a [Finding<'a>],
    rules: &'a BTreeMap<&'a str, usize>,
}

impl Serialize for Results<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.findings.iter().map(|finding| {
            let rule_index = self.rules[finding.change.native_kind.as_str()];
            result(self.report, finding, rule_index)
        }))
    }
}

/// Applies [`break_commands`] to each complete line written to it.
struct CommandBreaker<'a, W> {
    inner: &'a mut W,
    line: Vec<u8>,
}

impl<W: Write> Write for CommandBreaker<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        for part in bytes.split_inclusive(|&byte| byte == b'\n') {
            self.line.extend_from_slice(part);
            if part.ends_with(b"\n") {
                let line = std::str::from_utf8(&self.line).map_err(io::Error::other)?;
                // `#` occurs only inside JSON strings, so the escape does not
                // change a value.
                let line = break_commands(line, "\\u005b");
                self.inner.write_all(line.as_bytes())?;
                self.line.clear();
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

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
    let log = Log {
        schema: SCHEMA,
        version: "2.1.0",
        runs: [Run {
            tool: json!({"driver": driver}),
            invocations: [invocation],
            original_uri_base_ids: report.spec.relative.then(|| {
                json!({
                    SOURCE_ROOT: {"description": {"text": "The root of the source tree."}}
                })
            }),
            results: Results {
                report,
                findings,
                rules: &rules,
            },
            properties: json!({
                "oldFileSha256": report.old_sha,
                "newFileSha256": report.new_sha,
            }),
        }],
    };
    let mut writer = CommandBreaker {
        inner: writer,
        line: Vec::new(),
    };
    serde_json::to_writer_pretty(&mut writer, &log)?;
    writeln!(writer)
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
        "message": {"text": plain(&finding.text())},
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_split_over_two_writes_is_broken_up() {
        let mut out = Vec::new();
        let mut writer = CommandBreaker {
            inner: &mut out,
            line: Vec::new(),
        };
        for part in ["\"a#", "#", "[b]\"\n\"##vso", "[c]\"\n"] {
            writer.write_all(part.as_bytes()).unwrap();
        }
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "\"a##\\u005bb]\"\n\"##vso\\u005bc]\"\n"
        );
    }
}
