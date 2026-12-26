//! Optional command-line adapter. Output and notices are supplied by the caller.

mod accept;
mod ci;
mod config;
mod diff_inputs;
mod history;
mod removal_policy;
use crate::{costs, diff, markdown, report, selection, stats};
pub use config::Cli;

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result, bail};
use clap::CommandFactory;
use log::info;

use self::config::{Commands, DiffArgs, DiffFormatArg, SurfaceArgs, build_config};
use crate::markdown::generate_markdown_with_notices;
use crate::models::{ApiDocumentation, DocConfig};

/// Writes the documentation and, unless `--no-report` was given, the spec
/// hygiene report after it. Both the file and stdout paths go through here so
/// they can't drift apart.
fn write_output<W: Write>(
    writer: &mut W,
    api_doc: &ApiDocumentation,
    config: &DocConfig,
    notice: &mut dyn FnMut(&str),
) -> Result<()> {
    if !config.include_report {
        return generate_markdown_with_notices(writer, api_doc, config, notice)
            .context("Failed to generate markdown");
    }

    // The views end with differing trailing whitespace (one newline at
    // `--detail summary`, a blank line otherwise). Render the body into a
    // buffer and normalize it to exactly one trailing newline so the report's
    // rule is always preceded by exactly one blank line. Only this path
    // buffers: `--no-report` output stays byte-identical to the views' own.
    let mut body = Vec::new();
    generate_markdown_with_notices(&mut body, api_doc, config, notice)
        .context("Failed to generate markdown")?;
    while body.last() == Some(&b'\n') {
        body.pop();
    }
    body.push(b'\n');
    writer
        .write_all(&body)
        .context("Failed to write documentation")?;

    let hygiene = report::analyze(api_doc, config);
    report::write_report(writer, &hygiene).context("Failed to write spec hygiene report")?;

    Ok(())
}

const DIFF_BUF_CAPACITY: usize = 64 * 1024;

/// Buffers Markdown diff writes to stdout (line-buffered by default) in 64 KiB
/// chunks and flushes both the buffer and the underlying writer so flush errors
/// and exit-3 reports stay intact.
fn write_buffered_markdown<W: Write>(
    output: &mut W,
    render: impl FnOnce(&mut BufWriter<&mut W>) -> Result<()>,
) -> Result<()> {
    let mut buffered = BufWriter::with_capacity(DIFF_BUF_CAPACITY, &mut *output);
    render(&mut buffered)?;
    buffered.flush().context("Failed to write diff")?;
    drop(buffered);
    output.flush().context("Failed to write diff")
}

enum OpenApiNeutral {
    Full(Box<crate::contract::json::JsonDiff>),
    WithoutSurfaces(
        Box<crate::contract::json::JsonDiffWithoutSurfaces>,
        crate::contract::openapi::LegacyFactMap,
    ),
}

impl OpenApiNeutral {
    fn has_breaking(&self) -> bool {
        match self {
            Self::Full(doc) => doc.has_breaking(),
            Self::WithoutSurfaces(doc, _) => doc.has_breaking(),
        }
    }

    fn summary_and_changes(&self) -> (&crate::contract::json::Summary, &[crate::contract::Change]) {
        match self {
            Self::Full(doc) => (&doc.summary, &doc.changes),
            Self::WithoutSurfaces(doc, _) => (&doc.summary, &doc.changes),
        }
    }

    fn summary_and_changes_mut(
        &mut self,
    ) -> (
        &mut crate::contract::json::Summary,
        &mut [crate::contract::Change],
    ) {
        match self {
            Self::Full(doc) => (&mut doc.summary, &mut doc.changes),
            Self::WithoutSurfaces(doc, _) => (&mut doc.summary, &mut doc.changes),
        }
    }

    fn warnings(&self) -> &[crate::contract::json::JsonWarning] {
        match self {
            Self::Full(doc) => &doc.warnings,
            Self::WithoutSurfaces(doc, _) => &doc.warnings,
        }
    }

    fn warnings_mut(&mut self) -> &mut Vec<crate::contract::json::JsonWarning> {
        match self {
            Self::Full(doc) => &mut doc.warnings,
            Self::WithoutSurfaces(doc, _) => &mut doc.warnings,
        }
    }

    fn legacy_map(&self) -> Option<&crate::contract::openapi::LegacyFactMap> {
        match self {
            Self::WithoutSurfaces(_, map) => Some(map),
            Self::Full(_) => None,
        }
    }
}

fn legacy_gate_breaking(
    spec_diff: &diff::SpecDiff,
    legacy_map: &[Vec<usize>],
    changes: &[crate::contract::Change],
) -> bool {
    spec_diff.changes.iter().enumerate().any(|(index, change)| {
        if diff::severity(change) != diff::Severity::Breaking {
            return false;
        }
        let cleared = legacy_map.get(index).is_some_and(|indices| {
            if indices.is_empty() {
                crate::contract::openapi::is_skipped_deprecation_row(change)
            } else {
                indices
                    .iter()
                    .all(|&idx| changes.get(idx).is_some_and(|change| change.accepted))
            }
        });
        !cleared
    })
}

/// [`run_diff`], with notices and errors made safe for the CI formats. They can
/// quote spec text, and the GitHub runner obeys commands on stderr too.
fn run_diff_command<W: Write>(
    args: &DiffArgs,
    output: &mut W,
    notice: &mut dyn FnMut(&str),
) -> Result<bool> {
    if args.format.ci().is_none() {
        return run_diff(args, output, notice);
    }
    run_diff(args, output, &mut |text| notice(&ci::log_safe(text)))
        .map_err(|error| anyhow::anyhow!(ci::log_safe(&format!("{error:#}"))))
}

