//! `vimanam history` (#246): dated breaking-change timeline across Git refs.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufWriter, Write};
use std::num::NonZeroU32;
use std::path::PathBuf;

use anyhow::{Context, Result, bail, ensure};
use indexmap::IndexMap;
use serde::Serialize;

use super::config::{BreakingArg, DiffFormatArg, HistoryArgs};
use super::diff_inputs::{self, Input};
use super::removal_policy::{CalendarDate, Notice, OpenApiEvidence};
use crate::contract::json::{JsonDiff, Summary, summarize_changes};
use crate::contract::{self, Change, Contract, DiffOptions, Severity};
use crate::diff;
use crate::diff::json::JsonGenerator;
use crate::gitrefs::{FollowOutcome, MaterializedSpec, Repository};
use crate::markdown;
use crate::models::{ApiDocumentation, DetailLevel, DocConfig};
use crate::resolve::PairResolver;

#[cfg(test)]
static PARSE_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpecFormat {
    OpenApi,
    Protobuf,
    Graphql,
}

impl SpecFormat {
    fn as_str(self) -> &'static str {
        match self {
            SpecFormat::OpenApi => "openapi",
            SpecFormat::Protobuf => "protobuf",
            SpecFormat::Graphql => "graphql",
        }
    }
}

#[derive(Debug, Clone)]
struct StepError {
    code: &'static str,
    message: String,
}

impl StepError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone)]
struct PointMeta {
    reference: String,
    commit: String,
    time: i64,
    date_ordinal: u32,
    date_text: String,
}

struct PointMaterial {
    meta: PointMeta,
    path: Option<PathBuf>,
    sha256: Option<String>,
    input: Option<Input>,
    format: Option<SpecFormat>,
    error: Option<StepError>,
    lifetime_break: bool,
    endpoints: Option<usize>,
    estimated_tokens: Option<usize>,
}

enum ParsedSpec {
    OpenApi {
        unfiltered: Box<ApiDocumentation>,
        usage: diff::UsageCache,
        evidence: Option<OpenApiEvidence>,
    },
    Protobuf(contract::protobuf::Document),
    Graphql(contract::graphql::Document),
}

struct PairResult {
    changes: Vec<Change>,
    old_contract: Contract,
    new_contract: Contract,
    /// Names of the definitions compared as written on each side (OpenAPI).
    old_unparsed: Vec<String>,
    new_unparsed: Vec<String>,
    /// Security schemes that could not be compared (OpenAPI).
    unresolved: Vec<diff::UnresolvedSecurityScheme>,
}

#[derive(Serialize)]
struct HistoryDocument {
    schema_version: u8,
    generator: JsonGenerator,
    spec: String,
    format: String,
    selection: String,
    from_ref: String,
    to_ref: String,
    summary: HistorySummary,
    first_seen: BTreeMap<String, FirstSeen>,
    steps: Vec<HistoryStep>,
}

#[derive(Serialize)]
struct HistorySummary {
    steps: usize,
    changes: usize,
    breaking: usize,
    non_breaking: usize,
    review: usize,
}

#[derive(Clone, Serialize)]
struct FirstSeen {
    #[serde(rename = "ref")]
    reference: String,
    commit: String,
    commit_date: String,
}

#[derive(Serialize)]
struct HistoryStep {
    #[serde(rename = "ref")]
    reference: String,
    commit: String,
    commit_date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spec_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    endpoints: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    estimated_tokens: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    base_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    base_commit: Option<String>,
    summary: Summary,
    changes: Vec<Change>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<StepErrorOut>,
    #[serde(skip)]
    format: Option<SpecFormat>,
    #[serde(skip)]
    date_ordinal: u32,
}

#[derive(Serialize)]
struct StepErrorOut {
    code: String,
    message: String,
}

impl From<&StepError> for StepErrorOut {
    fn from(error: &StepError) -> Self {
        Self {
            code: error.code.to_owned(),
            message: error.message.clone(),
        }
    }
}

fn zero_summary() -> Summary {
    Summary {
        operations_added: 0,
        operations_removed: 0,
        operations_changed: 0,
        breaking: 0,
        non_breaking: 0,
        review: 0,
        accepted: Default::default(),
    }
}

fn format_detected(input: &Input) -> SpecFormat {
    if input.is_graphql() {
        SpecFormat::Graphql
    } else if input.is_protobuf() {
        SpecFormat::Protobuf
    } else {
        SpecFormat::OpenApi
    }
}

