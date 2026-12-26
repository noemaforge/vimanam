//! GitHub Actions workflow commands: `::error file=F,title=T::MESSAGE`.
//!
//! Only `file` is given: the parsers keep no source positions, and GitHub puts an
//! annotation without a `line` on line 1.

use std::io::{self, Write};

use super::{Finding, Level, Report, Severity, inline};
use crate::contract::json::JsonWarning;

pub(super) fn write<W: Write>(
    writer: &mut W,
    report: &Report<'_>,
    findings: &[Finding<'_>],
) -> io::Result<()> {
    // The runner keeps the first ten annotations of each type in a step, so what
    // blocks comes first, and a fact that repeats another one's edit comes after the rest.
    let at = |level: Level| {
        let mut found: Vec<_> = findings.iter().filter(|f| f.level == level).collect();
        found.sort_by_key(|f| !f.change.same_edit_as.is_empty());
        found
    };
    let file = Some(report.spec.path.as_str());
    for finding in at(Level::Error) {
        command(writer, "error", file, &finding.title, &finding.text())?;
    }
    let (accept, input): (Vec<_>, Vec<_>) = report.warnings.iter().partition(|w| is_accept(w));
    for warning in input {
        // The old spec is not in the checkout, so only the new one is linked.
        let file = file.filter(|_| warning.spec == "new");
        command(writer, "warning", file, "Input warning", &warning.message)?;
    }
    for finding in at(Level::Warning) {
        command(writer, "warning", file, &finding.title, &finding.text())?;
    }
    for warning in accept {
        let title = "Accept file warning";
        command(writer, "warning", None, title, &warning.message)?;
    }
    for finding in at(Level::Note) {
        if finding.change.accepted && finding.change.severity != Severity::NonBreaking {
            command(writer, "notice", file, &finding.title, &finding.text())?;
        }
    }
    summary(writer, findings)
}

fn is_accept(warning: &JsonWarning) -> bool {
    warning.spec == "accept"
}

/// A plain log line, so the changes that got no annotation are still counted.
fn summary<W: Write>(writer: &mut W, findings: &[Finding<'_>]) -> io::Result<()> {
    if findings.is_empty() {
        return writeln!(writer, "vimanam: no contract changes");
    }
    let count = |severity| {
        findings
            .iter()
            .filter(|f| !f.change.accepted && f.change.severity == severity)
            .count()
    };
    writeln!(
        writer,
        "vimanam: {} breaking, {} to review, {} non-breaking (not annotated), {} accepted",
        count(Severity::Breaking),
        count(Severity::Review),
        count(Severity::NonBreaking),
        findings.iter().filter(|f| f.change.accepted).count(),
    )
}

fn command<W: Write>(
    writer: &mut W,
    name: &str,
    file: Option<&str>,
    title: &str,
    message: &str,
) -> io::Result<()> {
    write!(writer, "::{name} ")?;
    if let Some(file) = file {
        write!(writer, "file={},", escape_property(file))?;
    }
    writeln!(
        writer,
        "title={}::{}",
        escape_property(title),
        escape_data(&inline(message))
    )
}

/// Message escaping, as `@actions/core` does it. `%` goes first.
fn escape_data(text: &str) -> String {
    text.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// Property values also end at `:` or `,`.
fn escape_property(text: &str) -> String {
    escape_data(text).replace(':', "%3A").replace(',', "%2C")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_cannot_be_ended_or_followed_by_another() {
        let mut out = Vec::new();
        command(
            &mut out,
            "error",
            Some("a,line=9::x\n::notice::y%0A.json"),
            "t: 1,2",
            "100%\r\n::stop-commands::z",
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "::error file=a%2Cline=9%3A%3Ax%0A%3A%3Anotice%3A%3Ay%250A.json,title=t%3A 1%2C2::100%25\\r\\n::stop-commands::z\n"
        );
    }
}