/// Compares a file pair or two Git refs: parses both specs, writes the comparison
/// (with deltas under `--report`) to the file or stdout, and returns exit
/// status 3 under `--fail-on-breaking` when a breaking change was found. The
/// full report is always written first.
fn run_diff<W: Write>(
    args: &DiffArgs,
    output: &mut W,
    notice: &mut dyn FnMut(&str),
) -> Result<bool> {
    check_ci_format(args)?;
    check_omit_surfaces(args)?;
    check_context_token_args(args)?;
    let (exclude_extensions, include_extensions) = check_extension_args(args)?;
    if args.report_descriptions {
        anyhow::ensure!(
            args.contract == 2,
            "--report-descriptions requires --contract 2; v1 JSON is frozen and Markdown v1 has no description facts"
        );
    }
    let options = crate::contract::DiffOptions {
        report_descriptions: args.report_descriptions,
    };
    let policy = removal_notice(args);
    anyhow::ensure!(
        policy.is_none() || args.contract == 2,
        "--deprecation-notice-days requires --contract 2"
    );
    let accept = accept::AcceptSet::load(args)?;
    // Each input is read once and parsed from the exact bytes that get hashed,
    // so `file_sha256` can never refer to different contents than the diff.
    let (old_input, new_input) = diff_inputs::read(args)?;
    let old_sha = diff::json::sha256_hex(&old_input.bytes);
    let new_sha = diff::json::sha256_hex(&new_input.bytes);

    if old_input.is_graphql() || new_input.is_graphql() {
        anyhow::ensure!(
            old_input.is_graphql() && new_input.is_graphql(),
            "Cannot compare different contract formats"
        );
        anyhow::ensure!(
            !args.exact_paths,
            "--exact-paths is OpenAPI-only; GraphQL and protobuf diffs do not support it"
        );
        ensure_openapi_extension_flags(args)?;
        return run_graphql_diff(
            args, &accept, &old_input, &new_input, &old_sha, &new_sha, options, output, notice,
        );
    }
    anyhow::ensure!(
        !args.context,
        "--context is GraphQL-only; OpenAPI and protobuf diffs do not support it"
    );

    if old_input.is_protobuf() || new_input.is_protobuf() {
        anyhow::ensure!(
            old_input.is_protobuf() && new_input.is_protobuf(),
            "Cannot compare different contract formats"
        );
        anyhow::ensure!(
            args.contract == 2,
            "Protobuf requires --contract 2; --contract 1 is OpenAPI-only"
        );
        anyhow::ensure!(
            !args.exact_paths,
            "--exact-paths is OpenAPI-only; GraphQL and protobuf diffs do not support it"
        );
        ensure_openapi_extension_flags(args)?;
        let old = old_input.protobuf(args.old_proto_roots())?;
        let new = new_input.protobuf(args.new_proto_roots())?;
        let (mut changes, old_surface, new_surface) =
            crate::contract::protobuf::diff_with_surfaces(&old, &new, options)?;
        if let Some(policy) = policy {
            policy.apply_native(&mut changes, &old_surface, &new_surface);
        }
        let mut document = crate::contract::json::to_json(
            old_surface,
            new_surface,
            changes,
            &old_sha,
            &new_sha,
            None,
        );
        let accept_outcome = accept.apply_v2(&mut document.changes, &mut document.summary, args)?;
        accept_outcome.push_json_warnings(&mut document.warnings);
        accept_outcome.emit_notices(notice);
        let accept_messages = accept_outcome.messages();
        let scope = args.breaking.scope();
        let breaking = document
            .changes
            .iter()
            .any(|c| !c.accepted && crate::contract::protobuf::breaking_gate(c, scope));
        match (&args.output, args.format) {
            (_, DiffFormatArg::Sarif | DiffFormatArg::Github | DiffFormatArg::Junit) => {
                write_native_ci(args, &new_input, &document, output)?;
            }
            (Some(path), DiffFormatArg::Json) => {
                let mut file = create_output_file(path)?;
                write_neutral_diff(&mut file, document, args.omit_surfaces)?;
            }
            (None, DiffFormatArg::Json) => {
                write_neutral_diff(output, document, args.omit_surfaces)?;
            }
            (Some(path), DiffFormatArg::Markdown) => {
                let mut writer =
                    BufWriter::with_capacity(DIFF_BUF_CAPACITY, create_output_file(path)?);
                crate::contract::protobuf::write_diff_with_warnings(
                    &mut writer,
                    &document.changes,
                    args.report,
                    &old,
                    &new,
                    &accept_messages,
                )?;
                writer.flush().context("Failed to write diff")?;
            }
            (None, DiffFormatArg::Markdown) => {
                write_buffered_markdown(output, |writer| {
                    crate::contract::protobuf::write_diff_with_warnings(
                        writer,
                        &document.changes,
                        args.report,
                        &old,
                        &new,
                        &accept_messages,
                    )
                })?;
            }
        }
        accept::finish_strict(args, &accept_outcome)?;
        return Ok(args.fail_on_breaking && breaking);
    }

    let mature_notice = policy.is_some_and(removal_policy::Notice::mature);
    let (mut old, old_evidence) = old_input.parse_openapi(mature_notice, &exclude_extensions)?;
    let (mut new, new_evidence) = new_input.parse_openapi(mature_notice, &exclude_extensions)?;
    // Only the deprecation evidence reads the documents as they were.
    let unfiltered =
        (mature_notice && !exclude_extensions.is_empty()).then(|| (old.clone(), new.clone()));
    diff::exclude_extensions_pair_in_place(&mut old, &mut new, &exclude_extensions);

    // The v1 JSON contract keeps exact matching so its bytes and IDs never
    // change; Markdown and v2 pair moved operations unless --exact-paths.
    let v1_json = args.format == DiffFormatArg::Json && args.contract == 1;
    let matching = if args.exact_paths || v1_json {
        diff::EndpointMatching::Exact
    } else {
        diff::EndpointMatching::Moves
    };
    let resolver = crate::resolve::PairResolver::for_docs(&old, &new);
    let (spec_diff, reach) = diff::diff_with_component_reach(
        &old,
        &new,
        matching,
        &resolver,
        options.report_descriptions,
    );
    for entry in &spec_diff.unparsed_definitions {
        notice(&format!("vimanam: warning: {entry}"));
    }
    for entry in &spec_diff.unresolved_security_schemes {
        notice(&format!("vimanam: warning: {entry}"));
    }
    let deltas = if args.report {
        Some(diff::compute_deltas(&old, &new).context("Failed to compute deltas")?)
    } else {
        None
    };

    let without_surfaces = args.format == DiffFormatArg::Markdown
        || args.format.ci().is_some()
        || (args.contract == 2 && args.omit_surfaces);
    let mut neutral = if without_surfaces {
        let (document, legacy_map) =
            crate::contract::json::openapi_from_without_surfaces_with_legacy_map(
                &old,
                &new,
                deltas.as_ref(),
                &old_sha,
                &new_sha,
                &spec_diff,
                &resolver,
                &include_extensions,
                reach.as_ref(),
            )?;
        Some(OpenApiNeutral::WithoutSurfaces(
            Box::new(document),
            legacy_map,
        ))
    } else if args.contract == 2 {
        Some(OpenApiNeutral::Full(Box::new(
            crate::contract::json::openapi_from(
                &old,
                &new,
                deltas.as_ref(),
                &old_sha,
                &new_sha,
                &spec_diff,
                &resolver,
                &include_extensions,
                reach.as_ref(),
            )?,
        )))
    } else {
        None
    };
    if mature_notice && let Some(document) = &mut neutral {
        let (summary, changes) = document.summary_and_changes_mut();
        let (old_parsed, new_parsed) = match &unfiltered {
            Some((old, new)) => (old, new),
            None => (&old, &new),
        };
        old_evidence.apply(
            &new_evidence,
            old_parsed,
            new_parsed,
            &spec_diff.changes,
            summary,
            changes,
        );
    }
    let mut v1_document = if neutral.is_none() {
        Some(diff::json::to_json(
            &spec_diff,
            deltas.as_ref(),
            &old_sha,
            &new_sha,
        ))
    } else {
        None
    };
    let accept_outcome = if let Some(document) = &mut neutral {
        let (summary, changes) = document.summary_and_changes_mut();
        accept.apply_v2(changes, summary, args)?
    } else if let Some(document) = &mut v1_document {
        accept.apply_v1(document, args)?
    } else {
        unreachable!("OpenAPI diff has a neutral or v1 document")
    };
    if let Some(document) = &mut neutral {
        accept_outcome.push_json_warnings(document.warnings_mut());
    }
    accept_outcome.emit_notices(notice);
    let accept_messages = accept_outcome.messages();
    // Decided before the document is written (and, under --omit-surfaces,
    // consumed); the complete document is written and flushed before the
    // exit code is returned, so exit 3 never truncates the report.
    let breaking = if args.format == DiffFormatArg::Markdown && policy.is_none() {
        let document = neutral.as_ref().expect("Markdown has v2 facts");
        let (_, changes) = document.summary_and_changes();
        let legacy_map = document
            .legacy_map()
            .expect("default Markdown carries the legacy fact map");
        legacy_gate_breaking(&spec_diff, legacy_map, changes)
    } else if let Some(document) = &neutral {
        document.has_breaking()
    } else {
        v1_document
            .as_ref()
            .expect("v1 JSON has a document")
            .has_breaking()
    };
    match (&args.output, args.format) {
        (_, DiffFormatArg::Sarif | DiffFormatArg::Github | DiffFormatArg::Junit) => {
            let document = neutral.as_ref().expect("CI formats have v2 facts");
            let (_, changes) = document.summary_and_changes();
            let legacy_map = document.legacy_map().map_or(&[][..], Vec::as_slice);
            let report = ci::Report {
                spec: new_input.location(),
                changes,
                warnings: document.warnings(),
                surfaces: None,
                uses: ci::openapi_uses(&spec_diff, legacy_map, changes),
                security: ci::openapi_security(&spec_diff, legacy_map),
                names: ci::openapi_names(&old, &new, changes),
                old_sha: &old_sha,
                new_sha: &new_sha,
            };
            ci::write(args, &report, output)?;
        }
        (Some(output_path), DiffFormatArg::Markdown) => {
            let mut writer =
                BufWriter::with_capacity(DIFF_BUF_CAPACITY, create_output_file(output_path)?);
            let document = neutral.as_ref().expect("Markdown has v2 facts");
            let (summary, changes) = document.summary_and_changes();
            let legacy_map = document.legacy_map().map_or(&[][..], Vec::as_slice);
            write_openapi_diff(
                &mut writer,
                &spec_diff,
                deltas.as_ref(),
                summary,
                changes,
                policy.is_some(),
                &accept_messages,
                legacy_map,
            )
            .context("Failed to write diff")?;
            writer.flush().context("Failed to write diff")?;
            info!("Diff written to: {:?}", output_path);
        }
        (Some(output_path), DiffFormatArg::Json) => {
            let mut file = create_output_file(output_path)?;
            match &neutral {
                Some(OpenApiNeutral::Full(document)) => {
                    write_json_diff(&mut file, &**document)?;
                }
                Some(OpenApiNeutral::WithoutSurfaces(document, _)) => {
                    write_json_diff(&mut file, &**document)?;
                }
                None => {
                    let document = v1_document.as_ref().expect("v1 JSON has a document");
                    write_json_diff(&mut file, document)?;
                }
            }
            info!("Diff written to: {:?}", output_path);
        }
        (None, DiffFormatArg::Markdown) => {
            let document = neutral.as_ref().expect("Markdown has v2 facts");
            let (summary, changes) = document.summary_and_changes();
            let legacy_map = document.legacy_map().map_or(&[][..], Vec::as_slice);
            write_buffered_markdown(output, |writer| {
                write_openapi_diff(
                    writer,
                    &spec_diff,
                    deltas.as_ref(),
                    summary,
                    changes,
                    policy.is_some(),
                    &accept_messages,
                    legacy_map,
                )
                .context("Failed to write diff")
            })?;
        }
        (None, DiffFormatArg::Json) => match &neutral {
            Some(OpenApiNeutral::Full(document)) => {
                write_json_diff(output, &**document)?;
            }
            Some(OpenApiNeutral::WithoutSurfaces(document, _)) => {
                write_json_diff(output, &**document)?;
            }
            None => {
                let document = v1_document.as_ref().expect("v1 JSON has a document");
                write_json_diff(output, document)?;
            }
        },
    }
    accept::finish_strict(args, &accept_outcome)?;
    Ok(args.fail_on_breaking && breaking)
}

