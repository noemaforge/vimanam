//! The spec-version-agnostic intermediate representation the generator reads.

use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::Arc;

use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::schema::Schema;
use super::spec::{Example, License, Parameter, Response};

/// A tag-derived service used to group operations.
#[derive(Debug, Clone)]
pub struct Service {
    /// The declared name.
    pub name: String,
    /// Optional source description.
    pub description: Option<String>,
}

/// The operation surface an endpoint came from (#167): the Paths Object, or
/// the Webhooks Object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OperationSurface {
    /// An operation of the Paths Object: the client sends the request.
    #[default]
    Path,
    /// A webhook (OAS 3.1.1 §4.8.1): a request the API provider initiates and
    /// the consumer implements, so its body and parameters behave as a
    /// response and its responses as a request.
    Webhook,
}

/// A Security Requirement Object: the names of the security schemes a caller
/// has to satisfy together, each with the scopes (or, since OpenAPI 3.1, the
/// roles) it needs. Empty when the caller may send nothing.
///
/// Sorted by name, one entry each. Specs repeat these small lists on every
/// operation, and a map would take ten times the memory.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SecurityRequirement(Vec<(String, Vec<String>)>);

impl Deref for SecurityRequirement {
    type Target = [(String, Vec<String>)];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Of entries with one name, the last one counts, as in a JSON object.
impl FromIterator<(String, Vec<String>)> for SecurityRequirement {
    fn from_iter<I: IntoIterator<Item = (String, Vec<String>)>>(entries: I) -> Self {
        SecurityRequirement(
            BTreeMap::from_iter(entries)
                .into_iter()
                .map(|(name, mut scopes)| {
                    scopes.shrink_to_fit();
                    (name, scopes)
                })
                .collect(),
        )
    }
}

impl Serialize for SecurityRequirement {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.iter().map(|(name, scopes)| (name, scopes)))
    }
}

impl<'de> Deserialize<'de> for SecurityRequirement {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        BTreeMap::deserialize(deserializer).map(Self::from_iter)
    }
}

/// A security scheme as the source defines it (an entry of `securitySchemes`
/// or `securityDefinitions`).
#[derive(Debug, Clone)]
pub struct SecurityDefinition {
    /// The JSON pointer of the entry in the document.
    pub pointer: String,
    /// The definition, that of the scheme it leads to for a `$ref` to anything
    /// in the document. All references to one scheme share it. A
    /// `$ref` in the place of `flows` or of a flow is replaced by what it names.
    /// With [`Self::unresolved`], the reference that leads no further is in it.
    pub definition: Arc<serde_json::Value>,
    /// The references on the way to the definition, the entry's own one first.
    pub reference: Option<Arc<SchemeReference>>,
    /// Why the definition is not known, when it is behind a `$ref` that cannot
    /// be followed.
    pub unresolved: Option<Arc<UnresolvedReference>>,
}

/// A `$ref` on the way from a security scheme to its definition.
#[derive(Clone)]
pub struct SchemeReference {
    /// The fields written beside the `$ref`. They don't change what the scheme
    /// is (OAS 3.1.1 §4.8.23), but can say whose it is.
    pub beside: serde_json::Map<String, serde_json::Value>,
    /// The next reference, which other schemes can lead through too.
    pub next: Option<Arc<SchemeReference>>,
}

/// Thousands of references can follow each other, so none of these recurses.
impl std::fmt::Debug for SchemeReference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SchemeReference")
            .field("beside", &self.beside)
            .finish_non_exhaustive()
    }
}

impl Drop for SchemeReference {
    fn drop(&mut self) {
        let mut next = self.next.take();
        while let Some(mut link) = next.and_then(Arc::into_inner) {
            next = link.next.take();
        }
    }
}

/// A `$ref` that cannot be followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresolvedReference {
    /// The reference as written.
    pub reference: String,
    /// Why it cannot be followed.
    pub reason: UnresolvedReason,
}