fn commit_date_parts(seconds: i64) -> Result<(CalendarDate, u32, String)> {
    let min = CalendarDate::parse("0001-01-01")
        .expect("constant date parses")
        .ordinal();
    let max = CalendarDate::parse("9999-12-31")
        .expect("constant date parses")
        .ordinal();
    let days = seconds.div_euclid(86_400);
    let ordinal = days.checked_add(719_163).ok_or_else(|| {
        anyhow::anyhow!("Commit timestamp is outside the supported UTC date range")
    })?;
    if ordinal < i64::from(min) || ordinal > i64::from(max) {
        bail!(
            "Commit timestamp {seconds} is outside the supported UTC date range 0001-01-01..9999-12-31"
        );
    }
    let ordinal = ordinal as u32;
    let date = CalendarDate::from_ordinal(ordinal);
    let rem = seconds.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    let text = format!("{}T{hour:02}:{minute:02}:{second:02}Z", date.format());
    Ok((date, ordinal, text))
}

/// The operation count and estimated size of one version's document.
fn series_for_doc(doc: &ApiDocumentation) -> Result<(usize, usize)> {
    let mut config = DocConfig::unfiltered();
    config.detail_level = DetailLevel::Summary;
    config.include_schemas = false;
    config.include_report = false;
    config.source_path = None;
    config.retrieval_hints = false;
    let resolved = markdown::resolve_schema_depth(doc, &config);
    let endpoints = markdown::visible_endpoints(doc, &config).len();
    let mut buffer = Vec::new();
    let _ = markdown::render_resolved(&mut buffer, doc, &resolved)?;
    let tokens = markdown::estimate_tokens(&buffer);
    Ok((endpoints, tokens))
}

#[allow(clippy::too_many_arguments)]
fn pair_diff(
    old: &ParsedSpec,
    new: &ParsedSpec,
    old_sha: &str,
    new_sha: &str,
    old_time: i64,
    new_time: i64,
    args: &HistoryArgs,
    options: DiffOptions,
    exclude_filters: &[diff::ExtensionFilter],
    include_extensions: &[String],
) -> Result<PairResult> {
    let notice = match args.deprecation_notice_days {
        Some(days) => Some(Notice {
            days: NonZeroU32::new(days).expect("clap enforces nonzero"),
            old_date: Some(commit_date_parts(old_time)?.0),
            evaluation_date: Some(commit_date_parts(new_time)?.0),
        }),
        None => None,
    };
    match (old, new) {
        (
            ParsedSpec::OpenApi {
                unfiltered: old_unfiltered,
                usage: old_usage,
                evidence: old_evidence,
                ..
            },
            ParsedSpec::OpenApi {
                unfiltered: new_unfiltered,
                usage: new_usage,
                evidence: new_evidence,
                ..
            },
        ) => {
            // What is internal depends on both sides, so each pair is filtered
            // together, exactly as `vimanam diff` does.
            let (old_filtered, new_filtered) = diff::exclude_extensions_pair_cached(
                (old_unfiltered, old_usage),
                (new_unfiltered, new_usage),
                exclude_filters,
            );
            let (old_filtered, new_filtered) = (&*old_filtered, &*new_filtered);
            let matching = if args.exact_paths {
                diff::EndpointMatching::Exact
            } else {
                diff::EndpointMatching::Moves
            };
            let resolver = PairResolver::for_docs(old_filtered, new_filtered);
            let (legacy, reach) = diff::diff_with_component_reach(
                old_filtered,
                new_filtered,
                matching,
                &resolver,
                options.report_descriptions,
            );
            let mut document = contract::json::openapi_from(
                old_filtered,
                new_filtered,
                None,
                old_sha,
                new_sha,
                &legacy,
                &resolver,
                include_extensions,
                reach.as_ref(),
            )?;
            if let Some(notice) = notice
                && notice.mature()
                && let (Some(old_evidence), Some(new_evidence)) = (old_evidence, new_evidence)
            {
                old_evidence.apply(
                    new_evidence,
                    old_unfiltered,
                    new_unfiltered,
                    &legacy.changes,
                    &mut document.summary,
                    &mut document.changes,
                );
            }
            let JsonDiff {
                old: old_side,
                new: new_side,
                changes,
                ..
            } = document;
            Ok(PairResult {
                changes,
                old_contract: old_side.contract,
                new_contract: new_side.contract,
                old_unparsed: old_filtered.unparsed_schemas.keys().cloned().collect(),
                new_unparsed: new_filtered.unparsed_schemas.keys().cloned().collect(),
                unresolved: legacy.unresolved_security_schemes,
            })
        }
        (ParsedSpec::Protobuf(old_doc), ParsedSpec::Protobuf(new_doc)) => {
            let (mut changes, old_surface, new_surface) =
                contract::protobuf::diff_with_surfaces(old_doc, new_doc, options)?;
            if let Some(notice) = notice {
                notice.apply_native(&mut changes, &old_surface, &new_surface);
            }
            let document =
                contract::json::to_json(old_surface, new_surface, changes, old_sha, new_sha, None);
            let JsonDiff {
                old: old_side,
                new: new_side,
                changes,
                ..
            } = document;
            Ok(PairResult {
                changes,
                old_contract: old_side.contract,
                new_contract: new_side.contract,
                old_unparsed: Vec::new(),
                new_unparsed: Vec::new(),
                unresolved: Vec::new(),
            })
        }
        (ParsedSpec::Graphql(old_doc), ParsedSpec::Graphql(new_doc)) => {
            let mut changes = contract::graphql::diff_with_options(old_doc, new_doc, options)?;
            let old_surface = contract::graphql::adapt(old_doc);
            let new_surface = contract::graphql::adapt(new_doc);
            if let Some(notice) = notice {
                notice.apply_native(&mut changes, &old_surface, &new_surface);
            }
            let document =
                contract::json::to_json(old_surface, new_surface, changes, old_sha, new_sha, None);
            let JsonDiff {
                old: old_side,
                new: new_side,
                changes,
                ..
            } = document;
            Ok(PairResult {
                changes,
                old_contract: old_side.contract,
                new_contract: new_side.contract,
                old_unparsed: Vec::new(),
                new_unparsed: Vec::new(),
                unresolved: Vec::new(),
            })
        }
        _ => bail!("Cannot compare different contract formats"),
    }
}

