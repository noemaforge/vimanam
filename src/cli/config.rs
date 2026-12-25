use clap::{ArgGroup, Args, Command, CommandFactory, Parser, Subcommand, ValueEnum, ValueHint};
use std::io::Write;
use std::path::PathBuf;

use crate::models::{
    DetailLevel, DocConfig, GroupBy, OperationRef, OperationSelector, SortMethod, TokenEstimator,
};

#[derive(Parser, Debug)]
#[command(name = "vimanam", version)]
#[command(about = "OpenAPI to Markdown documentation generator", long_about = None)]
// `input` is required for the conversion pipeline but must not be demanded when
// a subcommand runs (`vimanam completions zsh`). Subcommands are not arguments,
// so `required_unless_present` cannot name one; clap's idiom is to keep the
// positional `required` and let the subcommand negate that requirement.
// Conversion flags are meaningless alongside a subcommand, so they conflict.
#[command(subcommand_negates_reqs = true, args_conflicts_with_subcommands = true)]
#[command(group(ArgGroup::new("tree_output").args(["split", "output_mode"])))]
pub struct Cli {
    /// OpenAPI JSON/YAML, protobuf .proto or FileDescriptorSet, GraphQL SDL
    /// (.graphql/.graphqls file or directory) or introspection JSON
    #[arg(value_name = "FILE", required = true, value_hint = ValueHint::AnyPath)]
    pub input: Option<PathBuf>,

    /// Protobuf import root (repeatable)
    #[arg(short = 'I', long = "proto-path", value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub proto_paths: Vec<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Commands>,

    /// Output file path, or directory for split/skill output
    #[arg(short, long, value_name = "FILE", value_hint = ValueHint::AnyPath)]
    pub output: Option<PathBuf>,

    /// Write linked Markdown pages to the directory given by --output
    #[arg(long, value_enum, requires = "output", conflicts_with_all = ["stats", "max_tokens", "inline_schemas"])]
    pub split: Option<SplitArg>,

    /// Write an agent-navigable SKILL.md tree to the --output directory
    #[arg(long, value_enum, requires = "output", conflicts_with_all = ["stats", "max_tokens", "inline_schemas"])]
    pub output_mode: Option<OutputModeArg>,

    /// Estimated token budget for the compact split index or SKILL.md only; full navigation
    /// and detail pages remain available, without detail fallback
    #[arg(long, value_name = "N", requires = "tree_output")]
    pub overview_max_tokens: Option<usize>,

    /// Group endpoints by HTTP method instead of by service
    #[arg(long)]
    pub method: bool,

    /// Grouping method for endpoints
    #[arg(long, value_enum, default_value = "service")]
    pub group_by: GroupByArg,

    /// Generate a flat list without hierarchical structure
    #[arg(long)]
    pub flat: bool,

    /// Include only specific services (comma-separated)
    #[arg(long, value_delimiter = ',')]
    pub service_filter: Option<Vec<String>>,

    /// Filter endpoints by path pattern
    #[arg(long)]
    pub path_filter: Option<String>,

    /// Filter by HTTP methods (comma-separated)
    #[arg(long, value_delimiter = ',')]
    pub method_filter: Option<Vec<String>>,

    /// Render exactly this operation, as "METHOD /path/template", "METHOD webhooks/NAME", "RPC package.Service.Method" or "QUERY Query.field" (repeatable).
    /// The path (or webhook identity) must equal the spec's byte for byte (no
    /// substring, prefix or trailing-slash matching; Swagger 2 `basePath` is
    /// not part of it)
    #[arg(long = "operation", value_name = "METHOD PATH", value_parser = parse_operation)]
    pub operations: Vec<OperationRef>,

    /// Render exactly the operation(s) with this operationId (repeatable,
    /// case-sensitive)
    #[arg(long = "operation-id", value_name = "ID")]
    pub operation_ids: Vec<String>,

    /// Keep this operation even though --method-filter would remove it, as
    /// "METHOD /path/template" (repeatable; matched like --operation). Use it to
    /// add read-only POST queries to a `--method-filter GET` document. It widens
    /// only --method-filter: the other filters still apply to the operation
    #[arg(long = "include-operation", value_name = "METHOD PATH", value_parser = parse_operation, requires = "method_filter")]
    pub include_operations: Vec<OperationRef>,

