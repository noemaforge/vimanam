//! Accept-file loading, validation, matching and strict policy for `diff`.
//!
//! Accept files are CLI-only (`--accept FILE`, default `.vimanam/accept.toml`
//! from the process current working directory) and are parsed with the optional
//! `toml` dependency enabled by the `cli` feature.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use super::config::{DiffArgs, DiffFormatArg};
use super::removal_policy::CalendarDate;
use crate::contract::json::{JsonWarning, Summary};
use crate::contract::{Change, NativeLocation, Severity};
use crate::diff::json::{AcceptedSummary, JsonChange, JsonDiff as V1JsonDiff, JsonSeverity};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAcceptFile {
    #[serde(default)]
    accept: Vec<RawEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    id: String,
    reason: String,
    expires: Option<String>,
    path: Option<String>,
    coordinate: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) struct AcceptEntry {
    pub id: String,
    pub reason: String,
    pub expires: Option<CalendarDate>,
    pub expires_text: Option<String>,
    pub path: Option<String>,
    pub coordinate: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) struct AcceptWarning {
    pub code: &'static str,
    pub id: String,
    pub message: String,
}

impl AcceptWarning {
    fn json_warning(&self) -> JsonWarning {
        JsonWarning {
            code: self.code.into(),
            spec: "accept".into(),
            pointer: self.id.clone(),
            message: self.message.clone(),
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct AcceptOutcome {
    pub warnings: Vec<AcceptWarning>,
    pub expired: usize,
    pub stale: usize,
    pub scope_mismatch: usize,
}

impl AcceptOutcome {
    pub(super) fn messages(&self) -> Vec<String> {
        self.warnings
            .iter()
            .map(|warning| warning.message.clone())
            .collect()
    }

    pub(super) fn did_not_apply(&self) -> usize {
        self.expired + self.stale + self.scope_mismatch
    }

    pub(super) fn push_json_warnings(&self, warnings: &mut Vec<JsonWarning>) {
        warnings.extend(self.warnings.iter().map(AcceptWarning::json_warning));
    }

    pub(super) fn emit_notices(&self, notice: &mut dyn FnMut(&str)) {
        for warning in &self.warnings {
            notice(&format!("vimanam: warning: {}", warning.message));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Namespace {
    V1,
    V2,
}

fn entry_namespace(id: &str) -> Namespace {
    if id.starts_with("vc1_") {
        Namespace::V1
    } else {
        Namespace::V2
    }
}

fn active_namespace(args: &DiffArgs) -> Namespace {
    if args.format == DiffFormatArg::Json && args.contract == 1 {
        Namespace::V1
    } else {
        Namespace::V2
    }
}

fn valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 68
        && (id.starts_with("vc1_") || id.starts_with("vc2_"))
        && bytes[4..]
            .iter()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) struct AcceptSet {
    entries: Vec<AcceptEntry>,
}

impl AcceptSet {
    pub(super) fn load(args: &DiffArgs) -> Result<Self> {
        let mut entries = Vec::new();
        let mut seen: HashMap<String, (PathBuf, usize)> = HashMap::new();
        if args.accept.is_empty() {
            let cwd = std::env::current_dir()
                .context("Failed to determine current directory for default accept file")?;
            let default = cwd.join(".vimanam").join("accept.toml");
            match default.try_exists() {
                Ok(true) => load_file(&default, &mut entries, &mut seen)?,
                Ok(false) => {}
                Err(_) => load_file(&default, &mut entries, &mut seen)?,
            }
        } else {
            for path in &args.accept {
                load_file(path, &mut entries, &mut seen)?;
            }
        }
        Ok(Self { entries })
    }

    fn evaluation_ordinal(&self, active: Namespace, args: &DiffArgs) -> Result<Option<u32>> {
        let needs_date = self
            .entries
            .iter()
            .any(|entry| entry_namespace(&entry.id) == active && entry.expires.is_some());
        if !needs_date {
            return Ok(None);
        }
        if let Some(date) = args.evaluation_date {
            return Ok(Some(date.ordinal()));
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .context("System time is before the Unix epoch; cannot evaluate accept expiry")?;
        Ok(Some(utc_ordinal_from_unix_days(now.as_secs() / 86_400)?))
    }

    pub(super) fn apply_v2(
        &self,
        changes: &mut [Change],
        summary: &mut Summary,
        args: &DiffArgs,
    ) -> Result<AcceptOutcome> {
        let active = active_namespace(args);
        if active != Namespace::V2 {
            return Ok(AcceptOutcome::default());
        }
        let evaluation = self.evaluation_ordinal(active, args)?;
        let mut outcome = AcceptOutcome::default();
        for entry in &self.entries {
            if entry_namespace(&entry.id) != active {
                continue;
            }
            if expired(entry, evaluation, &mut outcome) {
                continue;
            }
            let matched: Vec<usize> = changes
                .iter()
                .enumerate()
                .filter(|(_, change)| change.id == entry.id)
                .map(|(index, _)| index)
                .collect();
            if matched.is_empty() {
                stale(entry, &mut outcome);
                continue;
            }
            let scoped: Vec<usize> = matched
                .into_iter()
                .filter(|&index| v2_scope_matches(&changes[index], entry))
                .collect();
            if scoped.is_empty() {
                scope_mismatch(entry, &mut outcome);
                continue;
            }
            for index in scoped {
                let change = &mut changes[index];
                change.accepted = true;
                change.accept_reason = Some(entry.reason.clone());
            }
        }
        recompute_accepted(summary, changes);
        Ok(outcome)
    }

    pub(super) fn apply_v1(
        &self,
        document: &mut V1JsonDiff,
        args: &DiffArgs,
    ) -> Result<AcceptOutcome> {
        let active = active_namespace(args);
        if active != Namespace::V1 {
            return Ok(AcceptOutcome::default());
        }
        let evaluation = self.evaluation_ordinal(active, args)?;
        let mut outcome = AcceptOutcome::default();
        for entry in &self.entries {
            if entry_namespace(&entry.id) != active {
                continue;
            }
            if expired(entry, evaluation, &mut outcome) {
                continue;
            }
            let matched: Vec<usize> = document
                .changes
                .iter()
                .enumerate()
                .filter(|(_, change)| change.id == entry.id)
                .map(|(index, _)| index)
                .collect();
            if matched.is_empty() {
                stale(entry, &mut outcome);
                continue;
            }
            let scoped: Vec<usize> = matched
                .into_iter()
                .filter(|&index| v1_scope_matches(&document.changes[index], entry))
                .collect();
            if scoped.is_empty() {
                scope_mismatch(entry, &mut outcome);
                continue;
            }
            for index in scoped {
                let change = &mut document.changes[index];
                change.accepted = true;
                change.accept_reason = Some(entry.reason.clone());
            }
        }
        recompute_accepted_v1(&mut document.summary, &document.changes);
        Ok(outcome)
    }
}

fn load_file(
    path: &Path,
    entries: &mut Vec<AcceptEntry>,
    seen: &mut HashMap<String, (PathBuf, usize)>,
) -> Result<()> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read accept file: {}", path.display()))?;
    let raw: RawAcceptFile = toml::from_str(&text)
        .with_context(|| format!("Failed to parse accept file: {}", path.display()))?;
    for (index, entry) in raw.accept.into_iter().enumerate() {
        let number = index + 1;
        if !valid_id(&entry.id) {
            bail!(
                "Invalid accept entry {number} in {}: id must be vc1_ or vc2_ followed by 64 lowercase hex digits",
                path.display()
            );
        }
        if entry.reason.trim().is_empty() {
            bail!(
                "Invalid accept entry {number} in {}: reason must not be empty",
                path.display()
            );
        }
        let expires = match entry.expires.as_deref() {
            Some(text) => Some(CalendarDate::parse(text).map_err(|message| {
                anyhow::anyhow!(
                    "Invalid accept entry {number} in {}: expires {text:?}: {message}",
                    path.display()
                )
            })?),
            None => None,
        };
        if entry
            .path
            .as_deref()
            .is_some_and(|path| path.trim().is_empty())
        {
            bail!(
                "Invalid accept entry {number} in {}: path must not be empty",
                path.display()
            );
        }
        if entry
            .coordinate
            .as_deref()
            .is_some_and(|coordinate| coordinate.trim().is_empty())
        {
            bail!(
                "Invalid accept entry {number} in {}: coordinate must not be empty",
                path.display()
            );
        }
        if let Some((first_path, first_number)) = seen.get(&entry.id) {
            bail!(
                "Duplicate accept entry id {} in {} (entry {number}; first defined in {} entry {first_number})",
                entry.id,
                path.display(),
                first_path.display()
            );
        }
        seen.insert(entry.id.clone(), (path.to_path_buf(), number));
        entries.push(AcceptEntry {
            id: entry.id,
            reason: entry.reason,
            expires,
            expires_text: entry.expires,
            path: entry.path,
            coordinate: entry.coordinate,
        });
    }
    Ok(())
}

/// Converts Unix days since 1970-01-01 to the `CalendarDate` ordinal (1970-01-01
/// is ordinal 719163).
pub(super) fn utc_ordinal_from_unix_days(unix_days: u64) -> Result<u32> {
    unix_days
        .checked_add(719_163)
        .and_then(|value| u32::try_from(value).ok())
        .context("System date is out of range for accept entry expiry")
}

fn expired(entry: &AcceptEntry, evaluation: Option<u32>, outcome: &mut AcceptOutcome) -> bool {
    let (Some(expires), Some(evaluation)) = (entry.expires, evaluation) else {
        return false;
    };
    if evaluation <= expires.ordinal() {
        return false;
    }
    let expires_text = entry.expires_text.as_deref().unwrap_or_default();
    let today = CalendarDate::from_ordinal(evaluation).format();
    outcome.expired += 1;
    outcome.warnings.push(AcceptWarning {
        code: "accept_expired",
        id: entry.id.clone(),
        message: format!(
            "accept entry {} expired on {expires_text} (evaluation date {today}); it was not applied",
            entry.id
        ),
    });
    true
}

fn stale(entry: &AcceptEntry, outcome: &mut AcceptOutcome) {
    outcome.stale += 1;
    outcome.warnings.push(AcceptWarning {
        code: "accept_stale",
        id: entry.id.clone(),
        message: format!("accept entry {} matches no change; it is stale", entry.id),
    });
}

fn scope_mismatch(entry: &AcceptEntry, outcome: &mut AcceptOutcome) {
    outcome.scope_mismatch += 1;
    outcome.warnings.push(AcceptWarning {
        code: "accept_scope_mismatch",
        id: entry.id.clone(),
        message: format!(
            "accept entry {} matches a change but its path/coordinate does not match; it was not applied",
            entry.id
        ),
    });
}

fn v2_scope_matches(change: &Change, entry: &AcceptEntry) -> bool {
    if let Some(path) = &entry.path
        && !matches!(
            &change.native,
            NativeLocation::Openapi {
                method: Some(method),
                path: Some(change_path),
                ..
            } if format!("{method} {change_path}") == *path
        )
    {
        return false;
    }
    if let Some(coordinate) = &entry.coordinate
        && !match &change.native {
            NativeLocation::Openapi { pointer, .. } => !pointer.is_empty() && pointer == coordinate,
            NativeLocation::Graphql { coordinate: value } => value == coordinate,
            NativeLocation::Protobuf { full_name, .. } => full_name == coordinate,
        }
    {
        return false;
    }
    true
}

fn v1_scope_matches(change: &JsonChange, entry: &AcceptEntry) -> bool {
    if entry.coordinate.is_some() {
        return false;
    }
    if let Some(path) = &entry.path {
        return format!("{} {}", change.endpoint.method, change.endpoint.path) == *path;
    }
    true
}

fn recompute_accepted(summary: &mut Summary, changes: &[Change]) {
    let mut accepted = AcceptedSummary::default();
    for change in changes.iter().filter(|change| change.accepted) {
        match change.severity {
            Severity::Breaking => accepted.breaking += 1,
            Severity::NonBreaking => accepted.non_breaking += 1,
            Severity::Review => accepted.review += 1,
        }
    }
    summary.accepted = accepted;
}

fn recompute_accepted_v1(summary: &mut crate::diff::json::JsonSummary, changes: &[JsonChange]) {
    let mut accepted = AcceptedSummary::default();
    for change in changes.iter().filter(|change| change.accepted) {
        match change.severity {
            JsonSeverity::Breaking => accepted.breaking += 1,
            JsonSeverity::NonBreaking => accepted.non_breaking += 1,
            JsonSeverity::Review => accepted.review += 1,
        }
    }
    summary.accepted = accepted;
}

pub(super) fn finish_strict(args: &DiffArgs, outcome: &AcceptOutcome) -> Result<()> {
    if args.strict_accept && outcome.did_not_apply() > 0 {
        bail!(
            "--strict-accept: {} accept entries did not apply (expired {}, stale {}, scope mismatch {})",
            outcome.did_not_apply(),
            outcome.expired,
            outcome.stale,
            outcome.scope_mismatch
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_ordinal_from_unix_days_known_dates() {
        // 1970-01-01 is the CalendarDate ordinal 719163.
        assert_eq!(utc_ordinal_from_unix_days(0).unwrap(), 719_163);
        assert_eq!(utc_ordinal_from_unix_days(365).unwrap(), 719_528);
        assert_eq!(
            CalendarDate::parse("1970-01-01").unwrap().ordinal(),
            719_163
        );
        assert_eq!(
            CalendarDate::parse("2024-02-29").unwrap().ordinal(),
            utc_ordinal_from_unix_days(19_782).unwrap()
        );
    }

    #[test]
    fn calendar_date_format_round_trips() {
        for text in [
            "0001-01-01",
            "1970-01-01",
            "2024-02-29",
            "2027-03-01",
            "9999-12-31",
        ] {
            let date = CalendarDate::parse(text).unwrap();
            assert_eq!(date.format(), text);
        }
    }
}