fn unique_candidate(repo: &Repository, reference: &str) -> Result<PathBuf> {
    let candidates = repo.candidates(reference)?;
    match candidates.as_slice() {
        [path] => Ok(path.clone()),
        [] => bail!("No tracked OpenAPI candidates at Git ref {reference:?}; use --spec PATH"),
        _ => bail!(
            "Ambiguous OpenAPI candidates at Git ref {reference:?}:\n{}\nSelect --spec PATH",
            candidates
                .iter()
                .map(|path| format!("  {}", path.display()))
                .collect::<Vec<_>>()
                .join("\n")
        ),
    }
}

/// Runs `vimanam history`; returns whether breaking changes require exit 3.
pub fn run_history<W: Write>(
    args: &HistoryArgs,
    output: &mut W,
    notice: &mut dyn FnMut(&str),
) -> Result<bool> {
    ensure!(
        args.format == DiffFormatArg::Json,
        "history output is JSON-only; use --format json"
    );
    ensure!(
        args.contract == 2,
        "history requires --contract 2; v1 JSON is OpenAPI-only and has no vc2_ IDs"
    );
    ensure!(
        !args.report_descriptions || args.contract == 2,
        "--report-descriptions requires --contract 2"
    );

    let repo = Repository::discover(std::env::current_dir()?)?;
    run_history_in(args, repo, output, notice)
}