fn removal_notice(args: &DiffArgs) -> Option<removal_policy::Notice> {
    let days = std::num::NonZeroU32::new(args.deprecation_notice_days?)?;
    Some(removal_policy::Notice {
        days,
        old_date: args.old_snapshot_date,
        evaluation_date: args.evaluation_date,
    })
}

#[allow(clippy::too_many_arguments)]
fn write_openapi_diff<W: Write>(
    output: &mut W,
    spec_diff: &diff::SpecDiff,
    deltas: Option<&diff::Deltas>,
    summary: &crate::contract::json::Summary,
    changes: &[crate::contract::Change],
    policy_enabled: bool,
    accept_warnings: &[String],
    legacy_map: &[Vec<usize>],
) -> Result<()> {
    if policy_enabled {
        diff::write_removal_policy_diff(
            output,
            spec_diff,
            deltas,
            summary,
            changes,
            accept_warnings,
        )
    } else {
        diff::write_diff_v2(
            output,
            spec_diff,
            deltas,
            summary,
            changes,
            legacy_map,
            accept_warnings,
        )
    }
}

/// Rejects flags that a CI format (`--format sarif|github|junit`) would ignore,
/// before reading any input or creating any output (exit 1).
fn check_ci_format(args: &DiffArgs) -> Result<()> {
    let Some(format) = args.format.ci() else {
        return Ok(());
    };
    let format = format.flag();
    anyhow::ensure!(
        args.contract == 2,
        "--format {format} requires --contract 2; it reports contract v2 verdicts and change IDs"
    );
    anyhow::ensure!(
        !args.report,
        "--report cannot be combined with --format {format}; the Deltas section is Markdown and JSON only"
    );
    anyhow::ensure!(
        !args.context,
        "--context renders Markdown; it cannot be combined with --format {format}"
    );
    anyhow::ensure!(
        !args.omit_surfaces,
        "--omit-surfaces requires --format json; --format {format} output has no contract surfaces"
    );
    anyhow::ensure!(
        args.include_extensions.is_empty(),
        "--include-extensions requires --format json; --format {format} output does not include extension metadata"
    );
    Ok(())
}