impl UnresolvedReference {
    #[cfg_attr(not(feature = "openapi"), allow(dead_code))]
    pub(crate) fn new(reference: &str, reason: UnresolvedReason) -> Arc<Self> {
        Arc::new(UnresolvedReference {
            reference: reference.to_string(),
            reason,
        })
    }
}

/// Why a `$ref` cannot be followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum UnresolvedReason {
    /// It names something in another document, which is not read.
    OtherDocument,
    /// The document has nothing at that place.
    Missing,
    /// It leads back to itself.
    Circular,
    /// What it names is not an object, or it stands where OpenAPI has none.
    NotAScheme,
    /// What it names is too large to be a security scheme.
    TooLarge,
}

/// An operation normalized across OpenAPI versions.
#[derive(Debug, Clone)]
pub struct Endpoint {
    /// Exact path template from the spec, without Swagger 2 basePath. A
    /// webhook's is its identity string `webhooks/NAME` (#167): OAS 3.1.1
    /// §4.8.8 requires a path field name to start with `/`, so the two cannot
    /// collide.
    pub path: String,
    /// Uppercase HTTP method.
    pub method: String,
    /// Which object the operation came from.
    pub surface: OperationSurface,
    /// The Path Item's own `servers` (OAS 3.1.1 §4.8.9), the effective base
    /// URLs for this operation when present; empty when it inherits the root
    /// `servers`.
    pub servers: Vec<String>,
    /// Service/tag names assigned to the operation.
    pub services: Vec<String>, // References to service names
    /// Optional operation summary.
    pub summary: Option<String>,
    /// Optional source description.
    pub description: Option<String>,
    /// Optional operationId exactly as declared.
    pub operation_id: Option<String>,
    /// Merged parameters, including synthetic OAS3 request-body parameters.
    pub parameters: Vec<Parameter>,
    /// Responses keyed by status code in declaration order.
    pub responses: IndexMap<String, Response>,
    /// Whether the operation is marked deprecated.
    pub deprecated: bool,
    /// The operation's own `security`, whose alternatives replace those of
    /// [`ApiDocumentation::security`]; an empty list asks for nothing. `None`
    /// when the operation inherits the document's.
    pub security: Option<Arc<[SecurityRequirement]>>,
    // True when the operation declared no usable tags and the parser attributed
    // it to the default service. `services` alone can't reveal this: the default
    // is the first declared tag, so an untagged endpoint looks identical to one
    // explicitly tagged with it. The spec hygiene report reads this flag.
    /// Whether missing usable tags required attribution to a default service.
    pub untagged: bool,
    /// Vendor extensions (`x-*`) and unknown operation-level fields in deterministic key order.
    pub extensions: IndexMap<String, serde_json::Value>,
}

/// Method names used by GraphQL root operations in [`Endpoint::method`].
pub(crate) const GRAPHQL_OPERATION_METHODS: [&str; 3] = ["QUERY", "MUTATION", "SUBSCRIPTION"];

impl Endpoint {
    /// The webhook's key when this endpoint is a webhook, `None` for a path
    /// operation. The key is exactly as written in `webhooks` (an `x-` name
    /// included: §4.8.1 gives that object no extension clause).
    pub fn webhook_name(&self) -> Option<&str> {
        match self.surface {
            OperationSurface::Webhook => self.path.strip_prefix("webhooks/"),
            OperationSurface::Path => None,
        }
    }
}