fn run_history_in<W: Write>(
    args: &HistoryArgs,
    repo: Repository,
    output: &mut W,
    notice: &mut dyn FnMut(&str),
) -> Result<bool> {
    ensure!(
        repo.history_is_ancestor(&args.from_ref, &args.to_ref)?,
        "--from-ref {:?} must be an ancestor of --to-ref {:?} for a history timeline",
        args.from_ref,
        args.to_ref
    );
    let from_commit = repo.history_resolve(&args.from_ref)?;
    let to_commit = repo.history_resolve(&args.to_ref)?;

    // Validate --spec and materialize the to-ref anchor before any output.
    let (spec_path, initial_spec) = match &args.spec {
        Some(path) => {
            Repository::validate_history_path(path)?;
            let spec = repo.materialize(&args.to_ref, path).with_context(|| {
                format!(
                    "Failed to materialize spec {:?} at --to-ref {:?}",
                    path, args.to_ref
                )
            })?;
            (path.clone(), spec)
        }
        None => {
            let path = unique_candidate(&repo, &args.to_ref)?;
            let spec = repo.materialize(&args.to_ref, &path).with_context(|| {
                format!(
                    "Failed to materialize spec {:?} at --to-ref {:?}",
                    path, args.to_ref
                )
            })?;
            (path, spec)
        }
    };

    let mut proto_roots = Vec::with_capacity(args.proto_paths.len());
    for root in &args.proto_paths {
        proto_roots.push(
            diff_inputs::normalize_relative_path(root)
                .with_context(|| format!("Invalid protobuf import root: {root:?}"))?,
        );
    }

    let range = repo.history_range(&args.from_ref, &args.to_ref)?;
    let mut positions = HashMap::new();
    positions.insert(from_commit.clone(), 0usize);
    for (index, commit) in range.iter().enumerate() {
        positions.insert(commit.clone(), index + 1);
    }

    let selection = match args.refs.as_str() {
        "tags" => "tags",
        "commits" => "commits",
        _ => "explicit",
    };
    let mut selected: Vec<(String, String)> = Vec::new();
    match selection {
        "tags" => {
            let mut tags = repo.history_tags(&args.from_ref, &range)?;
            tags.sort_by(|left, right| {
                positions
                    .get(&left.1)
                    .cmp(&positions.get(&right.1))
                    .then_with(|| left.0.cmp(&right.0))
            });
            for (label, commit) in tags {
                if commit == from_commit || commit == to_commit {
                    continue;
                }
                selected.push((label, commit));
            }
        }
        "commits" => {
            let is_proto = spec_path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("proto"));
            for commit in
                repo.history_touching_commits(&args.from_ref, &args.to_ref, &spec_path, is_proto)?
            {
                if commit == from_commit || commit == to_commit {
                    continue;
                }
                selected.push((commit.clone(), commit));
            }
        }
        _ => {
            let mut last_position = 0usize;
            for token in args.refs.split(',') {
                let token = token.trim();
                ensure!(
                    !token.is_empty(),
                    "Explicit --refs list contains an empty ref"
                );
                let commit = repo
                    .history_resolve(token)
                    .with_context(|| format!("Failed to resolve explicit history ref {token:?}"))?;
                let Some(&position) = positions.get(&commit) else {
                    bail!(
                        "Explicit history ref {token:?} resolves to commit {commit} outside --from-ref..--to-ref"
                    );
                };
                ensure!(
                    position >= last_position,
                    "Explicit --refs must be ordered oldest to newest; {token:?} is out of order"
                );
                last_position = position;
                if commit == from_commit || commit == to_commit {
                    continue;
                }
                selected.push((token.to_owned(), commit));
            }
        }
    }

    // Deduplicate selected refs by commit, keeping the first deterministic one.
    let mut seen_commits = BTreeSet::new();
    let mut deduped: Vec<(String, String)> = Vec::new();
    for (label, commit) in selected {
        if seen_commits.insert(commit.clone()) {
            deduped.push((label, commit));
        }
    }
    let mut final_refs = vec![(args.from_ref.clone(), from_commit.clone())];
    final_refs.extend(deduped);
    if to_commit != from_commit {
        final_refs.push((args.to_ref.clone(), to_commit.clone()));
    }
    ensure!(
        final_refs.len() <= args.max_refs as usize,
        "History selection has {} timeline points, exceeding --max-refs {}; narrow the range/selection or raise --max-refs",
        final_refs.len(),
        args.max_refs
    );

    let mut points = Vec::with_capacity(final_refs.len());
    for (reference, commit) in final_refs {
        let time = repo.history_commit_time(&commit)?;
        let (_, date_ordinal, date_text) = commit_date_parts(time)?;
        points.push(PointMaterial {
            meta: PointMeta {
                reference,
                commit,
                time,
                date_ordinal,
                date_text,
            },
            path: None,
            sha256: None,
            input: None,
            format: None,
            error: None,
            lifetime_break: false,
            endpoints: None,
            estimated_tokens: None,
        });
    }

    // Materialize points backward from the to-ref anchor, keeping lineage
    // breaks explicit so diffs never cross a deletion/restoration gap.
    let last = points.len() - 1;
    let initial_path = initial_spec.path.clone();
    points[last].path = Some(initial_path.clone());
    let mut snapshots: Vec<Option<MaterializedSpec>> = (0..points.len()).map(|_| None).collect();
    snapshots[last] = Some(initial_spec);
    let mut current = last;
    let mut current_path = initial_path;
    for i in (0..last).rev() {
        match repo.follow_outcome(
            &current_path,
            &points[current].meta.commit,
            &points[i].meta.commit,
        )? {
            FollowOutcome::Found(spec) => {
                current_path = spec.path.clone();
                points[i].path = Some(spec.path.clone());
                snapshots[i] = Some(spec);
                current = i;
            }
            FollowOutcome::MissingAtTarget => {
                points[i].error = Some(StepError::new(
                    "spec_missing",
                    format!(
                        "Git path is missing or is not a regular file at {}: {}",
                        points[i].meta.commit,
                        current_path.display()
                    ),
                ));
            }
            FollowOutcome::DeletedAndReadded => {
                points[current].lifetime_break = true;
                match repo.materialize(&points[i].meta.commit, &current_path) {
                    Ok(spec) => {
                        current_path = spec.path.clone();
                        points[i].path = Some(spec.path.clone());
                        snapshots[i] = Some(spec);
                        current = i;
                    }
                    Err(err) => {
                        let message = err.to_string();
                        for point in &mut points[..=i] {
                            point.error = Some(StepError::new("spec_lineage", message.clone()));
                        }
                        break;
                    }
                }
            }
            FollowOutcome::LineageError(message) => {
                for point in &mut points[..=i] {
                    point.error = Some(StepError::new("spec_lineage", message.clone()));
                }
                break;
            }
        }
    }

    for (point, snapshot) in points.iter_mut().zip(snapshots) {
        let Some(snapshot) = snapshot else {
            continue;
        };
        let sha = diff::json::sha256_hex(&snapshot.bytes);
        let path = snapshot.path.clone();
        let reference = point.meta.reference.clone();
        let input = Input::committed(snapshot, &reference, &repo);
        point.format = Some(format_detected(&input));
        point.path = Some(path);
        point.sha256 = Some(sha);
        point.input = Some(input);
    }

    let exclude_filters = args
        .exclude_extensions
        .iter()
        .map(|raw| diff::ExtensionFilter::parse(raw))
        .collect::<Result<Vec<_>>>()?;
    let include_extensions =
        contract::parse_extension_names(args.include_extensions.iter().map(String::as_str))?;
    let any_non_openapi = points
        .iter()
        .any(|point| matches!(point.format, Some(format) if format != SpecFormat::OpenApi));
    if any_non_openapi {
        ensure!(
            args.exclude_extensions.is_empty(),
            "--exclude-extension is OpenAPI-only; GraphQL and protobuf history does not support it"
        );
        ensure!(
            args.include_extensions.is_empty(),
            "--include-extensions is OpenAPI-only; GraphQL and protobuf history does not support it"
        );
        ensure!(
            !args.exact_paths,
            "--exact-paths is OpenAPI-only; GraphQL and protobuf history does not support it"
        );
    }
    if args.breaking != BreakingArg::All {
        ensure!(
            !points
                .iter()
                .any(|point| point.format == Some(SpecFormat::Graphql)),
            "--breaking wire|source applies to protobuf only"
        );
    }

    let options = DiffOptions {
        report_descriptions: args.report_descriptions,
    };
    let capture_evidence = args.deprecation_notice_days.is_some();
    let mut parsed: Vec<Option<ParsedSpec>> = (0..points.len()).map(|_| None).collect();
    // Unparsed definitions to warn about once a comparison shows them: what is
    // internal depends on both of its sides (`exclude_extensions_pair`).
    let mut unwarned: Vec<IndexMap<String, String>> = vec![IndexMap::new(); points.len()];
    for i in 0..points.len() {
        if points[i].error.is_some() {
            continue;
        }
        let Some(input) = points[i].input.as_ref() else {
            points[i].error = Some(StepError::new("spec_missing", "spec was not materialized"));
            continue;
        };
        let Some(format) = points[i].format else {
            points[i].error = Some(StepError::new(
                "spec_missing",
                "spec format could not be detected",
            ));
            continue;
        };
        #[cfg(test)]
        PARSE_COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let result = match format {
            SpecFormat::OpenApi => match input.parse_openapi(capture_evidence, &exclude_filters) {
                Ok((unfiltered, evidence)) => {
                    let usage = diff::UsageCache::default();
                    let filtered =
                        diff::exclude_extensions_cached(&unfiltered, &exclude_filters, &usage);
                    for (name, entry) in &filtered.unparsed_schemas {
                        let definition = diff::UnparsedDefinition {
                            old: false,
                            name: name.clone(),
                            error: entry.error.clone(),
                        };
                        let text = format!(
                            "vimanam: history: {}: warning: {definition}",
                            points[i].meta.reference
                        );
                        if exclude_filters.is_empty() {
                            notice(&text);
                        } else {
                            unwarned[i].insert(name.clone(), text);
                        }
                    }
                    let series = series_for_doc(&filtered);
                    drop(filtered);
                    let spec = ParsedSpec::OpenApi {
                        unfiltered: Box::new(unfiltered),
                        usage,
                        evidence: if capture_evidence {
                            Some(evidence)
                        } else {
                            None
                        },
                    };
                    Ok((spec, series))
                }
                Err(err) => Err(err),
            },
            SpecFormat::Graphql => {
                let mut warnings = Vec::new();
                match input.graphql(&mut warnings) {
                    Ok(doc) => {
                        for warning in warnings {
                            let text = warning.strip_prefix("vimanam: ").unwrap_or(&warning);
                            notice(&format!(
                                "vimanam: history: {}: {text}",
                                points[i].meta.reference
                            ));
                        }
                        let series = series_for_doc(&contract::graphql::documentation(&doc));
                        Ok((ParsedSpec::Graphql(doc), series))
                    }
                    Err(err) => Err(err),
                }
            }
            SpecFormat::Protobuf => input.protobuf(&proto_roots).map(|doc| {
                let series = series_for_doc(&contract::protobuf::documentation(&doc));
                (ParsedSpec::Protobuf(doc), series)
            }),
        };
        match result {
            Ok((spec, series)) => match series {
                Ok((endpoints, tokens)) => {
                    points[i].endpoints = Some(endpoints);
                    points[i].estimated_tokens = Some(tokens);
                    parsed[i] = Some(spec);
                }
                Err(err) => {
                    points[i].error = Some(StepError::new(
                        "parse_error",
                        format!("Failed to render spec series: {err:#}"),
                    ));
                }
            },
            Err(err) => {
                points[i].error = Some(StepError::new("parse_error", format!("{err:#}")));
            }
        }
    }

    let mut steps: Vec<HistoryStep> = Vec::with_capacity(points.len());
    let mut first_seen_all: BTreeMap<String, FirstSeen> = BTreeMap::new();
    let mut baseline: Option<usize> = None;
    let mut compared = vec![false; points.len()];
    // A snapshot is compared with the one before and the one after it.
    let mut unresolved_warned: HashSet<(usize, String)> = HashSet::new();
    for i in 0..points.len() {
        notice(&format!(
            "vimanam: history: {}/{} {} ({})",
            i + 1,
            points.len(),
            points[i].meta.reference,
            short_commit(&points[i].meta.commit)
        ));
        if points[i].lifetime_break {
            baseline = None;
        }
        if let Some(error) = &points[i].error {
            notice(&format!(
                "vimanam: history: {}: {}: {}",
                points[i].meta.reference, error.code, error.message
            ));
            steps.push(make_step(
                &points[i],
                zero_summary(),
                Vec::new(),
                None,
                Some(error),
            ));
            continue;
        }
        let format = points[i]
            .format
            .expect("a parsed point has a detected format");
        let Some(prev) = baseline else {
            steps.push(make_step(
                &points[i],
                zero_summary(),
                Vec::new(),
                None,
                None,
            ));
            baseline = Some(i);
            continue;
        };
        let prev_format = points[prev]
            .format
            .expect("the baseline has a detected format");
        if prev_format != format {
            let error = StepError::new(
                "format_mismatch",
                format!(
                    "Cannot compare different contract formats: {} -> {}",
                    prev_format.as_str(),
                    format.as_str()
                ),
            );
            notice(&format!(
                "vimanam: history: {}: {}: {}",
                points[i].meta.reference, error.code, error.message
            ));
            steps.push(make_step(
                &points[i],
                zero_summary(),
                Vec::new(),
                None,
                Some(&error),
            ));
            baseline = Some(i);
            continue;
        }
        let old_spec = parsed[prev]
            .as_ref()
            .expect("the baseline has a parsed spec");
        let new_spec = parsed[i]
            .as_ref()
            .expect("the current point has a parsed spec");
        let old_sha = points[prev].sha256.as_deref().unwrap_or_default();
        let new_sha = points[i].sha256.as_deref().unwrap_or_default();
        let pair = match pair_diff(
            old_spec,
            new_spec,
            old_sha,
            new_sha,
            points[prev].meta.time,
            points[i].meta.time,
            args,
            options,
            &exclude_filters,
            &include_extensions,
        ) {
            Ok(pair) => pair,
            Err(err) => {
                let error = StepError::new("diff_error", format!("{err:#}"));
                notice(&format!(
                    "vimanam: history: {}: {}: {}",
                    points[i].meta.reference, error.code, error.message
                ));
                steps.push(make_step(
                    &points[i],
                    zero_summary(),
                    Vec::new(),
                    None,
                    Some(&error),
                ));
                continue;
            }
        };
        compared[prev] = true;
        compared[i] = true;
        for (point, names) in [(prev, &pair.old_unparsed), (i, &pair.new_unparsed)] {
            for name in names {
                if let Some(text) = unwarned[point].shift_remove(name) {
                    notice(&text);
                }
            }
        }
        for scheme in &pair.unresolved {
            let point = if scheme.old { prev } else { i };
            if unresolved_warned.insert((point, scheme.pointer.clone())) {
                notice(&format!(
                    "vimanam: history: {}: warning: {scheme}",
                    points[point].meta.reference
                ));
            }
        }
        for change in &pair.changes {
            first_seen_all
                .entry(change.id.clone())
                .or_insert_with(|| FirstSeen {
                    reference: points[i].meta.reference.clone(),
                    commit: points[i].meta.commit.clone(),
                    commit_date: points[i].meta.date_text.clone(),
                });
        }
        let mut changes = pair.changes;
        if args.breaking_only {
            changes.retain(|change| change.severity == Severity::Breaking);
        }
        let summary = summarize_changes(
            &pair.old_contract,
            &pair.new_contract,
            changes
                .iter()
                .filter(|change| change.same_edit_as.is_empty()),
        );
        steps.push(make_step(
            &points[i],
            summary,
            changes,
            Some(&points[prev].meta),
            None,
        ));
        baseline = Some(i);
    }
    // A point in no comparison is warned about as it stands.
    for (texts, compared) in unwarned.iter().zip(compared) {
        if !compared {
            texts.values().for_each(|text| notice(text));
        }
    }

    let emitted: Vec<HistoryStep> = steps
        .into_iter()
        .filter(|step| {
            args.since
                .is_none_or(|since| step.date_ordinal >= since.ordinal())
        })
        .collect();
    let mut emitted_ids = BTreeSet::new();
    for step in &emitted {
        for change in &step.changes {
            emitted_ids.insert(change.id.clone());
        }
    }
    let first_seen: BTreeMap<String, FirstSeen> = emitted_ids
        .into_iter()
        .filter_map(|id| first_seen_all.get(&id).cloned().map(|value| (id, value)))
        .collect();
    let mut seen_ids = BTreeSet::new();
    let mut breaking = 0usize;
    let mut non_breaking = 0usize;
    let mut review = 0usize;
    for step in &emitted {
        for change in &step.changes {
            if !change.same_edit_as.is_empty() || !seen_ids.insert(change.id.clone()) {
                continue;
            }
            match change.severity {
                Severity::Breaking => breaking += 1,
                Severity::NonBreaking => non_breaking += 1,
                Severity::Review => review += 1,
            }
        }
    }
    let summary = HistorySummary {
        steps: emitted.len(),
        changes: seen_ids.len(),
        breaking,
        non_breaking,
        review,
    };
    let breaking_gate = emitted.iter().any(|step| {
        step.changes.iter().any(|change| {
            if step.format == Some(SpecFormat::Protobuf) {
                contract::protobuf::breaking_gate(change, args.breaking.scope())
            } else {
                change.severity == Severity::Breaking
            }
        })
    });
    let format = points
        .last()
        .and_then(|point| point.format)
        .unwrap_or(SpecFormat::OpenApi)
        .as_str()
        .to_owned();
    let document = HistoryDocument {
        schema_version: 1,
        generator: JsonGenerator {
            name: "vimanam".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        },
        spec: spec_path.display().to_string(),
        format,
        selection: selection.to_owned(),
        from_ref: args.from_ref.clone(),
        to_ref: args.to_ref.clone(),
        summary,
        first_seen,
        steps: emitted,
    };
    match &args.output {
        Some(path) => {
            let mut file = super::create_output_file(path)?;
            write_history_json(&mut file, &document)?;
        }
        None => write_history_json(output, &document)?,
    }
    Ok(args.fail_on_breaking && breaking_gate)
}