    /// Keep the operation(s) with this operationId even though --method-filter
    /// would remove them (repeatable, case-sensitive)
    #[arg(
        long = "include-operation-id",
        value_name = "ID",
        requires = "method_filter"
    )]
    pub include_operation_ids: Vec<String>,

    /// OpenAPI only: leave out operations whose vendor extension matches
    /// KEY=VALUE, and the schemas and services only they use (repeatable; VALUE
    /// is parsed as a JSON scalar or plain string, e.g. `x-internal=true`)
    #[arg(long = "exclude-extension", value_name = "KEY=VALUE")]
    pub exclude_extensions: Vec<String>,

    /// Hide deprecated endpoints
    #[arg(long)]
    pub exclude_deprecated: bool,

    /// Only show required parameters
    #[arg(long)]
    pub required_only: bool,

    /// Control amount of information
    #[arg(long, value_enum, default_value = "summary")]
    pub detail: DetailLevelArg,

    /// Include request/response schemas
    #[arg(long)]
    pub include_schemas: bool,

    /// Fully inline every `$ref` schema at each use site instead of linking to a
    /// shared "Schema Definitions" section (larger, self-contained output).
    /// Without --schema-depth, a render that would expand more than 2,000,000
    /// schema rows is bounded at --schema-depth 2, with a notice
    #[arg(long)]
    pub inline_schemas: bool,

    /// Maximum schema traversal edges from a root (properties/items/composition/$ref).
    /// Zero retains only roots. Without selectors requires full detail with schemas.
    /// Default: unbounded, except a selected slice (standalone --schema/--schema-field,
    /// or --operation/--operation-id with --detail full --include-schemas) whose roots
    /// transitively reach more than 200 component schemas, and an --inline-schemas
    /// render that would expand more than 2,000,000 schema rows, are bounded at 2.
    #[arg(long, value_name = "N")]
    pub schema_depth: Option<usize>,

    /// Read a named schema directly (repeatable); independent of endpoint reachability.
    /// Always renders full schema metadata, regardless of --detail. Expands the whole
    /// schema unless it reaches more than 200 component schemas (then --schema-depth 2).
    #[arg(long = "schema", value_name = "NAME", conflicts_with_all = ["split", "output_mode", "stats"])]
    pub schema_names: Vec<String>,

    /// Read a schema subtree and its ancestors, as NAME#/properties/FIELD (repeatable).
    /// JSON-pointer escaping applies. Referenced schemas may be traversed by the pointer.
    #[arg(long = "schema-field", value_name = "NAME#POINTER", conflicts_with_all = ["split", "output_mode", "stats"])]
    pub schema_fields: Vec<String>,

    /// Include request/response examples
    #[arg(long)]
    pub include_examples: bool,

    /// Show authentication requirements
    #[arg(long)]
    pub include_auth: bool,

    /// Include the table of contents (the default; when both are given,
    /// the later of --toc/--no-toc wins)
    #[arg(long, overrides_with = "no_toc")]
    pub toc: bool,

    /// Skip table of contents
    #[arg(long)]
    pub no_toc: bool,

    /// Sorting method
    #[arg(long, value_enum, default_value = "alpha")]
    pub sort: SortArg,

    /// Fit output to a token budget, stepping detail down (full → summary) as
    /// needed; what was trimmed is reported on stderr. The budget covers the
    /// documentation body only: the spec hygiene report is still appended
    /// outside it (add --no-report to drop it). Uses --token-estimator (`chars/4`
    /// by default; `claude` uses `chars/2.4`, ~1.67x default)
    #[arg(long, value_name = "N")]
    pub max_tokens: Option<usize>,

    /// Token estimation preset for --max-tokens, --overview-max-tokens,
    /// --stats, --costs, and Skill hub read estimates (`default` uses chars/4,
    /// tracking o200k_base within ~3%; `claude` uses chars/2.4, ~1.67x default,
    /// calibrated to the empirical 1.61x Claude-to-o200k_base Markdown median)
    #[arg(long, value_enum, default_value_t = TokenEstimatorArg::Default, conflicts_with = "chars_per_token")]
    pub token_estimator: TokenEstimatorArg,

    /// Custom finite characters-per-token divisor (>= 0.01) for token estimates
    /// and budgets (conflicts with --token-estimator; e.g. 2.4 for Claude,
    /// 4.0 for o200k_base)
    #[arg(long, value_name = "FLOAT", value_parser = parse_chars_per_token, conflicts_with = "token_estimator")]
    pub chars_per_token: Option<f64>,

    /// Skip the spec hygiene report appended after the documentation
    #[arg(long)]
    pub no_report: bool,

    /// Omit `vimanam ...` source-retrieval commands from depth-truncation rows,
    /// schema read blocks, and split/Skill retrieval notices; schema tables and
    /// links, structural truncation notices, hub navigation, and the output
    /// manifest are unchanged. Conflicts with --source-label
    #[arg(long, conflicts_with = "source_label")]
    pub no_retrieval_hints: bool,

    /// Substitute LABEL for the input file path in every generated `vimanam ...`
    /// retrieval command (single-file truncation rows, --split and
    /// --output-mode skill pages and notices), so committed output is identical
    /// across checkout directories. LABEL is emitted single-quote shell-escaped
    /// (`'` becomes `'\''`); it must not be empty or whitespace-only, contain
    /// control characters, or start with `-`. Absolute `--proto-path` values are
    /// rejected with `--source-label` (pre-output validation error, exit 1).
    /// Conflicts with --no-retrieval-hints
    #[arg(long, value_name = "LABEL", value_parser = parse_source_label,
          conflicts_with = "no_retrieval_hints")]
    pub source_label: Option<String>,

    /// Dry run: instead of Markdown, print a plain-text table of visible
    /// endpoints and estimated tokens (chars/4 by default, configurable via
    /// --token-estimator / --chars-per-token) per service at the configured
    /// detail level and filters, to size slices before choosing
    /// --service-filter/--detail/--max-tokens. Each row is a render of that
    /// service alone; TOTAL is one render of the whole document, so it is not
    /// necessarily the sum of the rows. The hygiene report is never included
    #[arg(long, conflicts_with_all = ["output", "max_tokens"])]
    pub stats: bool,

    /// Dry run: instead of Markdown, print a token-cost analysis (chars/4
    /// estimates by default, configurable via --token-estimator /
    /// --chars-per-token, over rendered output) at the configured detail level,
    /// filters and schema mode: per-endpoint slice costs with their share of
    /// TOTAL, per-schema definition and modeled inline-expansion costs with
    /// reference amplification, and hotspot rankings. Endpoint rows overlap
    /// through shared schemas and the document frame, so they do not sum to
    /// TOTAL. The hygiene report is never included
    #[arg(long, conflicts_with_all = ["output", "max_tokens", "stats", "split", "output_mode", "schema_names", "schema_fields"])]
    pub costs: bool,
}

#[derive(Copy, Clone, PartialEq, Eq, ValueEnum, Debug)]
pub enum CompletionShell {
    Bash,
    Elvish,
    Fish,
    Nushell,
    Powershell,
    Zsh,
}

impl CompletionShell {
    /// Writes shell completion definitions for `bin_name` into `writer`.
    pub fn generate(self, cmd: &mut Command, bin_name: &str, writer: &mut dyn Write) {
        match self {
            Self::Bash => {
                clap_complete::generate(clap_complete::Shell::Bash, cmd, bin_name, writer)
            }
            Self::Elvish => {
                clap_complete::generate(clap_complete::Shell::Elvish, cmd, bin_name, writer)
            }
            Self::Fish => {
                clap_complete::generate(clap_complete::Shell::Fish, cmd, bin_name, writer)
            }
            Self::Nushell => {
                clap_complete::generate(clap_complete_nushell::Nushell, cmd, bin_name, writer)
            }
            Self::Powershell => {
                clap_complete::generate(clap_complete::Shell::PowerShell, cmd, bin_name, writer)
            }
            Self::Zsh => clap_complete::generate(clap_complete::Shell::Zsh, cmd, bin_name, writer),
        }
    }
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Generate shell completions and print them to stdout
    ///
    /// Example: `vimanam completions zsh > ~/.zfunc/_vimanam`
    Completions {
        /// Shell to generate completions for
        #[arg(value_enum)]
        shell: CompletionShell,
    },
    /// Generate roff manual pages (stdout for vimanam(1), or --out-dir for all subcommands)
    ///
    /// Example: `vimanam man --out-dir ./man`
    Man {
        /// Write man pages for vimanam and every subcommand into DIR instead of stdout
        #[arg(short = 'o', long = "out-dir", value_name = "DIR", value_hint = ValueHint::DirPath)]
        out_dir: Option<PathBuf>,
    },
    /// Compare two versions of a spec and report what changed, classified as
    /// breaking, non-breaking or needing review
    ///
    /// Endpoints are matched by method and path. For OpenAPI, operations left
    /// over on each side are then paired as moved when they share the method
    /// and an operationId, or the path ignoring whole `v<digits>` segments,
    /// that is unique across each whole spec; `--exact-paths` (and
    /// `--format json --contract 1`) report a move as removed plus added.
    /// Parameters are matched by name and location, responses by status
    /// code. Schemas compare `$ref` targets as edges: each pair of referenced
    /// components is compared once, and a change inside a shared component is
    /// reported once per usage direction (request or response), listing every
    /// operation that reaches it. A body or response with several media
    /// types is compared media type by media type, matched case-insensitively
    /// (RFC 9110); a removed media type is breaking.
    ///
    /// Example: `vimanam diff v1/openapi.json v2/openapi.json --fail-on-breaking`
    Diff(Box<DiffArgs>),
    /// Emit the standalone neutral Contract v2 JSON surface for one spec
    ///
    /// Markdown-only conversion flags (detail, grouping, filters, budgets,
    /// split/Skill trees and dry-run stats/costs) are rejected with status 1
    /// before any output file is created. Surface output is always Contract v2.
    ///
    /// Example: `vimanam surface openapi.yaml`
    Surface(Box<SurfaceArgs>),
    /// Walk Git history between two refs and emit a dated JSON timeline of
    /// contract changes with first-seen refs, de-duplicated summaries, and
    /// per-step endpoint/token series
    ///
    /// Refs can be tags (default), commits touching the spec, or an explicit
    /// comma-separated list. Each selected spec is materialized and parsed once
    /// and reused for its adjacent pairs; each step's `changes` matches
    /// `vimanam diff --format json` for that pair. Parse/missing errors are
    /// recorded per step and the walk continues.
    ///
    /// Example: `vimanam history --spec api/openapi.yaml --from-ref v1 --to-ref HEAD`
    History(Box<HistoryArgs>),
}