/// Configuration for documentation generation
#[derive(Debug, Clone)]
pub struct DocConfig {
    /// How rendered operations are grouped.
    pub group_by: GroupBy,
    /// Optional service/tag names to include.
    pub service_filter: Option<Vec<String>>,
    /// Optional substring that must occur in the operation path.
    pub path_filter: Option<String>,
    /// Optional uppercase HTTP methods to include.
    pub method_filter: Option<Vec<String>>,
    // Exact operations picked with `--operation`/`--operation-id`; `None` when
    // neither flag was given. ANDed with the other filters.
    /// Exact operation selections; matching either set includes the operation.
    pub operation_selector: Option<OperationSelector>,
    /// Exact operations kept even though `method_filter` would remove them
    /// (`--include-operation`/`--include-operation-id`). They widen only the
    /// method filter: every other filter, and `operation_selector`, still
    /// applies to them.
    pub method_exceptions: Option<OperationSelector>,
    /// The `KEY=VALUE` vendor-extension exclusions already applied to the
    /// document, repeated in generated retrieval commands so following one
    /// never brings an excluded operation back. Rendering does not apply them:
    /// filter the document first with [`crate::diff::exclude_extensions`].
    pub applied_extension_exclusions: Vec<String>,
    /// Omit deprecated operations.
    pub exclude_deprecated: bool,
    /// Show only required parameters at standard/full detail.
    pub required_only: bool,
    /// Requested detail; token budgets may reduce it for operation reads.
    pub detail_level: DetailLevel,
    /// Include schemas at full detail.
    pub include_schemas: bool,
    // Expand every `$ref` inline at each use site instead of linking to a shared
    // "Schema Definitions" section (the fully self-contained output).
    /// Expand references at each use site instead of linking definitions.
    pub inline_schemas: bool,
    /// Maximum schema traversal edges from a root, in `0..=24`. When unset, a
    /// selected slice whose roots reach more than 200 component schemas is
    /// rendered at depth 2 (with a notice); everything else is unbounded.
    pub schema_depth: Option<usize>,
    /// Named schemas to render independently of endpoint reachability.
    pub schema_names: Vec<String>,
    /// Subtree selectors in `NAME#JSON_POINTER` form, retaining ancestor metadata.
    pub schema_fields: Vec<String>,
    /// Token substituted for the input path in retrieval commands: the input
    /// path as typed by default, or the `--source-label` value. Library callers
    /// may leave `None` (renderers then fall back to `spec.json` or, in split
    /// trees, the input path). Split trees honor this field for their source
    /// token (previously they ignored it and always used the input path).
    pub source_path: Option<String>,
    /// Whether the source input is a `.proto` file; controls `-I` import-root
    /// flags in retrieval commands independently of the `source_path` label
    /// (a label need not end in `.proto`). `None` preserves the pre-#239 legacy
    /// fallback: each call site tests its emitted source token's extension for
    /// `.proto` (schema contexts/selection: `source_path` or `spec.json`;
    /// split: the `input` path). The CLI always sets `Some(actual_from_cli_input)`.
    pub source_is_proto: Option<bool>,
    /// Emit `vimanam ...` source-retrieval commands in depth-truncation rows,
    /// schema read blocks, and split/Skill notices. On by default;
    /// `--no-retrieval-hints` turns them off.
    pub retrieval_hints: bool,
    /// Protobuf import roots repeated in source retrieval commands.
    pub proto_paths: Vec<String>,
    /// Include examples at full detail.
    pub include_examples: bool,
    /// Include server and authentication metadata.
    pub include_auth: bool,
    /// Include a table of contents.
    pub include_toc: bool,
    /// Order of rendered operations.
    pub sort_method: SortMethod,
    // When set, the generator renders at progressively lower detail until the
    // estimated token count fits this budget (`--max-tokens`).
    /// Approximate body budget using [`Self::token_estimator`]; explicit schema reads remain intact.
    pub max_tokens: Option<usize>,
    /// Heuristic character-to-token estimator (`chars / 4` by default).
    pub token_estimator: TokenEstimator,
    // Append the spec hygiene report after the documentation (on by default;
    // `--no-report` turns it off).
    /// Append hygiene in the CLI adapter; body-only Markdown rendering ignores this flag.
    pub include_report: bool,
}

