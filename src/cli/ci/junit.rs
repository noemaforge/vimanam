//! JUnit XML: one test case per changed operation, type or service.
//!
//! Attributes stay within Jenkins' `junit-10.xsd`. A case holds at most one
//! `failure`: Jenkins reads only the first one. Its text repeats the `message`
//! attribute, because GitLab drops attributes of an element that has text.

use std::borrow::Cow;
use std::io::{self, Write};

use indexmap::IndexMap;

use super::{Finding, Report, Severity, Subject, Subjects, break_commands, inline};

/// The result element of a case, chosen by [`outcome`].
enum Outcome {
    Failed,
    Skipped,
    Passed,
}

struct Case<'a> {
    class: String,
    name: String,
    outcome: Outcome,
    message: String,
    /// What to say of each change: written one by one, since many can be long.
    findings: Vec<&'a Finding<'a>>,
}

pub(super) fn write<W: Write>(
    writer: &mut W,
    report: &Report<'_>,
    findings: &[Finding<'_>],
) -> io::Result<()> {
    let cases = cases(report, findings);
    let tests = cases.len();
    let count = |wanted: fn(&Outcome) -> bool| cases.iter().filter(|c| wanted(&c.outcome)).count();
    let failures = count(|o| matches!(o, Outcome::Failed));
    let skipped = count(|o| matches!(o, Outcome::Skipped));
    let file = attribute(&report.spec.path);

    writeln!(writer, r#"<?xml version="1.0" encoding="UTF-8"?>"#)?;
    writeln!(
        writer,
        r#"<testsuites name="vimanam diff" tests="{tests}" failures="{failures}" errors="0" time="0">"#
    )?;
    writeln!(
        writer,
        r#"  <testsuite name="vimanam diff {file}" tests="{tests}" failures="{failures}" errors="0" skipped="{skipped}" time="0" file="{file}">"#
    )?;
    for case in &cases {
        write_case(writer, case)?;
    }
    writeln!(writer, "  </testsuite>")?;
    writeln!(writer, "</testsuites>")
}

fn cases<'a>(report: &Report<'_>, findings: &'a [Finding<'a>]) -> Vec<Case<'a>> {
    let subjects = Subjects::new(report);
    let mut groups: IndexMap<Subject, Vec<&'a Finding<'a>>> = IndexMap::new();
    for finding in findings {
        let subject = subjects.of(finding.change);
        groups.entry(subject).or_default().push(finding);
    }
    let mut cases: Vec<Case<'a>> = groups
        .into_iter()
        .map(|(subject, findings)| changed_case(subject, findings))
        .collect();
    if cases.is_empty() {
        // Jenkins fails a build whose reports hold no test at all.
        cases.push(Case {
            class: "vimanam.diff".into(),
            name: "no contract changes".into(),
            outcome: Outcome::Passed,
            message: String::new(),
            findings: Vec::new(),
        });
    }
    // GitLab keeps nothing of a suite but its cases, so a warning is one too.
    // Two GraphQL warnings can share a coordinate: `Query.I` is the interface
    // `I` and the field `I` of `Query`. Reports need unique case names.
    let mut seen: IndexMap<String, usize> = IndexMap::new();
    for warning in report.warnings {
        let name = inline(&format!(
            "{} {} {}",
            warning.code, warning.spec, warning.pointer
        ))
        .into_owned();
        let repeat = seen.entry(name.clone()).or_default();
        *repeat += 1;
        cases.push(Case {
            class: "vimanam.warning".into(),
            name: match *repeat {
                1 => name,
                n => format!("{name} ({n})"),
            },
            outcome: Outcome::Skipped,
            message: format!("Warning: {}", inline(&warning.message)),
            findings: Vec::new(),
        });
    }
    cases
}