fn short_commit(commit: &str) -> String {
    commit.chars().take(12).collect()
}

fn make_step(
    point: &PointMaterial,
    summary: Summary,
    changes: Vec<Change>,
    base: Option<&PointMeta>,
    error: Option<&StepError>,
) -> HistoryStep {
    HistoryStep {
        reference: point.meta.reference.clone(),
        commit: point.meta.commit.clone(),
        commit_date: point.meta.date_text.clone(),
        path: point.path.as_ref().map(|path| path.display().to_string()),
        spec_sha256: point.sha256.clone(),
        endpoints: point.endpoints,
        estimated_tokens: point.estimated_tokens,
        base_ref: base.map(|meta| meta.reference.clone()),
        base_commit: base.map(|meta| meta.commit.clone()),
        summary,
        changes,
        error: error.map(StepErrorOut::from),
        format: point.format,
        date_ordinal: point.meta.date_ordinal,
    }
}

fn write_history_json<W: Write>(writer: &mut W, document: &HistoryDocument) -> Result<()> {
    let mut buffered = BufWriter::with_capacity(super::DIFF_BUF_CAPACITY, &mut *writer);
    serde_json::to_writer_pretty(&mut buffered, document)
        .context("Failed to write history JSON")?;
    buffered
        .write_all(b"\n")
        .context("Failed to write history JSON")?;
    buffered.flush().context("Failed to write history JSON")?;
    drop(buffered);
    writer.flush().context("Failed to flush history JSON")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn git(root: &Path, args: &[&str], date: Option<&str>) {
        let mut command = Command::new("git");
        command.current_dir(root).args(args);
        if let Some(date) = date {
            command.env("GIT_AUTHOR_DATE", date);
            command.env("GIT_COMMITTER_DATE", date);
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn repo() -> Option<tempfile::TempDir> {
        if Command::new("git").arg("--version").output().is_err() {
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"], None);
        git(dir.path(), &["config", "user.name", "T"], None);
        git(dir.path(), &["config", "user.email", "t@e"], None);
        git(dir.path(), &["config", "commit.gpgsign", "false"], None);
        Some(dir)
    }

    fn commit(root: &Path, date: &str) {
        git(root, &["add", "--all"], None);
        git(root, &["commit", "-qm", "c"], Some(date));
    }

    fn args(spec: &str) -> HistoryArgs {
        HistoryArgs {
            from_ref: "A".into(),
            to_ref: "B".into(),
            spec: Some(PathBuf::from(spec)),
            refs: "tags".into(),
            proto_paths: Vec::new(),
            format: DiffFormatArg::Json,
            contract: 2,
            exclude_extensions: Vec::new(),
            include_extensions: Vec::new(),
            exact_paths: false,
            report_descriptions: false,
            deprecation_notice_days: None,
            breaking: BreakingArg::All,
            fail_on_breaking: false,
            since: None,
            breaking_only: false,
            max_refs: 200,
            output: None,
        }
    }

    fn run_once(root: &Path, history_args: &HistoryArgs) -> usize {
        PARSE_COUNT.store(0, std::sync::atomic::Ordering::SeqCst);
        let repo = Repository::discover(root).unwrap();
        let mut output = Vec::new();
        let mut notice = |_: &str| {};
        run_history_in(history_args, repo, &mut output, &mut notice).unwrap();
        assert!(!output.is_empty());
        PARSE_COUNT.load(std::sync::atomic::Ordering::SeqCst)
    }

    #[test]
    fn parses_each_point_once_not_once_per_pair() {
        let Some(dir) = repo() else { return };
        let root = dir.path();
        let spec = |path: &str| {
            format!(
                r#"{{"openapi":"3.0.3","info":{{"title":"T","version":"1"}},"paths":{{"{path}":{{"get":{{"responses":{{"200":{{"description":"ok"}}}}}}}}}}}}"#
            )
        };
        std::fs::write(root.join("api.json"), spec("/a")).unwrap();
        commit(root, "2024-01-01T00:00:00+00:00");
        git(root, &["tag", "A"], None);
        std::fs::write(root.join("api.json"), spec("/b")).unwrap();
        commit(root, "2024-02-01T00:00:00+00:00");
        git(root, &["tag", "M"], None);
        std::fs::write(root.join("api.json"), spec("/c")).unwrap();
        commit(root, "2024-03-01T00:00:00+00:00");
        git(root, &["tag", "B"], None);
        assert_eq!(run_once(root, &args("api.json")), 3);

        // GraphQL introspection JSON.
        let Some(dir) = repo() else { return };
        let root = dir.path();
        std::fs::write(
            root.join("schema.json"),
            r#"{"__schema":{"queryType":{"name":"Query"},"types":[{"kind":"OBJECT","name":"Query","fields":[{"name":"a","args":[],"type":{"kind":"SCALAR","name":"String"}}]},{"kind":"SCALAR","name":"String"}]}}"#,
        )
        .unwrap();
        commit(root, "2024-01-01T00:00:00+00:00");
        git(root, &["tag", "A"], None);
        std::fs::write(
            root.join("schema.json"),
            r#"{"__schema":{"queryType":{"name":"Query"},"types":[{"kind":"OBJECT","name":"Query","fields":[{"name":"a","args":[],"type":{"kind":"SCALAR","name":"String"}},{"name":"b","args":[],"type":{"kind":"SCALAR","name":"String"}}]},{"kind":"SCALAR","name":"String"}]}}"#,
        )
        .unwrap();
        commit(root, "2024-02-01T00:00:00+00:00");
        git(root, &["tag", "B"], None);
        assert_eq!(run_once(root, &args("schema.json")), 2);

        // Protobuf source.
        let Some(dir) = repo() else { return };
        let root = dir.path();
        std::fs::write(
            root.join("api.proto"),
            "syntax = \"proto3\";\npackage p;\nmessage M { string a = 1; }\n",
        )
        .unwrap();
        commit(root, "2024-01-01T00:00:00+00:00");
        git(root, &["tag", "A"], None);
        std::fs::write(
            root.join("api.proto"),
            "syntax = \"proto3\";\npackage p;\nmessage M { string a = 1; string b = 2; }\n",
        )
        .unwrap();
        commit(root, "2024-02-01T00:00:00+00:00");
        git(root, &["tag", "B"], None);
        assert_eq!(run_once(root, &args("api.proto")), 2);
    }
}