/// `--omit-surfaces` only has meaning for v2 JSON, the one output that
/// carries contract surfaces: reject it elsewhere before reading any input or
/// creating any output (exit 1).
fn check_omit_surfaces(args: &DiffArgs) -> Result<()> {
    if args.omit_surfaces {
        anyhow::ensure!(
            args.format == DiffFormatArg::Json,
            "--omit-surfaces requires --format json; Markdown output has no contract surfaces"
        );
        anyhow::ensure!(
            args.contract == 2,
            "--omit-surfaces requires --contract 2; v1 JSON has no contract surfaces"
        );
    }
    Ok(())
}

/// Rejects `--token-estimator` / `--chars-per-token` on `diff` when `--context`
/// is not enabled or when both flags are set programmatically.
fn check_context_token_args(args: &DiffArgs) -> Result<()> {
    if args.token_estimator.is_some() || args.chars_per_token.is_some() {
        anyhow::ensure!(
            args.context,
            "--token-estimator and --chars-per-token on `diff` require --context (GraphQL Markdown only)"
        );
        anyhow::ensure!(
            !(args.token_estimator.is_some() && args.chars_per_token.is_some()),
            "--token-estimator cannot be combined with --chars-per-token"
        );
    }
    Ok(())
}

/// Validates `--exclude-extension` and `--include-extensions` before reading
/// any input or creating any output file.
fn check_extension_args(args: &DiffArgs) -> Result<(Vec<diff::ExtensionFilter>, Vec<String>)> {
    let exclude = args
        .exclude_extensions
        .iter()
        .map(|raw| diff::ExtensionFilter::parse(raw))
        .collect::<Result<Vec<_>>>()?;
    if !args.include_extensions.is_empty() {
        anyhow::ensure!(
            args.format == DiffFormatArg::Json,
            "--include-extensions requires --format json; Markdown output does not include extension metadata"
        );
        anyhow::ensure!(
            args.contract == 2,
            "--include-extensions requires --contract 2; v1 JSON does not include extension metadata"
        );
    }
    let include =
        crate::contract::parse_extension_names(args.include_extensions.iter().map(String::as_str))?;
    Ok((exclude, include))
}

/// Rejects OpenAPI-only vendor-extension flags on GraphQL and protobuf diffs.
fn ensure_openapi_extension_flags(args: &DiffArgs) -> Result<()> {
    anyhow::ensure!(
        args.exclude_extensions.is_empty(),
        "--exclude-extension is OpenAPI-only; GraphQL and protobuf diffs do not support it"
    );
    anyhow::ensure!(
        args.include_extensions.is_empty(),
        "--include-extensions is OpenAPI-only; GraphQL and protobuf diffs do not support it"
    );
    Ok(())
}

/// Writes a v2 document, without its surfaces under `--omit-surfaces`.
fn write_neutral_diff<W: Write>(
    writer: &mut W,
    document: crate::contract::json::JsonDiff,
    omit_surfaces: bool,
) -> Result<()> {
    if omit_surfaces {
        write_json_diff(writer, &document.without_surfaces())
    } else {
        write_json_diff(writer, &document)
    }
}

/// Writes a GraphQL or protobuf comparison in a CI format.
fn write_native_ci<W: Write>(
    args: &DiffArgs,
    new_input: &diff_inputs::Input,
    document: &crate::contract::json::JsonDiff,
    output: &mut W,
) -> Result<()> {
    let report = ci::Report {
        spec: new_input.location(),
        changes: &document.changes,
        warnings: &document.warnings,
        surfaces: Some([&document.new.contract, &document.old.contract]),
        uses: Default::default(),
        security: Default::default(),
        names: Default::default(),
        old_sha: &document.old.file_sha256,
        new_sha: &document.new.file_sha256,
    };
    ci::write(args, &report, output)
}