/// Heuristic character-to-token estimator used for `--max-tokens`,
/// `--overview-max-tokens`, `--stats`, `--costs`, and Skill hub read estimates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum TokenEstimator {
    /// Default `chars / 4` heuristic, rounded up (tracks `o200k_base` within ~3%
    /// on Vimanam Markdown).
    #[default]
    Default,
    /// Calibrated Anthropic Claude estimator (`chars / 2.4`, rounded up —
    /// `~1.67x` default `chars / 4`, calibrated to the empirical `1.61x`
    /// Claude-to-`o200k_base` Vimanam Markdown median).
    Claude,
    /// Custom positive finite characters-per-token divisor (`chars / r`,
    /// rounded up).
    CharsPerToken(f64),
}

impl TokenEstimator {
    /// Minimum finite characters-per-token divisor accepted by
    /// [`Self::with_chars_per_token`] and `--chars-per-token`.
    pub const MIN_CHARS_PER_TOKEN: f64 = 0.01;

    /// Construct a custom `chars / divisor` estimator, rejecting non-finite
    /// divisors or divisors below [`Self::MIN_CHARS_PER_TOKEN`] (`0.01`).
    pub fn with_chars_per_token(divisor: f64) -> anyhow::Result<Self> {
        anyhow::ensure!(
            divisor.is_finite() && divisor >= Self::MIN_CHARS_PER_TOKEN,
            "characters-per-token divisor must be a finite number >= {}, got {divisor}",
            Self::MIN_CHARS_PER_TOKEN
        );
        Ok(Self::CharsPerToken(divisor))
    }

    fn valid_custom_divisor(divisor: f64) -> Option<f64> {
        (divisor.is_finite() && divisor >= Self::MIN_CHARS_PER_TOKEN && divisor != 4.0)
            .then_some(divisor)
    }

    /// Estimate tokens for `chars` Unicode scalar values, rounded up.
    pub fn estimate_chars(self, chars: usize) -> usize {
        if chars == 0 {
            return 0;
        }
        match self {
            Self::Default => chars.div_ceil(4),
            // Exact rational `chars / 2.4 == (chars * 5) / 12` avoids IEEE-754
            // rounding drift at multiples of 2.4 (e.g. 24 chars -> 10 tokens).
            Self::Claude => ((chars as u128 * 5).div_ceil(12)) as usize,
            Self::CharsPerToken(divisor) => match Self::valid_custom_divisor(divisor) {
                None => chars.div_ceil(4),
                Some(2.4) => ((chars as u128 * 5).div_ceil(12)) as usize,
                Some(d) => ((chars as f64) / d).ceil() as usize,
            },
        }
    }

    /// Human-readable formula used in Skill hub headers (for example
    /// `"characters/4"` or `"characters/2.4"`).
    pub(crate) fn characters_formula(self) -> String {
        match self {
            Self::Default => "characters/4".to_string(),
            Self::Claude => "characters/2.4".to_string(),
            Self::CharsPerToken(divisor) => match Self::valid_custom_divisor(divisor) {
                None => "characters/4".to_string(),
                Some(d) => format!("characters/{d}"),
            },
        }
    }

    /// Short formula used in `--costs` preamble.
    #[cfg(feature = "cli")]
    pub(crate) fn short_formula(self) -> String {
        match self {
            Self::Default => "chars/4".to_string(),
            Self::Claude => "chars/2.4 (claude preset)".to_string(),
            Self::CharsPerToken(divisor) => match Self::valid_custom_divisor(divisor) {
                None => "chars/4".to_string(),
                Some(d) => format!("chars/{d}"),
            },
        }
    }
}

/// Whether `source` names a `.proto` input (ASCII case-insensitive extension).
/// Shared by CLI config and the `source_is_proto: None` legacy fallback.
pub(crate) fn is_proto_source(source: &str) -> bool {
    std::path::Path::new(source)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("proto"))
}