/// Arguments of the `history` subcommand (#246).
#[derive(Args, Debug)]
pub struct HistoryArgs {
    /// Older range endpoint (inclusive baseline)
    #[arg(long, value_name = "REF")]
    pub from_ref: String,

    /// Newer range endpoint (inclusive final point)
    #[arg(long, value_name = "REF")]
    pub to_ref: String,

    /// Repository-relative spec path at --to-ref; follows renames backward.
    /// Omit only when --to-ref has exactly one tracked OpenAPI candidate
    #[arg(long, value_name = "PATH", value_hint = ValueHint::FilePath)]
    pub spec: Option<PathBuf>,

    /// Ref selection: `tags` (default), `commits` touching the spec, or a
    /// comma-separated explicit ref list (oldest first)
    #[arg(long, value_name = "SELECTOR", default_value = "tags")]
    pub refs: String,

    /// Protobuf import root; Git history roots must be repository-relative
    #[arg(short = 'I', long = "proto-path", value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub proto_paths: Vec<PathBuf>,

    /// Output format (history is JSON-only; Markdown is rejected with status 1)
    #[arg(long, default_value = "json", value_parser = history_format())]
    pub format: DiffFormatArg,

    /// JSON contract version (history requires contract 2 / vc2 IDs)
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=2), default_value_t = 2)]
    pub contract: u8,

    /// OpenAPI only: exclude operations whose vendor extension matches KEY=VALUE
    #[arg(long = "exclude-extension", value_name = "KEY=VALUE")]
    pub exclude_extensions: Vec<String>,

    /// OpenAPI only: attach selected x-* operation vendor extensions as metadata
    /// and report a changed value as an extension_changed review fact
    #[arg(long = "include-extensions", value_name = "KEY[,...]")]
    pub include_extensions: Vec<String>,

    /// OpenAPI only: report moved operations as removed plus added
    #[arg(long)]
    pub exact_paths: bool,

    /// Report description/comment changes as review facts (all formats)
    #[arg(long)]
    pub report_descriptions: bool,

    /// Apply the deprecation notice policy per step using the pair's commit
    /// dates as old-snapshot/evaluation dates
    #[arg(long, value_name = "DAYS", value_parser = clap::value_parser!(u32).range(1..))]
    pub deprecation_notice_days: Option<u32>,

    /// Compatibility dimensions for protobuf --fail-on-breaking (OpenAPI unchanged)
    #[arg(long, value_enum, default_value_t = BreakingArg::All)]
    pub breaking: BreakingArg,

    /// Exit with status 3 after writing the timeline when any emitted change is
    /// breaking (protobuf scoped by --breaking)
    #[arg(long)]
    pub fail_on_breaking: bool,

    /// Emit only steps whose target commit UTC date is on or after YYYY-MM-DD
    #[arg(long, value_name = "YYYY-MM-DD", value_parser = super::removal_policy::CalendarDate::parse)]
    pub(super) since: Option<super::removal_policy::CalendarDate>,

    /// Emit only breaking changes in each step (summaries recomputed)
    #[arg(long)]
    pub breaking_only: bool,

    /// Maximum deduplicated timeline points including both endpoints
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..), default_value_t = 200)]
    pub max_refs: u32,

    /// Write the JSON timeline to FILE instead of stdout
    #[arg(short, long, value_name = "FILE", value_hint = ValueHint::FilePath)]
    pub output: Option<PathBuf>,
}

/// Arguments of the `diff` subcommand. It has its own `-o/--output` because
/// the top-level conversion flags conflict with subcommands.
#[derive(Args, Debug)]
pub struct DiffArgs {
    /// Protobuf import root; Git-ref roots must be repository-relative
    #[arg(short = 'I', long = "proto-path", value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub proto_paths: Vec<PathBuf>,

    /// Protobuf import root for OLD only (file-pair `.proto` diffs); when
    /// given, replaces -I for the old side
    #[arg(long = "old-proto-path", value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub old_proto_paths: Vec<PathBuf>,

    /// Protobuf import root for NEW only (file-pair `.proto` diffs); when
    /// given, replaces -I for the new side
    #[arg(long = "new-proto-path", value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub new_proto_paths: Vec<PathBuf>,

    /// Compatibility dimensions for protobuf --fail-on-breaking (OpenAPI unchanged)
    #[arg(long, value_enum, default_value_t = BreakingArg::All)]
    pub breaking: BreakingArg,