/// GraphQL SDL/introspection diff through the neutral v2 model. Every
/// argument is validated and both schemas parsed before output is created.
#[allow(clippy::too_many_arguments)]
fn run_graphql_diff<W: Write>(
    args: &DiffArgs,
    accept: &accept::AcceptSet,
    old_input: &diff_inputs::Input,
    new_input: &diff_inputs::Input,
    old_sha: &str,
    new_sha: &str,
    options: crate::contract::DiffOptions,
    output: &mut W,
    notice: &mut dyn FnMut(&str),
) -> Result<bool> {
    use crate::contract::graphql;
    anyhow::ensure!(
        args.contract == 2,
        "GraphQL requires --contract 2; --contract 1 is OpenAPI-only"
    );
    anyhow::ensure!(
        args.breaking == config::BreakingArg::All,
        "--breaking wire|source applies to protobuf only"
    );
    anyhow::ensure!(
        !(args.context && args.format == DiffFormatArg::Json),
        "--context renders Markdown; it cannot be combined with --format json"
    );
    let (mut old_warnings, mut new_warnings) = (vec![], vec![]);
    let old = old_input.graphql_structured(&mut old_warnings)?;
    let new = new_input.graphql_structured(&mut new_warnings)?;
    let mut input_warnings = Vec::new();
    for (side, warnings) in [("old", old_warnings), ("new", new_warnings)] {
        for mut warning in warnings {
            // Both specs can have the same path, as with Git refs.
            warning.message = format!("{side}: {}", warning.message);
            let warning = duplicate_member_warning(side, warning);
            notice(&warning.stderr_line());
            input_warnings.push(warning);
        }
    }
    let mut changes = graphql::diff_with_options(&old, &new, options)?;
    let old_surface = graphql::adapt(&old);
    let new_surface = graphql::adapt(&new);
    if let Some(policy) = removal_notice(args) {
        policy.apply_native(&mut changes, &old_surface, &new_surface);
    }
    let mut document =
        crate::contract::json::to_json(old_surface, new_surface, changes, old_sha, new_sha, None);
    document.warnings = input_warnings;
    let accept_outcome = accept.apply_v2(&mut document.changes, &mut document.summary, args)?;
    accept_outcome.push_json_warnings(&mut document.warnings);
    accept_outcome.emit_notices(notice);
    let accept_messages = accept_outcome.messages();
    let breaking = document.has_breaking();
    match (&args.output, args.format) {
        (_, DiffFormatArg::Sarif | DiffFormatArg::Github | DiffFormatArg::Junit) => {
            write_native_ci(args, new_input, &document, output)?;
        }
        (Some(path), DiffFormatArg::Json) => {
            let mut file = create_output_file(path)?;
            write_neutral_diff(&mut file, document, args.omit_surfaces)?;
        }
        (None, DiffFormatArg::Json) => {
            write_neutral_diff(output, document, args.omit_surfaces)?;
        }
        (Some(path), DiffFormatArg::Markdown) => {
            let mut writer = BufWriter::with_capacity(DIFF_BUF_CAPACITY, create_output_file(path)?);
            write_graphql_markdown(
                &mut writer,
                args,
                &document.changes,
                &old,
                &new,
                &accept_messages,
                notice,
            )?;
            writer.flush().context("Failed to write diff")?;
        }
        (None, DiffFormatArg::Markdown) => {
            write_buffered_markdown(output, |writer| {
                write_graphql_markdown(
                    writer,
                    args,
                    &document.changes,
                    &old,
                    &new,
                    &accept_messages,
                    notice,
                )
            })?;
        }
    }
    accept::finish_strict(args, &accept_outcome)?;
    Ok(args.fail_on_breaking && breaking)
}

fn duplicate_member_warning(
    spec: &str,
    warning: crate::contract::graphql::DuplicateWarning,
) -> crate::contract::json::JsonWarning {
    crate::contract::json::JsonWarning {
        code: "duplicate_graphql_member".into(),
        spec: spec.into(),
        pointer: warning.coordinate,
        message: warning.message,
    }
}

#[allow(clippy::too_many_arguments)]
fn write_graphql_markdown<W: Write>(
    writer: &mut W,
    args: &DiffArgs,
    changes: &[crate::contract::Change],
    old: &crate::contract::graphql::Document,
    new: &crate::contract::graphql::Document,
    accept_warnings: &[String],
    notice: &mut dyn FnMut(&str),
) -> Result<()> {
    use crate::contract::graphql;
    graphql::write_diff_with_warnings(writer, changes, args.report, old, new, accept_warnings)?;
    if args.context {
        writeln!(writer, "## Focused context\n")?;
        graphql::write_focused_context_with(
            writer,
            new,
            changes,
            args.max_tokens,
            args.context_token_estimator(),
            notice,
        )?;
    }
    Ok(())
}

/// Rejects absolute protobuf import roots under `--source-label` before
/// parsing or creating output: absolute `-I` paths would remain
/// checkout-dependent in generated retrieval commands. The message is
/// path-free so stderr stays identical across checkouts.
fn validate_source_label_proto_paths(cli: &Cli) -> Result<()> {
    if cli.source_label.is_some() && cli.proto_paths.iter().any(|path| path.is_absolute()) {
        bail!(
            "--source-label cannot be combined with an absolute --proto-path value; pass a repository-relative -I path or drop --source-label"
        );
    }
    Ok(())
}

/// Rejects every hidden Markdown-only conversion flag passed on `surface`
/// with status 1 before any input is read or output created.
fn reject_markdown_only(args: &SurfaceArgs) -> Result<()> {
    if let Some(flag) = args.markdown_only.first_present() {
        bail!(
            "{flag} is a Markdown-only conversion flag and cannot be used with `vimanam surface`; JSON surface output has no Markdown layout, filters or budgets"
        );
    }
    Ok(())
}