impl DocConfig {
    /// A configuration that covers the whole spec at the richest detail level:
    /// no filters, `--detail full --include-schemas`, default grouping and
    /// sorting, no token budget, no hygiene report. `diff --report` uses it so
    /// the hygiene and token deltas describe the complete documents.
    pub fn unfiltered() -> Self {
        Self {
            group_by: GroupBy::Service,
            service_filter: None,
            path_filter: None,
            method_filter: None,
            operation_selector: None,
            method_exceptions: None,
            applied_extension_exclusions: Vec::new(),
            exclude_deprecated: false,
            required_only: false,
            detail_level: DetailLevel::Full,
            include_schemas: true,
            inline_schemas: false,
            schema_depth: None,
            schema_names: Vec::new(),
            schema_fields: Vec::new(),
            source_path: None,
            source_is_proto: None,
            retrieval_hints: true,
            proto_paths: Vec::new(),
            include_examples: false,
            include_auth: false,
            include_toc: true,
            sort_method: SortMethod::Alphabetical,
            max_tokens: None,
            token_estimator: TokenEstimator::Default,
            include_report: false,
        }
    }
}

/// One `--operation` value: an uppercased HTTP method and a path template that
/// must equal [`Endpoint::path`] byte for byte.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OperationRef {
    /// Uppercase HTTP method.
    pub method: String,
    /// Exact path template from the spec, without Swagger 2 basePath.
    pub path: String,
}

impl OperationRef {
    /// Whether the exact selector includes the given endpoint.
    pub fn matches(&self, endpoint: &Endpoint) -> bool {
        endpoint.method == self.method && endpoint.path == self.path
    }
}

impl std::fmt::Display for OperationRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.method, self.path)
    }
}

/// The exact-operation selection from `--operation` and `--operation-id`. An
/// endpoint is selected when it matches any entry of either set (a union).
/// `IndexSet` keeps the order the values were given, so the unmatched-selector
/// error lists them deterministically.
#[derive(Debug, Clone, Default)]
pub struct OperationSelector {
    /// Exact method/path selections in insertion order.
    pub operations: IndexSet<OperationRef>,
    /// Case-sensitive operationId selections in insertion order.
    pub operation_ids: IndexSet<String>,
}

impl OperationSelector {
    /// Whether the exact selector includes the given endpoint.
    pub fn matches(&self, endpoint: &Endpoint) -> bool {
        self.operations.iter().any(|op| op.matches(endpoint))
            || endpoint
                .operation_id
                .as_ref()
                .is_some_and(|id| self.operation_ids.contains(id))
    }
}

/// Grouping strategy for Markdown operation context.
#[derive(Debug, Clone, PartialEq)]
pub enum GroupBy {
    /// Group by tag-derived service.
    Service,
    /// Group by HTTP method.
    Method,
    /// Group by path hierarchy.
    Path,
    /// Render a flat operation list.
    Flat,
}

/// Amount of information included in operation context.
#[derive(Debug, Clone, PartialEq)]
pub enum DetailLevel {
    /// Render only operation navigation.
    Summary,
    /// Render operation headings and summaries.
    Basic,
    /// Also render descriptions and parameter tables.
    Standard,
    /// Render full detail, including enabled schemas and examples.
    Full,
}

/// Operation ordering within a rendered group.
#[derive(Debug, Clone, PartialEq)]
pub enum SortMethod {
    /// Sort lexically by operation path.
    Alphabetical,
    /// Sort by path length.
    PathLength,
    /// Preserve spec declaration order.
    None,
}

/// A `definitions` entry that does not deserialise as a [`Schema`] (#188),
/// kept exactly as written.
#[derive(Debug, Clone, PartialEq)]
pub struct UnparsedSchema {
    /// The entry as written.
    pub value: serde_json::Value,
    /// Why it does not deserialise.
    pub error: String,
}

/// Which `unevaluated*` keywords (JSON Schema 2020-12 §11) an OpenAPI document
/// writes, anywhere in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Unevaluated {
    /// `unevaluatedProperties`.
    pub(crate) properties: bool,
    /// `unevaluatedItems`.
    pub(crate) items: bool,
}