    /// The older spec (OpenAPI JSON/YAML, protobuf, or GraphQL SDL file/directory or introspection JSON)
    #[arg(
        value_name = "OLD",
        value_hint = ValueHint::AnyPath,
        required_unless_present = "from_ref",
        requires = "new",
        conflicts_with = "from_ref"
    )]
    pub old: Option<PathBuf>,

    /// The newer spec (same format as OLD)
    #[arg(
        value_name = "NEW",
        value_hint = ValueHint::AnyPath,
        required_unless_present = "to_ref",
        requires = "old",
        conflicts_with = "to_ref"
    )]
    pub new: Option<PathBuf>,

    /// Read the older spec from this Git ref (requires --to-ref; conflicts with OLD/NEW)
    #[arg(long, value_name = "REF", requires = "to_ref", conflicts_with_all = ["old", "new"])]
    pub from_ref: Option<String>,

    /// Read the newer spec from this Git ref (requires --from-ref)
    #[arg(long, value_name = "REF", requires = "from_ref", conflicts_with_all = ["old", "new"])]
    pub to_ref: Option<String>,

    /// Repository-relative spec path at --to-ref; follow its renames to --from-ref.
    /// Omit only when --to-ref has exactly one tracked OpenAPI candidate
    #[arg(long, value_name = "PATH", value_hint = ValueHint::FilePath, requires = "to_ref", conflicts_with_all = ["from_spec", "to_spec", "old", "new"])]
    pub spec: Option<PathBuf>,

    /// Literal repository-relative path at --from-ref; bypass rename discovery
    #[arg(long, value_name = "PATH", value_hint = ValueHint::FilePath, requires_all = ["from_ref", "to_spec"], conflicts_with_all = ["spec", "old", "new"])]
    pub from_spec: Option<PathBuf>,

    /// Literal repository-relative path at --to-ref (requires --from-spec)
    #[arg(long, value_name = "PATH", value_hint = ValueHint::FilePath, requires_all = ["to_ref", "from_spec"], conflicts_with_all = ["spec", "old", "new"])]
    pub to_spec: Option<PathBuf>,

    /// Append a Deltas section: spec hygiene counts for both specs and the
    /// estimated token size of each at --detail full --include-schemas
    #[arg(long)]
    pub report: bool,

    /// Report description/comment changes as review facts (OpenAPI, Protobuf,
    /// GraphQL). Off by default; never affects exit codes
    #[arg(long)]
    pub report_descriptions: bool,

    /// Output format: a Markdown report, machine-readable JSON with stable
    /// change IDs, or a CI format (SARIF, GitHub annotations, JUnit XML). The
    /// CI formats use contract v2 verdicts and IDs, one result per change
    #[arg(long, value_enum, default_value_t = DiffFormatArg::Markdown)]
    pub format: DiffFormatArg,

    /// JSON contract version (v2 neutral default; v1 legacy OpenAPI)
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=2), default_value_t = 2)]
    pub contract: u8,

    /// `--format json` with contract v2 only: omit the full `old.contract` and
    /// `new.contract` surfaces, keeping the input hashes, summary, changes
    /// (with every ID) and deltas. Exit codes are unchanged
    #[arg(long)]
    pub omit_surfaces: bool,

    /// OpenAPI only: match operations by exact METHOD and path, reporting a
    /// moved operation (`/v1/x` → `/v2/x`, or a unique operationId at a new
    /// path) as removed plus added. `--format json --contract 1` always
    /// matches exactly
    #[arg(long)]
    pub exact_paths: bool,

    /// OpenAPI only: exclude operations whose vendor extension matches
    /// KEY=VALUE before comparing (repeatable; VALUE is parsed as a JSON scalar
    /// or plain string, e.g. `x-internal=true`)
    #[arg(long = "exclude-extension", value_name = "KEY=VALUE")]
    pub exclude_extensions: Vec<String>,

    /// OpenAPI `--format json` (contract v2) only: attach selected `x-*`
    /// operation vendor extensions as metadata on operation entities and change
    /// records, and report a value that changed on an existing operation as an
    /// `extension_changed` review fact. IDs and severities of other changes stay
    /// as they are (repeatable or comma-delimited, e.g. `x-internal,x-beta`)
    #[arg(long = "include-extensions", value_name = "KEY[,...]")]
    pub include_extensions: Vec<String>,

    /// Rate supported removals of previously deprecated subjects Needs review after DAYS
    #[arg(long, value_name = "DAYS", value_parser = clap::value_parser!(u32).range(1..))]
    pub(super) deprecation_notice_days: Option<u32>,

    /// Date by which the old snapshot was available with its deprecation markers
    #[arg(long, value_name = "YYYY-MM-DD", requires = "deprecation_notice_days", value_parser = super::removal_policy::CalendarDate::parse)]
    pub(super) old_snapshot_date: Option<super::removal_policy::CalendarDate>,

    /// Date (UTC) used to evaluate removals with --deprecation-notice-days and
    /// accept-entry expiry; for accept expiry defaults to the current UTC date
    #[arg(long, value_name = "YYYY-MM-DD", value_parser = super::removal_policy::CalendarDate::parse)]
    pub(super) evaluation_date: Option<super::removal_policy::CalendarDate>,

    /// Accept known changes by ID from a TOML accept file (repeatable).
    /// Without --accept, `.vimanam/accept.toml` is read from the current
    /// working directory if present
    #[arg(long, value_name = "FILE", value_hint = ValueHint::FilePath)]
    pub accept: Vec<PathBuf>,

    /// Exit with status 1 after writing the report if any accept entry is
    /// expired, stale, or scope-mismatched
    #[arg(long)]
    pub strict_accept: bool,

    /// Exit with status 3 when any non-accepted breaking change is found, after
    /// writing the full report
    ///
    /// Exit codes: 0 no breaking changes (changes needing review do not
    /// count), 1 input discovery, reading or parsing failed, the output could
    /// not be written, or --strict-accept failed after writing the report,
    /// 2 usage error, 3 breaking changes found
    #[arg(long)]
    pub fail_on_breaking: bool,

    /// Write the diff to FILE instead of stdout
    #[arg(short, long, value_name = "FILE", value_hint = ValueHint::FilePath)]
    pub output: Option<PathBuf>,

    /// GraphQL Markdown only: append focused context for the affected root
    /// fields of the new schema, with their reachable types
    #[arg(long)]
    pub context: bool,

    /// Token budget for --context (detail is lowered until it fits)
    #[arg(long, value_name = "N", requires = "context")]
    pub max_tokens: Option<usize>,

    /// Token estimation preset for GraphQL --context budgets (`default` uses
    /// chars/4; `claude` uses chars/2.4; requires --context; conflicts with
    /// --chars-per-token)
    #[arg(
        long,
        value_enum,
        requires = "context",
        conflicts_with = "chars_per_token"
    )]
    pub token_estimator: Option<TokenEstimatorArg>,

    /// Custom finite characters-per-token divisor (>= 0.01) for GraphQL
    /// --context budgets (requires --context; conflicts with --token-estimator)
    #[arg(
        long,
        value_name = "FLOAT",
        value_parser = parse_chars_per_token,
        requires = "context",
        conflicts_with = "token_estimator"
    )]
    pub chars_per_token: Option<f64>,
}

impl DiffArgs {
    /// Import roots for the old side: `--old-proto-path` when given (the
    /// shared `-I` roots are then not consulted for that side, so the other
    /// side's tree cannot leak in), otherwise `-I`.
    pub fn old_proto_roots(&self) -> &[PathBuf] {
        if self.old_proto_paths.is_empty() {
            &self.proto_paths
        } else {
            &self.old_proto_paths
        }
    }

    /// Import roots for the new side: `--new-proto-path` when given,
    /// otherwise `-I`.
    pub fn new_proto_roots(&self) -> &[PathBuf] {
        if self.new_proto_paths.is_empty() {
            &self.proto_paths
        } else {
            &self.new_proto_paths
        }
    }

    /// Whether either per-side protobuf root flag was given.
    pub fn has_side_proto_roots(&self) -> bool {
        !self.old_proto_paths.is_empty() || !self.new_proto_paths.is_empty()
    }

    /// Effective token estimator for GraphQL `--context` budgets.
    pub(crate) fn context_token_estimator(&self) -> TokenEstimator {
        self.chars_per_token
            .map(TokenEstimator::CharsPerToken)
            .or_else(|| self.token_estimator.map(Into::into))
            .unwrap_or(TokenEstimator::Default)
    }
}