/// Runs `vimanam surface`: validates flags, reads the input once, adapts it to
/// Contract v2, and writes the standalone JSON envelope. Returns `Ok(false)`
/// (exit 0) on success.
fn run_surface<W: Write>(
    args: &SurfaceArgs,
    output: &mut W,
    notice: &mut dyn FnMut(&str),
) -> Result<bool> {
    use crate::contract::json::{JsonSurface, JsonWarning};
    reject_markdown_only(args)?;
    anyhow::ensure!(
        args.contract == 2,
        "--contract 1 is not supported by `vimanam surface`; standalone surface output is Contract v2 only"
    );
    let exclude_filters = args
        .exclude_extensions
        .iter()
        .map(|raw| diff::ExtensionFilter::parse(raw))
        .collect::<Result<Vec<_>>>()?;
    let include_names =
        crate::contract::parse_extension_names(args.include_extensions.iter().map(String::as_str))?;

    let input = diff_inputs::single(&args.input)?;
    let sha = diff::json::sha256_hex(&input.bytes);

    let ensure_openapi_only = || -> Result<()> {
        anyhow::ensure!(
            args.exclude_extensions.is_empty(),
            "--exclude-extension is OpenAPI-only; GraphQL and protobuf surface output does not support it"
        );
        anyhow::ensure!(
            args.include_extensions.is_empty(),
            "--include-extensions is OpenAPI-only; GraphQL and protobuf surface output does not support it"
        );
        Ok(())
    };

    let (contract, warnings) = if input.is_graphql() {
        ensure_openapi_only()?;
        let mut raw_warnings = Vec::new();
        let document = input.graphql_structured(&mut raw_warnings)?;
        let contract = crate::contract::graphql::adapt(&document);
        let warnings = raw_warnings
            .into_iter()
            .map(|warning| duplicate_member_warning("input", warning))
            .collect();
        (contract, warnings)
    } else if input.is_protobuf() {
        ensure_openapi_only()?;
        let document = input.protobuf(&args.proto_paths)?;
        (crate::contract::protobuf::adapt(&document), Vec::new())
    } else {
        let (mut filtered, _) = input.parse_openapi(false, &exclude_filters)?;
        diff::exclude_extensions_in_place(&mut filtered, &exclude_filters);
        let contract = crate::contract::openapi::adapt_with_extensions(&filtered, &include_names);
        let warnings = filtered
            .unparsed_schemas
            .iter()
            .map(|(name, entry)| {
                let definition = diff::UnparsedDefinition {
                    old: false,
                    name: name.clone(),
                    error: entry.error.clone(),
                };
                JsonWarning {
                    code: "unparsed_definition".into(),
                    spec: "input".into(),
                    pointer: definition.pointer(),
                    message: diff::input_warning_message(name, &entry.error),
                }
            })
            .collect();
        (contract, warnings)
    };
    crate::contract::json::validate_unique_entity_ids(&contract)?;

    let surface = JsonSurface::new(contract, sha, warnings);
    for warning in &surface.warnings {
        notice(&warning.stderr_line());
    }
    match &args.output {
        Some(path) => {
            let mut file = create_output_file(path)?;
            write_json_surface(&mut file, &surface)?;
            info!("JSON surface written to: {:?}", path);
        }
        None => write_json_surface(output, &surface)?,
    }
    Ok(false)
}

/// Pretty-prints the JSON surface with a trailing newline, flushing before
/// returning so write errors are reported intact.
fn write_json_surface<W: Write>(
    writer: &mut W,
    surface: &crate::contract::json::JsonSurface,
) -> Result<()> {
    let mut buffered = BufWriter::with_capacity(DIFF_BUF_CAPACITY, &mut *writer);
    serde_json::to_writer_pretty(&mut buffered, surface).context("Failed to write JSON surface")?;
    buffered
        .write_all(b"\n")
        .context("Failed to write JSON surface")?;
    buffered.flush().context("Failed to write JSON surface")?;
    drop(buffered);
    writer.flush().context("Failed to write JSON surface")
}

/// The raw file extension of `path`, used to pick the parser. Empty when the
/// name has none; `parse_openapi_bytes` handles the case-insensitivity.
fn file_extension(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_string()
}

/// Pretty-prints the JSON diff with a trailing newline, flushing before
/// returning so the exit-code check can never truncate the document.
fn write_json_diff<W: Write, T: serde::Serialize>(writer: &mut W, document: &T) -> Result<()> {
    // Stdout is line-buffered, and pretty JSON is millions of short lines on a
    // large spec: buffer here so every destination gets large writes.
    let mut buffered = BufWriter::with_capacity(DIFF_BUF_CAPACITY, &mut *writer);
    serde_json::to_writer_pretty(&mut buffered, document).context("Failed to write diff")?;
    buffered.write_all(b"\n").context("Failed to write diff")?;
    buffered.flush().context("Failed to write diff")?;
    drop(buffered);
    writer.flush().context("Failed to write diff")
}

/// Warns on stderr about `--operation`/`--operation-id` and
/// `--include-operation`/`--include-operation-id` values whose operations exist
/// in the spec but were all removed by another filter.
fn warn_filtered_out_selectors(
    api_doc: &ApiDocumentation,
    config: &DocConfig,
    notice: &mut dyn FnMut(&str),
) {
    for warning in selection::filtered_out_warnings(api_doc, config) {
        notice(&warning);
    }
}

fn create_output_file(path: &Path) -> Result<File> {
    File::create(path).with_context(|| format!("Failed to create output file: {:?}", path))
}

/// Parses the conversion input into the renderer IR: a GraphQL schema (SDL,
/// or the introspection result the caller already parsed), a Protobuf source
/// or descriptor set, otherwise OpenAPI (from `json_bytes` when the caller
/// already read the file).
fn parse_input(
    cli: &Cli,
    input: &Path,
    is_graphql: bool,
    json_bytes: &Option<Vec<u8>>,
    introspection: &Option<serde_json::Value>,
    notice: &mut dyn FnMut(&str),
) -> Result<ApiDocumentation> {
    let api_doc = if is_graphql {
        use crate::contract::graphql::GraphqlLabel;
        let label = if let Some(label) = &cli.source_label {
            GraphqlLabel::Prefix(label)
        } else if cli.no_retrieval_hints {
            GraphqlLabel::Relative
        } else {
            GraphqlLabel::Path
        };
        let mut warnings = vec![];
        // An introspection result was parsed to recognise it: read that value
        // rather than the file again.
        let document = match introspection {
            Some(value) => crate::contract::graphql::Document::from_introspection_value_reporting(
                value,
                &mut warnings,
            ),
            None => crate::contract::graphql::Document::read_reporting_labeled(
                input,
                label,
                &mut warnings,
            ),
        }
        .with_context(|| {
            format!(
                "Failed to parse GraphQL schema: {}",
                label.parse_context_label(input)
            )
        })?;
        for warning in &warnings {
            notice(warning);
        }
        crate::contract::graphql::documentation(&document)
    } else if crate::contract::protobuf::is_input(input) {
        crate::contract::protobuf::documentation(&crate::contract::protobuf::Document::read(
            input,
            &cli.proto_paths,
        )?)
    } else {
        // Only an extension filter reads the text back.
        let keep_source = !cli.exclude_extensions.is_empty();
        match json_bytes {
            Some(bytes) => {
                let extension = input
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .unwrap_or_default();
                crate::parser::parse_openapi_bytes_observed(
                    bytes,
                    extension,
                    Some(input),
                    keep_source,
                    |_| {},
                )
            }
            None => crate::parser::parse_openapi_file(input, keep_source),
        }
        .with_context(|| format!("Failed to parse OpenAPI file: {input:?}"))?
    };
    Ok(api_doc)
}