impl Unevaluated {
    /// Of a document whose text is not known: it may write both.
    pub(crate) const UNKNOWN: Self = Unevaluated {
        properties: true,
        items: true,
    };

    #[cfg(feature = "openapi")]
    fn of(text: &str) -> Self {
        Unevaluated {
            properties: text.contains("unevaluatedProperties"),
            items: text.contains("unevaluatedItems"),
        }
    }

    /// What either of two documents writes.
    pub(crate) fn or(self, other: Self) -> Self {
        Unevaluated {
            properties: self.properties || other.properties,
            items: self.items || other.items,
        }
    }
}

/// The text an OpenAPI document was parsed from, which keeps the references
/// the typed model has no field for (a multipart `encoding` block, a header's
/// `content`). [`crate::diff::exclude_extensions`] reads it to find every type
/// an operation uses; nothing else does. The default is a document without a
/// source, for callers that build an [`ApiDocumentation`] themselves.
#[derive(Clone)]
pub struct SourceText {
    text: Option<(std::sync::Arc<str>, SourceSyntax)>,
    /// Found out when the document is parsed, whether or not its text is kept.
    unevaluated: Unevaluated,
    siblings_apply: bool,
}

impl Default for SourceText {
    fn default() -> Self {
        SourceText {
            text: None,
            unevaluated: Unevaluated::UNKNOWN,
            siblings_apply: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(feature = "openapi"), allow(dead_code))]
pub(crate) enum SourceSyntax {
    Json,
    Yaml,
}

impl SourceText {
    #[cfg(feature = "openapi")]
    pub(crate) fn new(text: &str, syntax: SourceSyntax, keep: bool, version: &str) -> Self {
        SourceText {
            siblings_apply: version
                .strip_prefix("3.")
                .is_some_and(|minor| !minor.starts_with('0')),
            text: keep.then(|| (text.into(), syntax)),
            unevaluated: Unevaluated::of(text),
        }
    }

    pub(crate) fn unevaluated(&self) -> Unevaluated {
        self.unevaluated
    }

    /// Whether the keywords beside a `$ref` in a schema hold as well as those of its
    /// target, as from OpenAPI 3.1 on. Before that they are ignored, though many tools
    /// read them. `false` when the version is not known.
    pub(crate) fn siblings_apply(&self) -> bool {
        self.siblings_apply
    }

    /// The source as generic JSON, borrowed from the text. `None` without a source, or for a YAML
    /// document JSON cannot represent (a `null` or sequence key), in which case
    /// only the references of the typed model are known.
    pub(crate) fn read(&self) -> Option<super::SourceNode<'_>> {
        let (text, syntax) = self.text.as_ref()?;
        read_source(text, *syntax)
    }
}

/// [`SourceText::read`] of `text`.
pub(crate) fn read_source(text: &str, syntax: SourceSyntax) -> Option<super::SourceNode<'_>> {
    let read = match syntax {
        SourceSyntax::Json => serde_json::from_str(text).map_err(|error| error.to_string()),
        #[cfg(all(feature = "yaml", feature = "openapi"))]
        SourceSyntax::Yaml => {
            serde_saphyr::from_str_with_options(text, crate::utils::yaml_options())
                .map_err(|error| error.to_string())
        }
        #[cfg(not(all(feature = "yaml", feature = "openapi")))]
        SourceSyntax::Yaml => Err("the `yaml` feature is disabled".to_owned()),
    };
    read.inspect_err(|error| {
        log::warn!("Cannot re-read the source document to find its references: {error}");
    })
    .ok()
}

impl std::fmt::Debug for SourceText {
    /// The size only: the text is the whole input document.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let bytes = self.text.as_ref().map(|(text, _)| text.len());
        f.debug_struct("SourceText").field("bytes", &bytes).finish()
    }
}