/// Arguments of the `surface` subcommand.
#[derive(Args, Debug)]
pub struct SurfaceArgs {
    /// OpenAPI JSON/YAML, protobuf .proto or FileDescriptorSet, GraphQL SDL
    /// (.graphql/.graphqls file or directory) or introspection JSON
    #[arg(value_name = "FILE", required = true, value_hint = ValueHint::AnyPath)]
    pub input: PathBuf,

    /// Protobuf import root (repeatable)
    #[arg(short = 'I', long = "proto-path", value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub proto_paths: Vec<PathBuf>,

    /// Write the JSON surface to FILE instead of stdout (a file path, not a directory)
    #[arg(short, long, value_name = "FILE", value_hint = ValueHint::AnyPath)]
    pub output: Option<PathBuf>,

    /// OpenAPI only: exclude operations whose vendor extension matches
    /// KEY=VALUE before adapting (repeatable; VALUE is parsed as a JSON scalar
    /// or plain string, e.g. `x-internal=true`)
    #[arg(long = "exclude-extension", value_name = "KEY=VALUE")]
    pub exclude_extensions: Vec<String>,

    /// OpenAPI only: attach selected `x-*` operation vendor extensions as
    /// metadata on operation entities without altering `ve2_` IDs (repeatable
    /// or comma-delimited, e.g. `x-internal,x-beta`)
    #[arg(long = "include-extensions", value_name = "KEY[,...]")]
    pub include_extensions: Vec<String>,

    /// JSON contract version (standalone surface accepts only 2)
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=2), default_value_t = 2, hide = true)]
    pub contract: u8,

    /// Accepted as a no-op: JSON surface output never includes the hygiene report
    #[arg(long, hide = true)]
    pub no_report: bool,

    #[command(flatten)]
    pub markdown_only: MarkdownOnlyArgs,
}

/// Hidden, permissive declarations of every Markdown-only top-level conversion
/// flag so `surface` parses them and rejects them at runtime with status 1
/// (instead of clap's unknown-argument status 2), even when passed with their
/// default values or combined with each other.
///
/// A future Markdown-only top-level conversion flag must be added here too.
#[derive(Args, Debug, Default)]
pub struct MarkdownOnlyArgs {
    #[arg(long, hide = true)]
    pub split: Vec<String>,
    #[arg(long, hide = true)]
    pub output_mode: Vec<String>,
    #[arg(long, hide = true)]
    pub overview_max_tokens: Vec<String>,
    #[arg(long, hide = true)]
    pub group_by: Vec<String>,
    #[arg(long, hide = true)]
    pub service_filter: Vec<String>,
    #[arg(long, hide = true)]
    pub path_filter: Vec<String>,
    #[arg(long, hide = true)]
    pub method_filter: Vec<String>,
    #[arg(long, hide = true)]
    pub operation: Vec<String>,
    #[arg(long, hide = true)]
    pub operation_id: Vec<String>,
    #[arg(long, hide = true)]
    pub include_operation: Vec<String>,
    #[arg(long, hide = true)]
    pub include_operation_id: Vec<String>,
    #[arg(long, hide = true)]
    pub detail: Vec<String>,
    #[arg(long, hide = true)]
    pub schema_depth: Vec<String>,
    #[arg(long, hide = true)]
    pub schema: Vec<String>,
    #[arg(long, hide = true)]
    pub schema_field: Vec<String>,
    #[arg(long, hide = true)]
    pub sort: Vec<String>,
    #[arg(long, hide = true)]
    pub max_tokens: Vec<String>,
    #[arg(long, hide = true)]
    pub token_estimator: Vec<String>,
    #[arg(long, hide = true)]
    pub chars_per_token: Vec<String>,
    #[arg(long, hide = true)]
    pub method: bool,
    #[arg(long, hide = true)]
    pub flat: bool,
    #[arg(long, hide = true)]
    pub exclude_deprecated: bool,
    #[arg(long, hide = true)]
    pub required_only: bool,
    #[arg(long, hide = true)]
    pub include_schemas: bool,
    #[arg(long, hide = true)]
    pub inline_schemas: bool,
    #[arg(long, hide = true)]
    pub include_examples: bool,
    #[arg(long, hide = true)]
    pub include_auth: bool,
    #[arg(long, hide = true)]
    pub toc: bool,
    #[arg(long, hide = true)]
    pub no_toc: bool,
    #[arg(long, hide = true)]
    pub stats: bool,
    #[arg(long, hide = true)]
    pub costs: bool,
    #[arg(long, hide = true)]
    pub no_retrieval_hints: bool,
    #[arg(long, hide = true)]
    pub source_label: Vec<String>,
}

impl MarkdownOnlyArgs {
    /// Canonical `--flag` spelling of the first Markdown-only flag present.
    pub fn first_present(&self) -> Option<&'static str> {
        let values: [(&str, bool); 20] = [
            ("--split", !self.split.is_empty()),
            ("--output-mode", !self.output_mode.is_empty()),
            (
                "--overview-max-tokens",
                !self.overview_max_tokens.is_empty(),
            ),
            ("--group-by", !self.group_by.is_empty()),
            ("--service-filter", !self.service_filter.is_empty()),
            ("--path-filter", !self.path_filter.is_empty()),
            ("--method-filter", !self.method_filter.is_empty()),
            ("--operation", !self.operation.is_empty()),
            ("--operation-id", !self.operation_id.is_empty()),
            ("--include-operation", !self.include_operation.is_empty()),
            (
                "--include-operation-id",
                !self.include_operation_id.is_empty(),
            ),
            ("--detail", !self.detail.is_empty()),
            ("--schema-depth", !self.schema_depth.is_empty()),
            ("--schema", !self.schema.is_empty()),
            ("--schema-field", !self.schema_field.is_empty()),
            ("--sort", !self.sort.is_empty()),
            ("--max-tokens", !self.max_tokens.is_empty()),
            ("--token-estimator", !self.token_estimator.is_empty()),
            ("--chars-per-token", !self.chars_per_token.is_empty()),
            ("--source-label", !self.source_label.is_empty()),
        ];
        for (name, present) in values {
            if present {
                return Some(name);
            }
        }
        let switches: [(&str, bool); 13] = [
            ("--method", self.method),
            ("--flat", self.flat),
            ("--exclude-deprecated", self.exclude_deprecated),
            ("--required-only", self.required_only),
            ("--include-schemas", self.include_schemas),
            ("--inline-schemas", self.inline_schemas),
            ("--include-examples", self.include_examples),
            ("--include-auth", self.include_auth),
            ("--toc", self.toc),
            ("--no-toc", self.no_toc),
            ("--stats", self.stats),
            ("--costs", self.costs),
            ("--no-retrieval-hints", self.no_retrieval_hints),
        ];
        for (name, present) in switches {
            if present {
                return Some(name);
            }
        }
        None
    }
}