/// A value whose destructor is skipped when the process is about to exit.
/// Freeing a parsed multi-megabyte document node by node is a measurable part
/// of a conversion, and the operating system reclaims the memory at exit
/// anyway. Only plain data goes in here: nothing that must flush or close.
struct HeldToExit<T> {
    value: Option<T>,
    skip_drop: bool,
}

impl<T> HeldToExit<T> {
    fn new(value: T, skip_drop: bool) -> Self {
        Self {
            value: Some(value),
            skip_drop,
        }
    }
}

impl<T> std::ops::Deref for HeldToExit<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.value.as_ref().expect("held until dropped")
    }
}

impl<T> Drop for HeldToExit<T> {
    fn drop(&mut self) {
        if self.skip_drop {
            std::mem::forget(self.value.take());
        }
    }
}

/// Execute parsed CLI arguments; return whether breaking changes require exit 3.
/// Console output is written only to `output`; diagnostics go to `notice`.
pub fn run<W: Write>(cli: &Cli, output: &mut W, notice: &mut dyn FnMut(&str)) -> Result<bool> {
    run_with(cli, output, notice, false)
}

/// [`run`] for a caller that exits as soon as it returns (the `vimanam`
/// binary): the parsed input is left for the operating system to reclaim
/// instead of being freed first. Output is flushed exactly as [`run`] does.
pub fn run_final<W: Write>(
    cli: &Cli,
    output: &mut W,
    notice: &mut dyn FnMut(&str),
) -> Result<bool> {
    run_with(cli, output, notice, true)
}