/// Intermediate representation for documentation generation
#[derive(Debug, Clone)]
pub struct ApiDocumentation {
    /// Declared title.
    pub title: String,
    /// API version declared by the source spec.
    pub version: String,
    /// Optional source description.
    pub description: Option<String>,
    /// `info.summary` (OAS 3.1.1 §4.8.2), rendered beside the title.
    pub summary: Option<String>,
    /// `info.license` (OAS 3.1.1 §4.8.4), rendered as the licence line.
    pub license: Option<License>,
    /// `jsonSchemaDialect` as declared (OAS 3.1.1 §4.8.1), the default
    /// dialect of every Schema Object in the document.
    pub json_schema_dialect: Option<String>,
    /// Declared and inferred services in source order.
    pub services: Vec<Service>,
    /// Operations in source order.
    pub endpoints: Vec<Endpoint>,
    /// Resolved server URLs.
    pub servers: Vec<String>,
    /// Authentication scheme descriptions keyed by name.
    pub security_schemes: IndexMap<String, String>,
    /// The same schemes as the source defines them. `diff` compares them.
    pub security_definitions: IndexMap<String, SecurityDefinition>,
    /// The document's own `security`: the alternatives an operation without
    /// [`Endpoint::security`] accepts.
    pub security: Option<Arc<[SecurityRequirement]>>,
    /// Reusable schemas keyed by name in declaration order.
    pub schemas: IndexMap<String, Schema>,
    /// `definitions` entries that do not deserialise as a [`Schema`] (#188),
    /// keyed by name in declaration order. Rendering leaves them out;
    /// `diff` compares them as written and names them in its report.
    pub unparsed_schemas: IndexMap<String, UnparsedSchema>,
    /// Every local `#/…` reference target the document uses that is not a
    /// declared component, decoded, as a schema (#167). Keyed by the decoded
    /// pointer text including its leading `/` (`/$defs/X`), in first-reference
    /// order. It is what makes `#/$defs/X` a pair rather than an inline
    /// without retaining the whole raw document; memory is bounded by the
    /// number of distinct local references. A pointer whose target does not
    /// deserialise as a schema is not retained, so its reference stays literal
    /// and is compared as written.
    pub pointer_targets: IndexMap<String, Schema>,
    // Reusable examples (`components/examples`), keyed by name for `$ref` lookups.
    /// Named source examples in declaration order.
    pub examples: IndexMap<String, Example>,
    /// Service names explicitly declared at top-level `spec.tags` (or format
    /// equivalent), so [`crate::diff::exclude_extensions`] keeps declared
    /// services while pruning services inferred solely from excluded
    /// operations. Callers constructing `ApiDocumentation` directly may leave
    /// this empty or populate it with declared service names.
    pub declared_services: IndexSet<String>,
    /// The text the document was parsed from. Callers constructing
    /// `ApiDocumentation` directly use `SourceText::default()`.
    pub source: SourceText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(feature = "cli"), allow(dead_code))]
pub(crate) enum SplitMode {
    Service,
    Tag,
    Endpoint,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_invalid_chars_per_token_falls_back_consistently_for_math_and_formulas() {
        for bad in [
            0.0,
            -0.0,
            -1.0,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            1e-6,
            1e-20,
            0.0099,
            4.0,
        ] {
            let est = TokenEstimator::CharsPerToken(bad);
            assert_eq!(
                est.estimate_chars(100),
                25,
                "fallback math mismatch for {bad:?}"
            );
            assert_eq!(
                est.characters_formula(),
                "characters/4",
                "characters_formula mismatch for {bad:?}"
            );
            #[cfg(feature = "cli")]
            assert_eq!(
                est.short_formula(),
                "chars/4",
                "short_formula mismatch for {bad:?}"
            );
        }

        let min = TokenEstimator::with_chars_per_token(TokenEstimator::MIN_CHARS_PER_TOKEN)
            .expect("MIN_CHARS_PER_TOKEN must be accepted");
        assert_eq!(min.estimate_chars(1), 100);
        assert_eq!(min.characters_formula(), "characters/0.01");
        #[cfg(feature = "cli")]
        assert_eq!(min.short_formula(), "chars/0.01");
    }
}