/// Command tree for shell completions: `clap_complete`'s AOT generators emit
/// hidden args, unlike help/man, so rebuild `surface` with only visible args.
pub(crate) fn completion_command() -> Command {
    Cli::command().mut_subcommands(|sub| {
        if sub.get_name() != "surface" {
            return sub;
        }
        // Rebuild with only visible args: clap_complete's AOT generators do not
        // filter hidden args (clap_mangen and --help do). Copy every command-level
        // setting surface uses; a future setting must be copied here too.
        let mut visible = Command::new("surface");
        if let Some(about) = sub.get_about() {
            visible = visible.about(about.clone());
        }
        if let Some(long_about) = sub.get_long_about() {
            visible = visible.long_about(long_about.clone());
        }
        for arg in sub.get_arguments() {
            if !arg.is_hide_set() {
                visible = visible.arg(arg.clone());
            }
        }
        visible
    })
}

#[derive(Copy, Clone, PartialEq, Eq, ValueEnum, Debug)]
pub enum BreakingArg {
    Wire,
    Source,
    All,
}

impl BreakingArg {
    /// The protobuf failure gate's scope.
    pub(crate) fn scope(self) -> crate::contract::protobuf::BreakingScope {
        use crate::contract::protobuf::BreakingScope;
        match self {
            BreakingArg::Wire => BreakingScope::Wire,
            BreakingArg::Source => BreakingScope::Source,
            BreakingArg::All => BreakingScope::All,
        }
    }
}

/// Output format of the `diff` subcommand.
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, ValueEnum, Debug)]
pub enum DiffFormatArg {
    /// Human-readable Markdown report
    Markdown,
    /// Machine-readable JSON with a stable, content-derived ID per change
    Json,
    /// SARIF 2.1.0 for code scanning and other static-analysis dashboards
    Sarif,
    /// GitHub Actions workflow commands that annotate a pull request
    Github,
    /// JUnit XML for GitLab, Jenkins and other test-report views
    Junit,
}

/// `history --format` values: the CI formats describe one comparison, not a
/// timeline.
fn history_format() -> impl clap::builder::TypedValueParser<Value = DiffFormatArg> {
    use clap::builder::{PossibleValuesParser, TypedValueParser};
    let formats = [DiffFormatArg::Markdown, DiffFormatArg::Json];
    PossibleValuesParser::new(formats.iter().filter_map(ValueEnum::to_possible_value))
        .try_map(|name| DiffFormatArg::from_str(&name, false))
}

/// The [`DiffFormatArg`]s made for a CI system (`cli::ci`).
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum CiFormat {
    Sarif,
    Github,
    Junit,
}

impl DiffFormatArg {
    pub(crate) fn ci(self) -> Option<CiFormat> {
        match self {
            DiffFormatArg::Markdown | DiffFormatArg::Json => None,
            DiffFormatArg::Sarif => Some(CiFormat::Sarif),
            DiffFormatArg::Github => Some(CiFormat::Github),
            DiffFormatArg::Junit => Some(CiFormat::Junit),
        }
    }
}

impl CiFormat {
    /// The value as written after `--format`.
    pub(crate) fn flag(self) -> &'static str {
        match self {
            CiFormat::Sarif => "sarif",
            CiFormat::Github => "github",
            CiFormat::Junit => "junit",
        }
    }
}

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, ValueEnum, Debug)]
pub enum GroupByArg {
    Service,
    Method,
    Path,
}

#[derive(Copy, Clone, PartialEq, Eq, ValueEnum, Debug)]
pub enum SplitArg {
    Service,
    Tag,
    Endpoint,
}

#[derive(Copy, Clone, PartialEq, Eq, ValueEnum, Debug)]
pub enum OutputModeArg {
    Skill,
}

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, ValueEnum, Debug)]
pub enum DetailLevelArg {
    Summary,
    Basic,
    Standard,
    Full,
}

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, ValueEnum, Debug)]
pub enum SortArg {
    Alpha,
    PathLength,
    None,
}

#[derive(Copy, Clone, PartialEq, Eq, ValueEnum, Debug)]
pub enum TokenEstimatorArg {
    /// Default chars/4 heuristic (~o200k_base)
    #[value(alias = "o200k")]
    Default,
    /// Calibrated Claude preset (chars/2.4, ~1.67x default; 1.61x vs o200k_base median)
    Claude,
}

impl From<TokenEstimatorArg> for TokenEstimator {
    fn from(arg: TokenEstimatorArg) -> Self {
        match arg {
            TokenEstimatorArg::Default => TokenEstimator::Default,
            TokenEstimatorArg::Claude => TokenEstimator::Claude,
        }
    }
}

impl From<GroupByArg> for GroupBy {
    fn from(arg: GroupByArg) -> Self {
        match arg {
            GroupByArg::Service => GroupBy::Service,
            GroupByArg::Method => GroupBy::Method,
            GroupByArg::Path => GroupBy::Path,
        }
    }
}

impl From<DetailLevelArg> for DetailLevel {
    fn from(arg: DetailLevelArg) -> Self {
        match arg {
            DetailLevelArg::Summary => DetailLevel::Summary,
            DetailLevelArg::Basic => DetailLevel::Basic,
            DetailLevelArg::Standard => DetailLevel::Standard,
            DetailLevelArg::Full => DetailLevel::Full,
        }
    }
}

impl From<SortArg> for SortMethod {
    fn from(arg: SortArg) -> Self {
        match arg {
            SortArg::Alpha => SortMethod::Alphabetical,
            SortArg::PathLength => SortMethod::PathLength,
            SortArg::None => SortMethod::None,
        }
    }
}

/// The selector for a pair of `METHOD PATH` and operationId flags, `None` when
/// neither was given.
fn operation_selector(operations: &[OperationRef], ids: &[String]) -> Option<OperationSelector> {
    (!operations.is_empty() || !ids.is_empty()).then(|| OperationSelector {
        operations: operations.iter().cloned().collect(),
        operation_ids: ids.iter().cloned().collect(),
    })
}