fn run_with<W: Write>(
    cli: &Cli,
    output: &mut W,
    notice: &mut dyn FnMut(&str),
    exiting: bool,
) -> Result<bool> {
    // Subcommands short-circuit the conversion pipeline. The match is
    // exhaustive so a new `Commands` variant fails to compile here instead of
    // falling through to the "missing input file" error below.
    match &cli.command {
        Some(Commands::Completions { shell }) => {
            let mut completions = Vec::new();
            shell.generate(
                &mut config::completion_command(),
                "vimanam",
                &mut completions,
            );
            output
                .write_all(&completions)
                .context("Failed to write shell completions")?;
            output
                .flush()
                .context("Failed to write shell completions")?;
            return Ok(false);
        }
        Some(Commands::Man { out_dir }) => {
            if let Some(dir) = out_dir {
                std::fs::create_dir_all(dir)
                    .with_context(|| format!("Failed to create man page directory: {dir:?}"))?;
                clap_mangen::generate_to(Cli::command(), dir)
                    .with_context(|| format!("Failed to write man pages to {dir:?}"))?;
            } else {
                let mut page = Vec::new();
                clap_mangen::Man::new(Cli::command().disable_help_subcommand(true))
                    .render(&mut page)
                    .context("Failed to render manual page")?;
                output
                    .write_all(&page)
                    .context("Failed to write manual page")?;
                output.flush().context("Failed to write manual page")?;
            }
            return Ok(false);
        }
        Some(Commands::Diff(args)) => return run_diff_command(args, output, notice),
        Some(Commands::Surface(args)) => return run_surface(args, output, notice),
        Some(Commands::History(args)) => return history::run_history(args, output, notice),
        None => {}
    }

    // clap marks `input` required (negated only by a subcommand), so it is
    // always set once no subcommand was given; the bail is a defensive guard.
    let Some(input) = &cli.input else {
        bail!("missing input file; run `vimanam --help` for usage");
    };

    validate_source_label_proto_paths(cli)?;
    let exclusions = cli
        .exclude_extensions
        .iter()
        .map(|raw| diff::ExtensionFilter::parse(raw))
        .collect::<Result<Vec<_>>>()?;

    // Build configuration
    let config = build_config(cli, notice);

    // A `.json` input is read once: the GraphQL introspection sniff and the
    // OpenAPI parser share the bytes.
    let json_bytes = crate::contract::graphql::read_json_input(input);
    let introspection = HeldToExit::new(
        json_bytes
            .as_deref()
            .and_then(crate::contract::graphql::introspection_value),
        exiting,
    );
    let is_graphql = match &json_bytes {
        Some(_) => introspection.is_some(),
        None => crate::contract::graphql::is_input(input),
    };

    anyhow::ensure!(
        exclusions.is_empty() || !(is_graphql || crate::contract::protobuf::is_input(input)),
        "--exclude-extension is OpenAPI-only; GraphQL and protobuf conversion does not support it"
    );

    // Parse the input
    let mut api_doc = parse_input(cli, input, is_graphql, &json_bytes, &introspection, notice)?;
    // Everything downstream (validation, dry runs, trees, hygiene) sees only
    // the document without the excluded operations.
    if !exclusions.is_empty() {
        selection::validate_exclusions(&api_doc, &config, &exclusions)?;
        let unmatched: Vec<&str> = exclusions
            .iter()
            .zip(&cli.exclude_extensions)
            .filter(|(filter, _)| !api_doc.endpoints.iter().any(|e| filter.matches(e)))
            .map(|(_, raw)| raw.as_str())
            .collect();
        if !unmatched.is_empty() {
            notice(&format!(
                "vimanam: --exclude-extension matched no operation: {}",
                unmatched.join(", ")
            ));
        }
        diff::exclude_extensions_in_place(&mut api_doc, &exclusions);
    }
    let api_doc = HeldToExit::new(api_doc, exiting);
    drop(json_bytes);
    drop(introspection);

    // A selector naming no operation in the spec is a mistake, not an empty
    // document: fail before any output (or output file) is produced.
    selection::validate(&api_doc, &config)?;

    // `--stats` is a dry run: print the per-service size table to stdout
    // instead of the documentation. clap rejects `-o` and `--max-tokens`
    // alongside it, and the hygiene report is never emitted in this mode.
    if cli.stats {
        let stats = stats::compute(&api_doc, &config).context("Failed to compute stats")?;
        stats::write_stats(output, &stats).context("Failed to write stats")?;
        if let Some(bound) = &stats.notice {
            notice(bound);
        }
        warn_filtered_out_selectors(&api_doc, &config, notice);
        return Ok(false);
    }

    // `--costs` is a dry run like `--stats`, with per-endpoint and per-schema
    // cost rows, reference amplification and hotspots (#47). It honors the
    // configured detail level, filters and schema-rendering mode, and never
    // emits the hygiene report.
    if cli.costs {
        let costs = costs::compute(&api_doc, &config).context("Failed to compute token costs")?;
        costs::write_costs(output, &costs).context("Failed to write token costs")?;
        if let Some(bound) = &costs.notice {
            notice(bound);
        }
        warn_filtered_out_selectors(&api_doc, &config, notice);
        return Ok(false);
    }

    // Generate markdown
    let tree_layout = cli
        .split
        .map(|split| markdown::split::TreeLayout::Split(split.into()))
        .or_else(|| cli.output_mode.map(|_| markdown::split::TreeLayout::Skill));
    if let Some(layout) = tree_layout {
        markdown::split::write_tree(
            cli.output.as_ref().expect("clap requires --output"),
            input,
            &api_doc,
            &config,
            layout,
            cli.overview_max_tokens,
            notice,
        )?;
        warn_filtered_out_selectors(&api_doc, &config, notice);
        return Ok(false);
    }
    if let Some(output_path) = &cli.output {
        // Write to file
        let mut writer = BufWriter::new(create_output_file(output_path)?);

        write_output(&mut writer, &api_doc, &config, notice)?;

        info!("Documentation written to: {:?}", output_path);
    } else {
        // Write to stdout through one buffer: the views write line by line,
        // and a line-buffered stdout would turn each line into a system call.
        let mut buffered = BufWriter::with_capacity(DIFF_BUF_CAPACITY, &mut *output);
        write_output(&mut buffered, &api_doc, &config, notice)?;
        buffered.flush().context("Failed to write documentation")?;
    }
    warn_filtered_out_selectors(&api_doc, &config, notice);

    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use std::io;

    struct FailingWriter {
        bytes: Vec<u8>,
        fail_write: bool,
        fail_flush: bool,
    }

    impl Write for FailingWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.fail_write {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "write failed"));
            }
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            if self.fail_flush {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "flush failed"));
            }
            Ok(())
        }
    }

    fn completions_cli() -> Cli {
        Cli::try_parse_from(["vimanam", "completions", "bash"]).unwrap()
    }

    #[test]
    fn completions_return_write_errors() {
        let mut writer = FailingWriter {
            bytes: Vec::new(),
            fail_write: true,
            fail_flush: false,
        };
        let error = run(&completions_cli(), &mut writer, &mut |_| {}).unwrap_err();
        assert_eq!(error.to_string(), "Failed to write shell completions");
        assert_eq!(
            error
                .source()
                .unwrap()
                .downcast_ref::<io::Error>()
                .unwrap()
                .kind(),
            io::ErrorKind::BrokenPipe
        );
    }

    #[test]
    fn completions_return_flush_errors() {
        let mut writer = FailingWriter {
            bytes: Vec::new(),
            fail_write: false,
            fail_flush: true,
        };
        let error = run(&completions_cli(), &mut writer, &mut |_| {}).unwrap_err();
        assert_eq!(error.to_string(), "Failed to write shell completions");
        assert_eq!(
            error
                .source()
                .unwrap()
                .downcast_ref::<io::Error>()
                .unwrap()
                .kind(),
            io::ErrorKind::BrokenPipe
        );
        assert!(!writer.bytes.is_empty());
    }

    #[test]
    fn completions_preserve_generated_bytes() {
        let cli = completions_cli();
        let mut expected = Vec::new();
        let Some(Commands::Completions { shell }) = &cli.command else {
            unreachable!("the parsed command is completions");
        };
        shell.generate(&mut config::completion_command(), "vimanam", &mut expected);
        let mut actual = Vec::new();
        assert!(!run(&cli, &mut actual, &mut |_| {}).unwrap());
        assert_eq!(actual, expected);
    }

    #[test]
    fn man_returns_write_and_flush_errors() {
        let cli = Cli::try_parse_from(["vimanam", "man"]).unwrap();
        let mut writer = FailingWriter {
            bytes: Vec::new(),
            fail_write: true,
            fail_flush: false,
        };
        let error = run(&cli, &mut writer, &mut |_| {}).unwrap_err();
        assert_eq!(error.to_string(), "Failed to write manual page");

        let mut writer = FailingWriter {
            bytes: Vec::new(),
            fail_write: false,
            fail_flush: true,
        };
        let error = run(&cli, &mut writer, &mut |_| {}).unwrap_err();
        assert_eq!(error.to_string(), "Failed to write manual page");
        assert!(!writer.bytes.is_empty());
    }

    #[test]
    fn skipped_deprecation_row_with_empty_map_does_not_gate() {
        let spec_diff = diff::SpecDiff {
            old_title: "t".into(),
            old_version: "1".into(),
            new_title: "t".into(),
            new_version: "1".into(),
            changes: vec![diff::Change {
                endpoint: diff::EndpointRef {
                    method: "GET".into(),
                    path: "/items".into(),
                    surface: crate::models::OperationSurface::Path,
                },
                kind: diff::ChangeKind::ParameterSchemaChanged {
                    name: "q".into(),
                    location: "query".into(),
                    change: diff::ValueChange {
                        pointer: "/schema/deprecated".into(),
                        kind: diff::ValueChangeKind::Changed {
                            old: serde_json::json!(false),
                            new: serde_json::json!(true),
                        },
                    },
                    fail_closed: Some(diff::FailClosed::UnparsedDefinition),
                },
            }],
            unparsed_definitions: Vec::new(),
            unresolved_security_schemes: Vec::new(),
        };
        assert_eq!(
            diff::severity(&spec_diff.changes[0]),
            diff::Severity::Breaking
        );
        assert!(!legacy_gate_breaking(&spec_diff, &[vec![]], &[]));
        assert!(legacy_gate_breaking(
            &spec_diff,
            &[vec![0]],
            &[crate::contract::Change {
                id: "vc2_x".into(),
                subject: "ve2_x".into(),
                kind: crate::contract::ChangeKind::ArgumentRemoved,
                severity: crate::contract::Severity::Breaking,
                impacts: vec!["source".into()],
                native: crate::contract::NativeLocation::Openapi {
                    method: Some("GET".into()),
                    path: Some("/items".into()),
                    parameter_in: Some("query".into()),
                    status: None,
                    pointer: String::new(),
                    resolved: false,
                },
                native_kind: "parameter_removed".into(),
                details: serde_json::json!({}).into(),
                uses: Vec::new(),
                same_edit_as: Vec::new(),
                extensions: None,
                accepted: false,
                accept_reason: None,
            }]
        ));
    }
}