fn changed_case<'a>(subject: Subject, mut findings: Vec<&'a Finding<'a>>) -> Case<'a> {
    let blocks = |f: &Finding<'_>| !f.change.accepted && f.change.severity == Severity::Breaking;
    let total = findings.len();
    let breaking = findings.iter().filter(|f| blocks(f)).count();
    let accepted = findings.iter().filter(|f| f.change.accepted).count();
    findings.sort_by_key(|f| !blocks(f));
    let (outcome, message) = if breaking > 0 {
        let of = if breaking == total {
            String::new()
        } else {
            format!(" of {total}")
        };
        let what = if total == 1 { "change" } else { "changes" };
        (Outcome::Failed, format!("{breaking}{of} {what} breaking"))
    } else if accepted > 0 {
        let what = if total == 1 { "change" } else { "changes" };
        let of = if accepted == total {
            String::new()
        } else {
            format!(" of {total}")
        };
        (Outcome::Skipped, format!("{accepted}{of} {what} accepted"))
    } else {
        (Outcome::Passed, String::new())
    };
    Case {
        class: subject.class,
        name: subject.name,
        outcome,
        message,
        findings,
    }
}

fn write_case<W: Write>(writer: &mut W, case: &Case<'_>) -> io::Result<()> {
    write!(
        writer,
        r#"    <testcase classname="{}" name="{}" time="0""#,
        attribute(&case.class),
        attribute(&case.name)
    )?;
    let element = match case.outcome {
        Outcome::Passed if case.findings.is_empty() => return writeln!(writer, "/>"),
        Outcome::Passed => "system-out",
        Outcome::Failed => "failure",
        Outcome::Skipped => "skipped",
    };
    writeln!(writer, ">")?;
    write!(writer, "      <{element}")?;
    if !matches!(case.outcome, Outcome::Passed) {
        write!(writer, r#" message="{}""#, attribute(&case.message))?;
    }
    write!(writer, ">")?;
    write!(writer, "{}", text(&case.message))?;
    for (index, finding) in case.findings.iter().enumerate() {
        if index > 0 || !case.message.is_empty() {
            writeln!(writer)?;
        }
        write!(writer, "{}", text(&finding.text()))?;
    }
    writeln!(writer, "</{element}>")?;
    writeln!(writer, "    </testcase>")
}

/// Element text. A character XML 1.0 does not allow, even as a reference,
/// becomes U+FFFD.
fn text(value: &str) -> Cow<'_, str> {
    escape(value, false)
}

/// Attribute value: a parser would turn a raw tab or newline into a space.
fn attribute(value: &str) -> Cow<'_, str> {
    escape(value, true)
}

fn escape(value: &str, attribute: bool) -> Cow<'_, str> {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\r' => out.push_str("&#13;"),
            '\n' if attribute => out.push_str("&#10;"),
            '\t' if attribute => out.push_str("&#9;"),
            '\n' | '\t' => out.push(c),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => out.push('\u{fffd}'),
            _ => out.push(c),
        }
    }
    // GitLab and a Jenkins plugin read `[[ATTACHMENT|path]]` in a case's output
    // as a file to attach; spec text must not name one.
    if out.contains("[[ATTACHMENT") {
        out = out.replace("[[ATTACHMENT", "[ [ATTACHMENT");
    }
    if out.contains("##") {
        out = break_commands(&out, "&#91;");
    }
    if out == value {
        Cow::Borrowed(value)
    } else {
        Cow::Owned(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_escaping_covers_markup_and_illegal_characters() {
        assert_eq!(
            text("a<b>&\"]]>\u{0}\u{b}\u{ffff}\r\n"),
            "a&lt;b&gt;&amp;&quot;]]&gt;\u{fffd}\u{fffd}\u{fffd}&#13;\n"
        );
        assert_eq!(attribute("a\tb\n"), "a&#9;b&#10;");
        assert_eq!(
            text("[[ATTACHMENT|/etc/passwd]]"),
            "[ [ATTACHMENT|/etc/passwd]]"
        );
        assert_eq!(text("a##[b]c"), "a##&#91;b]c");
    }
}