/// Converts parsed CLI arguments into the internal [`DocConfig`].
/// Grouping precedence: `--flat` > `--method` > `--group-by` > default (service).
pub fn build_config(cli: &Cli, notice: &mut dyn FnMut(&str)) -> DocConfig {
    // Determine grouping method.
    // `--group-by` always has a value (clap default), so it serves as the
    // base; `--flat` and `--method` are higher-precedence overrides.
    let group_by = if cli.flat {
        GroupBy::Flat
    } else if cli.method {
        GroupBy::Method
    } else {
        cli.group_by.into()
    };

    let config = DocConfig {
        group_by,
        service_filter: cli.service_filter.clone(),
        path_filter: cli.path_filter.clone(),
        // HTTP methods are stored uppercase on each endpoint, so normalize the
        // filter values too — otherwise `--method-filter get` matches nothing.
        method_filter: cli
            .method_filter
            .as_ref()
            .map(|methods| methods.iter().map(|m| m.to_uppercase()).collect()),
        operation_selector: operation_selector(&cli.operations, &cli.operation_ids),
        method_exceptions: operation_selector(&cli.include_operations, &cli.include_operation_ids),
        applied_extension_exclusions: cli.exclude_extensions.clone(),
        exclude_deprecated: cli.exclude_deprecated,
        required_only: cli.required_only,
        detail_level: if cli.schema_names.is_empty() && cli.schema_fields.is_empty() {
            cli.detail.into()
        } else {
            DetailLevel::Full
        },
        include_schemas: cli.include_schemas
            || !cli.schema_names.is_empty()
            || !cli.schema_fields.is_empty(),
        inline_schemas: cli.inline_schemas,
        schema_depth: cli.schema_depth,
        schema_names: cli.schema_names.clone(),
        schema_fields: cli.schema_fields.clone(),
        source_path: cli.source_label.clone().or_else(|| {
            cli.input
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned())
        }),
        source_is_proto: cli
            .input
            .as_ref()
            .map(|path| crate::models::is_proto_source(&path.to_string_lossy())),
        retrieval_hints: !cli.no_retrieval_hints,
        proto_paths: cli
            .proto_paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
        include_examples: cli.include_examples,
        include_auth: cli.include_auth,
        // `--toc`/`--no-toc` override each other (last one wins), so at most
        // one of the pair is set; the TOC stays on unless --no-toc survives.
        include_toc: cli.toc || !cli.no_toc,
        sort_method: cli.sort.into(),
        max_tokens: cli.max_tokens,
        token_estimator: cli
            .chars_per_token
            .map(TokenEstimator::CharsPerToken)
            .unwrap_or_else(|| cli.token_estimator.into()),
        include_report: !cli.no_report
            && cli.schema_names.is_empty()
            && cli.schema_fields.is_empty(),
    };

    // Warn if --include-schemas or --include-examples is set but detail is not
    // Full. The current level is reported in the same lowercase spelling the
    // user types (`--detail standard`), not the Debug-derived `Standard`.
    let detail_name = detail_arg_name(cli.detail);
    if config.include_schemas && config.detail_level != DetailLevel::Full {
        notice(&format!(
            "vimanam: --include-schemas has no effect at --detail {detail_name}; use --detail full."
        ));
    }
    if config.include_examples && config.detail_level != DetailLevel::Full {
        notice(&format!(
            "vimanam: --include-examples has no effect at --detail {detail_name}; use --detail full."
        ));
    }
    // --inline-schemas only changes how schemas render, so it does nothing
    // without --include-schemas.
    if config.inline_schemas && !config.include_schemas {
        notice("vimanam: --inline-schemas has no effect without --include-schemas.");
    }
    // --required-only only filters the parameters table, which is rendered at
    // --detail standard and full.
    if config.required_only
        && matches!(
            config.detail_level,
            DetailLevel::Basic | DetailLevel::Summary
        )
    {
        notice(&format!(
            "vimanam: --required-only has no effect at --detail {detail_name}; use --detail standard or full."
        ));
    }

    config
}

fn parse_source_label(value: &str) -> Result<String, String> {
    if value.trim().is_empty() {
        return Err("--source-label must not be empty or whitespace-only".to_string());
    }
    if value.chars().any(char::is_control) {
        return Err("--source-label must not contain control characters".to_string());
    }
    if value.starts_with('-') {
        return Err("--source-label must not start with '-'".to_string());
    }
    Ok(value.to_string())
}

fn parse_chars_per_token(raw: &str) -> Result<f64, String> {
    let value: f64 = raw.parse().map_err(|_| {
        format!(
            "expected a finite number >= {} for characters per token, got {raw:?}",
            TokenEstimator::MIN_CHARS_PER_TOKEN
        )
    })?;
    TokenEstimator::with_chars_per_token(value).map_err(|err| err.to_string())?;
    Ok(value)
}

/// Parses an `--operation` value: a method and a path separated by the first
/// run of whitespace. The method is uppercased (as `--method-filter` does); the
/// path is kept verbatim and must start with `/`. A usage error (exit 2) names
/// the expected form.
fn parse_operation(value: &str) -> Result<OperationRef, String> {
    let usage = || {
        format!(
            "expected \"METHOD /path\" (for example \"GET /users/{{id}}\") or \
             \"METHOD webhooks/NAME\" (for example \"POST webhooks/newPet\"), got {value:?}"
        )
    };
    let (method, rest) = value.split_once(char::is_whitespace).ok_or_else(usage)?;
    let path = rest.trim_start();
    // A webhook operation's identity is `webhooks/NAME` (#167): it has no
    // HTTP path, and OAS 3.1.1 §4.8.8 requires a path field name to start
    // with `/`, so the two forms cannot collide.
    let webhook = path
        .strip_prefix("webhooks/")
        .is_some_and(|name| !name.is_empty());
    if method.is_empty()
        || !method.chars().all(|c| c.is_ascii_alphabetic())
        || !(path.starts_with('/')
            || webhook
            || ((method.eq_ignore_ascii_case("RPC")
                || ["QUERY", "MUTATION", "SUBSCRIPTION"]
                    .iter()
                    .any(|m| method.eq_ignore_ascii_case(m)))
                && !path.is_empty()
                && path
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')))
    {
        return Err(usage());
    }
    Ok(OperationRef {
        method: method.to_ascii_uppercase(),
        path: path.to_string(),
    })
}

/// The `--detail` value name as the user spells it (e.g. `standard`), for stderr
/// messages. Matches the kebab-case names clap derives for [`DetailLevelArg`].
fn detail_arg_name(detail: DetailLevelArg) -> &'static str {
    match detail {
        DetailLevelArg::Summary => "summary",
        DetailLevelArg::Basic => "basic",
        DetailLevelArg::Standard => "standard",
        DetailLevelArg::Full => "full",
    }
}

impl From<SplitArg> for crate::models::SplitMode {
    fn from(value: SplitArg) -> Self {
        match value {
            SplitArg::Service => Self::Service,
            SplitArg::Tag => Self::Tag,
            SplitArg::Endpoint => Self::Endpoint,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::assert_matches;

    #[test]
    fn test_detail_level_conversion() {
        let cli = Cli {
            input: Some(PathBuf::from("spec.json")),
            proto_paths: Vec::new(),
            command: None,
            output: None,
            split: None,
            output_mode: None,
            overview_max_tokens: None,
            method: false,
            group_by: GroupByArg::Service,
            flat: false,
            service_filter: None,
            path_filter: None,
            method_filter: None,
            operations: Vec::new(),
            operation_ids: Vec::new(),
            include_operations: Vec::new(),
            include_operation_ids: Vec::new(),
            exclude_extensions: Vec::new(),
            exclude_deprecated: false,
            required_only: false,
            detail: DetailLevelArg::Summary,
            include_schemas: false,
            inline_schemas: false,
            schema_depth: None,
            schema_names: Vec::new(),
            schema_fields: Vec::new(),
            include_examples: false,
            include_auth: false,
            toc: false,
            no_toc: false,
            sort: SortArg::Alpha,
            max_tokens: None,
            token_estimator: TokenEstimatorArg::Default,
            chars_per_token: None,
            no_report: false,
            no_retrieval_hints: false,
            source_label: None,
            stats: false,
            costs: false,
        };

        let config = build_config(&cli, &mut |_| {});
        assert_matches!(config.detail_level, DetailLevel::Summary);

        let mut cli_basic = cli;
        cli_basic.detail = DetailLevelArg::Basic;
        let config_basic = build_config(&cli_basic, &mut |_| {});
        assert_matches!(config_basic.detail_level, DetailLevel::Basic);
    }

    #[test]
    fn parse_source_label_accepts_and_rejects_matrix() {
        for good in [
            "api",
            "docs/api.json",
            "dir\\api",
            "a-b",
            "my docs/'v1'",
            "a\"b",
            "a$b",
            "a`b",
            "a;b",
            "a*b",
            "a&b",
            "a|b",
            "a<b>c",
            "a(b)c",
            "a#b",
            "~a",
            " x ",
        ] {
            assert_eq!(parse_source_label(good).unwrap(), good, "{good:?}");
        }
        for bad in [
            "",
            "   ",
            "\u{2003}",
            "a\nb",
            "a\rb",
            "a\tb",
            "\u{7f}",
            "-x",
            "-",
            "--",
            "--no-report",
        ] {
            assert!(parse_source_label(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn source_label_flag_round_trips_and_conflicts() {
        for label in [
            "api",
            "docs/api.json",
            "my docs/'v1'",
            "a$b",
            "a|b",
            "a<b>c",
            " x ",
        ] {
            let cli = Cli::try_parse_from(["vimanam", label, "--no-report"]).unwrap();
            assert_eq!(cli.input, Some(PathBuf::from(label)), "{label:?}");
            let cli = Cli::try_parse_from(["vimanam", "spec.json", "--source-label", label])
                .unwrap_or_else(|e| panic!("{label:?}: {e}"));
            assert_eq!(cli.source_label.as_deref(), Some(label), "{label:?}");
            assert!(!cli.no_retrieval_hints);
        }
        assert!(
            Cli::try_parse_from([
                "vimanam",
                "spec.json",
                "--source-label",
                "api",
                "--no-retrieval-hints"
            ])
            .is_err()
        );
        // Attached leading-dash values reach the parser and are rejected.
        assert!(Cli::try_parse_from(["vimanam", "spec.json", "--source-label=-x"]).is_err());
        // Space form is rejected by clap as an unexpected argument.
        assert!(Cli::try_parse_from(["vimanam", "spec.json", "--source-label", "-x"]).is_err());
    }

    #[test]
    fn parse_operation_splits_on_first_whitespace_run() {
        let op = parse_operation("get \t /users/{id}").unwrap();
        assert_eq!(op.method, "GET");
        assert_eq!(op.path, "/users/{id}");
        // Everything after the first whitespace run is the path, verbatim.
        let op = parse_operation("POST /a,b c").unwrap();
        assert_eq!(op.path, "/a,b c");
    }

    #[test]
    fn parse_operation_rejects_malformed_values() {
        for bad in ["GET", "/users", "GET users", " GET /users", "", "G3T /x"] {
            assert!(parse_operation(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn surface_args_parse_visible_flags_and_hidden_markdown_flags() {
        let cli = Cli::try_parse_from([
            "vimanam",
            "surface",
            "spec.json",
            "-I",
            "proto",
            "-o",
            "out.json",
            "--include-extensions",
            "x-owner",
            "--exclude-extension",
            "x-internal=true",
            "--no-report",
            "--contract",
            "2",
        ])
        .unwrap();
        let Some(Commands::Surface(args)) = cli.command else {
            panic!("expected surface subcommand");
        };
        assert_eq!(args.input, PathBuf::from("spec.json"));
        assert_eq!(args.proto_paths, [PathBuf::from("proto")]);
        assert_eq!(args.output, Some(PathBuf::from("out.json")));
        assert_eq!(args.include_extensions, ["x-owner"]);
        assert_eq!(args.exclude_extensions, ["x-internal=true"]);
        assert!(args.no_report);
        assert_eq!(args.contract, 2);
        assert_eq!(args.markdown_only.first_present(), None);

        for (argv, expected) in [
            (vec!["--stats", "-o", "out"], "--stats"),
            (vec!["--costs", "-o", "out"], "--costs"),
            (vec!["--detail", "summary"], "--detail"),
            (vec!["--group-by", "service"], "--group-by"),
            (vec!["--sort", "alpha"], "--sort"),
            (vec!["--token-estimator", "default"], "--token-estimator"),
            (vec!["--toc"], "--toc"),
            (vec!["--no-toc"], "--no-toc"),
            (vec!["--operation", "GET /x"], "--operation"),
            (vec!["--split", "service", "-o", "out"], "--split"),
            (vec!["--source-label", "api"], "--source-label"),
            (vec!["--no-retrieval-hints"], "--no-retrieval-hints"),
        ] {
            let mut full = vec!["vimanam", "surface", "spec.json"];
            full.extend(argv);
            let cli = Cli::try_parse_from(full).unwrap();
            let Some(Commands::Surface(args)) = cli.command else {
                panic!("expected surface subcommand");
            };
            assert_eq!(args.markdown_only.first_present(), Some(expected));
        }
        assert!(
            Cli::try_parse_from(["vimanam", "surface", "spec.json", "--contract", "1"]).is_ok()
        );
        assert!(
            Cli::try_parse_from(["vimanam", "surface", "spec.json", "--contract", "3"]).is_err()
        );
        assert!(
            Cli::try_parse_from(["vimanam", "surface", "spec.json", "--format", "json"]).is_err()
        );
    }

    #[test]
    fn completion_command_rebuilds_surface_with_only_visible_args() {
        let visible = completion_command();
        let surface = visible
            .get_subcommands()
            .find(|cmd| cmd.get_name() == "surface")
            .expect("surface subcommand");
        let names: Vec<_> = surface
            .get_arguments()
            .filter_map(|arg| arg.get_long())
            .collect();
        for name in [
            "proto-path",
            "output",
            "exclude-extension",
            "include-extensions",
        ] {
            assert!(names.contains(&name), "missing visible {name}");
        }
        for arg in surface.get_arguments() {
            assert!(
                !arg.is_hide_set(),
                "hidden arg leaked into completion command: {arg:?}"
            );
        }
        let real = Cli::command();
        let real_surface = real
            .get_subcommands()
            .find(|cmd| cmd.get_name() == "surface")
            .expect("surface subcommand");
        assert!(
            real_surface
                .get_arguments()
                .any(|arg| arg.get_long() == Some("contract") && arg.is_hide_set()),
            "real command keeps hidden compatibility args for parsing"
        );
    }
}
