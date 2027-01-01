//! Protocol Buffers and gRPC adapter. Both `.proto` source compilation and
//! descriptor decoding run in pure Rust without requiring external `protoc`.
use super::*;
use anyhow::{Context, Result};
use prost::Message;
use prost_reflect::{DescriptorPool, DynamicMessage, Kind, ReflectMessage};
use protox::{
    Compiler,
    file::{
        ChainFileResolver, File as ProtoxFile, FileResolver, GoogleFileResolver,
        IncludeFileResolver,
    },
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

fn default_value(value: prost_reflect::Value) -> Value {
    use prost_reflect::Value as V;
    let (kind, value) = match value {
        V::Bool(v) => ("bool", json!(v)),
        V::I32(v) => ("i32", json!(v)),
        V::I64(v) => ("i64", json!(v)),
        V::U32(v) => ("u32", json!(v)),
        V::U64(v) => ("u64", json!(v)),
        V::F32(v) if v.is_nan() => ("f32", json!("NaN")),
        V::F32(v) if v == f32::INFINITY => ("f32", json!("Infinity")),
        V::F32(v) if v == f32::NEG_INFINITY => ("f32", json!("-Infinity")),
        V::F32(v) => ("f32", json!(v)),
        V::F64(v) if v.is_nan() => ("f64", json!("NaN")),
        V::F64(v) if v == f64::INFINITY => ("f64", json!("Infinity")),
        V::F64(v) if v == f64::NEG_INFINITY => ("f64", json!("-Infinity")),
        V::F64(v) => ("f64", json!(v)),
        V::String(v) => ("string", json!(v)),
        V::Bytes(v) => (
            "bytes",
            json!(v.iter().map(|b| format!("{b:02x}")).collect::<String>()),
        ),
        V::EnumNumber(v) => ("enum", json!(v)),
        V::Message(_) => ("message", Value::Null),
        V::List(v) => (
            "list",
            json!(v.into_iter().map(default_value).collect::<Vec<_>>()),
        ),
        V::Map(v) => ("map", json!(v.len())),
    };
    json!({"kind":kind,"value":value})
}

/// Decoded descriptors, retaining original bytes (including unknown options).
#[derive(Debug, Clone)]
pub struct Document {
    /// Exact descriptor set, including imported files and unknown fields.
    pub descriptor_bytes: Vec<u8>,
    /// Reflection pool preserving custom options and descriptor metadata.
    pub pool: DescriptorPool,
}
impl Document {
    /// Decode a complete FileDescriptorSet. Imports must be included.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let metadata = prost_types::FileDescriptorSet::decode(bytes)
            .context("Invalid protobuf descriptor encoding")?;
        for file in &metadata.file {
            anyhow::ensure!(
                matches!(
                    file.syntax.as_deref(),
                    None | Some("proto2") | Some("proto3")
                ),
                "Unsupported protobuf syntax {:?} in {:?}: the descriptor adapter supports proto2/proto3; Editions are not yet supported",
                file.syntax(),
                file.name()
            );
        }
        let pool = DescriptorPool::decode(bytes).context("Invalid or incomplete protobuf FileDescriptorSet (include imports when building descriptors)")?;
        anyhow::ensure!(
            pool.files().next().is_some(),
            "Empty protobuf descriptor set"
        );
        Ok(Self {
            descriptor_bytes: bytes.to_vec(),
            pool,
        })
    }
    /// Read `.proto` source or a binary FileDescriptorSet (`.pb`, `.bin`, `.protoset`, `.desc`).
    pub fn read(path: &Path, includes: &[PathBuf]) -> Result<Self> {
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("proto"))
        {
            compile(path, includes)
        } else {
            Self::decode(
                &std::fs::read(path)
                    .with_context(|| format!("Failed to read protobuf descriptors: {path:?}"))?,
            )
        }
    }
}
/// Recognized protobuf source and descriptor filename extensions.
pub fn is_input(path: &Path) -> bool {
    path.extension().and_then(|x| x.to_str()).is_some_and(|e| {
        [
            "proto",
            "pb",
            "bin",
            "binpb",
            "fds",
            "protoset",
            "desc",
            "descriptor",
        ]
        .iter()
        .any(|v| e.eq_ignore_ascii_case(v))
    })
}
struct ResolvedLocalEntry {
    virtual_name: String,
    search_roots: Vec<PathBuf>,
}

fn lexical_normalize(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !out.has_root() {
                    out.push(comp.as_os_str());
                }
            }
            Component::Normal(part) => out.push(part),
        }
    }
    out
}

fn lexical_absolute(path: &Path) -> Result<PathBuf> {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .context("Failed to determine current working directory")?
            .join(path)
    };
    Ok(lexical_normalize(&joined))
}

fn raw_parent_dir(path: &Path) -> Option<PathBuf> {
    let parent = path.parent()?;
    if parent.as_os_str().is_empty() {
        Some(PathBuf::from("."))
    } else {
        Some(parent.to_path_buf())
    }
}

/// Resolve a local `.proto` entry path against user `-I` include roots without
/// breaking symlinked files or symlinked subdirectories under `-I`, and verify
/// canonical shadowing semantics before compilation.
fn resolve_local_entry(path: &Path, includes: &[PathBuf]) -> Result<ResolvedLocalEntry> {
    let canonical_path = path
        .canonicalize()
        .with_context(|| format!("Missing protobuf source: {path:?}"))?;
    anyhow::ensure!(
        !canonical_path.is_dir(),
        "Protobuf source is a directory, expected a file: {path:?}"
    );
    let abs_path = lexical_absolute(path)?;

    let mut roots: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(includes.len());
    for root in includes {
        let canonical = root
            .canonicalize()
            .with_context(|| format!("Invalid protobuf import root: {root:?}"))?;
        anyhow::ensure!(
            canonical.is_dir(),
            "Invalid protobuf import root (not a directory): {root:?}"
        );
        let abs = lexical_absolute(root)?;
        roots.push((abs, canonical));
    }

    let verifies = |canonical_root: &Path, rel: &Path| -> bool {
        !rel.as_os_str().is_empty()
            && proto_virtual_name(rel).is_some()
            && canonical_root.join(rel).canonicalize().ok().as_deref()
                == Some(canonical_path.as_path())
    };

    let entry_parent = raw_parent_dir(path)
        .and_then(|p| p.canonicalize().ok())
        .or_else(|| abs_path.parent().and_then(|p| p.canonicalize().ok()));
    let entry_file_name = path
        .file_name()
        .or_else(|| abs_path.file_name())
        .or_else(|| canonical_path.file_name());
    let parent_canonical_path = entry_parent
        .as_ref()
        .zip(entry_file_name)
        .map(|(dir, name)| dir.join(name));

    // Pass 1: path-preserving match across user `-I` roots (in order), keeping
    // symlinked leaf filenames and symlinked subdirectory prefixes intact.
    let mut virtual_path: Option<PathBuf> = None;
    for (abs_root, canonical_root) in &roots {
        if let Ok(rel) = abs_path.strip_prefix(abs_root)
            && verifies(canonical_root, rel)
        {
            virtual_path = Some(rel.to_path_buf());
            break;
        }
        for anc in abs_path.ancestors().skip(1) {
            if anc.canonicalize().ok().as_deref() == Some(canonical_root.as_path())
                && let Ok(rel) = abs_path.strip_prefix(anc)
                && verifies(canonical_root, rel)
            {
                virtual_path = Some(rel.to_path_buf());
                break;
            }
        }
        if virtual_path.is_some() {
            break;
        }
    }

    // Pass 2: parent-canonical match (handles `..` through a symlink while
    // keeping the leaf symlink unfollowed).
    if virtual_path.is_none()
        && let Some(ref pcp) = parent_canonical_path
    {
        for (_, canonical_root) in &roots {
            if let Ok(rel) = pcp.strip_prefix(canonical_root)
                && verifies(canonical_root, rel)
            {
                virtual_path = Some(rel.to_path_buf());
                break;
            }
        }
    }

    // Pass 3: full-canonical match (e.g. symlink outside `-I` pointing inside `-I`).
    if virtual_path.is_none() {
        for (_, canonical_root) in &roots {
            if let Ok(rel) = canonical_path.strip_prefix(canonical_root)
                && verifies(canonical_root, rel)
            {
                virtual_path = Some(rel.to_path_buf());
                break;
            }
        }
    }

    let virtual_path = match virtual_path {
        Some(rel) => rel,
        None => {
            let name = entry_file_name.context("Missing protobuf input filename")?;
            PathBuf::from(name)
        }
    };
    let virtual_name = proto_virtual_name(&virtual_path)
        .with_context(|| format!("Invalid protobuf virtual path: {virtual_path:?}"))?;

    // User roots precede the entry directory and canonical target directory,
    // matching protoc import semantics while allowing sibling imports next to
    // either the symlink or its target.
    let mut search_roots: Vec<PathBuf> = Vec::with_capacity(roots.len() + 2);
    for (_, canonical) in roots {
        if !search_roots.iter().any(|r| r == &canonical) {
            search_roots.push(canonical);
        }
    }
    let canonical_target_parent = canonical_path
        .parent()
        .context("Missing protobuf input directory")?
        .to_path_buf();
    for fallback in [entry_parent, Some(canonical_target_parent)]
        .into_iter()
        .flatten()
    {
        if !search_roots.iter().any(|r| r == &fallback) {
            search_roots.push(fallback);
        }
    }

    // Canonicalized shadow check across `search_roots`: the first root
    // containing `virtual_path` must resolve to `canonical_path`.
    let mut found_target = false;
    for root in &search_roots {
        let candidate = root.join(&virtual_path);
        match candidate.canonicalize() {
            Ok(resolved) => {
                if resolved != canonical_path {
                    anyhow::bail!(
                        "Protobuf source {:?} ({virtual_name}) is shadowed by {:?} in import root {:?}",
                        path,
                        resolved,
                        root
                    );
                }
                found_target = true;
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => {
                anyhow::bail!(
                    "Protobuf source {:?} ({virtual_name}) is shadowed by unreadable path {:?} in import root {:?}: {err}",
                    path,
                    candidate,
                    root
                );
            }
        }
    }
    anyhow::ensure!(
        found_target,
        "Protobuf source {:?} ({virtual_name}) could not be resolved in any import root",
        path
    );

    Ok(ResolvedLocalEntry {
        virtual_name,
        search_roots,
    })
}

/// Compile `.proto` source in pure Rust using `protox`; no external `protoc` or
/// code generation is required.
pub fn compile(path: &Path, includes: &[PathBuf]) -> Result<Document> {
    let entry = resolve_local_entry(path, includes)?;
    let mut resolver = ChainFileResolver::new();
    for root in entry.search_roots {
        resolver.add(EditionCheckingIncludeResolver::new(root));
    }
    resolver.add(GoogleFileResolver::new());
    compile_with_resolver(resolver, Path::new(&entry.virtual_name))
}

#[cfg(feature = "cli")]
pub(crate) fn compile_bytes(path: &Path, bytes: &[u8], includes: &[PathBuf]) -> Result<Document> {
    let entry = resolve_local_entry(path, includes)?;
    let source = std::str::from_utf8(bytes)
        .with_context(|| format!("Protobuf source is not valid UTF-8: {path:?}"))?
        .to_owned();

    let mut resolver = ChainFileResolver::new();
    resolver.add(MemoryFileResolver {
        name: entry.virtual_name.clone(),
        source,
    });
    for root in entry.search_roots {
        resolver.add(EditionCheckingIncludeResolver::new(root));
    }
    resolver.add(GoogleFileResolver::new());
    compile_with_resolver(resolver, Path::new(&entry.virtual_name))
}

pub(crate) fn compile_with_resolver<R>(resolver: R, entry: &Path) -> Result<Document>
where
    R: FileResolver + 'static,
{
    let mut compiler = Compiler::with_file_resolver(resolver);
    compiler
        .include_imports(true)
        .include_source_info(true)
        .open_file(entry)
        .map_err(|err| {
            anyhow::anyhow!(
                "Failed to compile protobuf source: {}: {}",
                entry.display(),
                format_protox_error(&err)
            )
        })?;
    Document::decode(&compiler.encode_file_descriptor_set())
}

/// Formats a [`protox::Error`] while preserving diagnostic details that
/// `Display` omits (`file:line:col:` from `Parse`/`Check`/`ImportNotFound` and
/// inner I/O details from `OpenFile` in `Debug`), plus any `Error::source`
/// chain, without quote-escaping `ErrorKind::Custom(String)`.
fn format_protox_error(err: &protox::Error) -> String {
    let display = err.to_string();
    let debug = format!("{err:?}");
    let mut detail =
        if debug != display && debug != format!("{display:?}") && debug.contains(&display) {
            debug
        } else {
            display
        };
    let mut source = std::error::Error::source(err);
    while let Some(cause) = source {
        let text = cause.to_string();
        if !text.is_empty() && !detail.contains(&text) {
            detail.push_str(": ");
            detail.push_str(&text);
        }
        source = cause.source();
    }
    detail
}

#[cfg(feature = "cli")]
pub(crate) fn parse_proto_source(name: &str, source: &str) -> Result<ProtoxFile, protox::Error> {
    if has_edition_header(source) {
        return Err(unsupported_edition_error(name));
    }
    ProtoxFile::from_source(name, source).map(normalize_proto_file)
}

/// Normalizes `protoc`-valid message-list custom option syntax inside parsed
/// [`prost_types::UninterpretedOption::aggregate_value`] strings that
/// `prost-reflect`'s text-format parser otherwise rejects (`field [ { ... } ]`
/// and `field [ < ... > ]` with omitted `:` before `[`), without altering
/// comments, string literals, or `source_code_info` line/column spans.
///
/// Returns `file` untouched without cloning when no option requires rewriting.
fn normalize_proto_file(file: ProtoxFile) -> ProtoxFile {
    if !file_needs_option_normalization(file.file_descriptor_proto()) {
        return file;
    }
    let mut descriptor = file.file_descriptor_proto().clone();
    normalize_file_descriptor_options(&mut descriptor);
    ProtoxFile::from_file_descriptor_proto(descriptor)
}

fn file_needs_option_normalization(file: &prost_types::FileDescriptorProto) -> bool {
    let opts = |u: &[prost_types::UninterpretedOption]| {
        u.iter().any(|opt| {
            opt.aggregate_value
                .as_deref()
                .and_then(normalize_aggregate_text_format)
                .is_some()
        })
    };
    if file
        .options
        .as_ref()
        .is_some_and(|o| opts(&o.uninterpreted_option))
    {
        return true;
    }
    for service in &file.service {
        if service
            .options
            .as_ref()
            .is_some_and(|o| opts(&o.uninterpreted_option))
        {
            return true;
        }
        for method in &service.method {
            if method
                .options
                .as_ref()
                .is_some_and(|o| opts(&o.uninterpreted_option))
            {
                return true;
            }
        }
    }
    for enum_type in &file.enum_type {
        if enum_needs_option_normalization(enum_type, &opts) {
            return true;
        }
    }
    for ext in &file.extension {
        if ext
            .options
            .as_ref()
            .is_some_and(|o| opts(&o.uninterpreted_option))
        {
            return true;
        }
    }
    file.message_type
        .iter()
        .any(|msg| message_needs_option_normalization(msg, &opts))
}

fn enum_needs_option_normalization(
    enum_type: &prost_types::EnumDescriptorProto,
    opts: &impl Fn(&[prost_types::UninterpretedOption]) -> bool,
) -> bool {
    enum_type
        .options
        .as_ref()
        .is_some_and(|o| opts(&o.uninterpreted_option))
        || enum_type.value.iter().any(|v| {
            v.options
                .as_ref()
                .is_some_and(|o| opts(&o.uninterpreted_option))
        })
}

fn message_needs_option_normalization(
    msg: &prost_types::DescriptorProto,
    opts: &impl Fn(&[prost_types::UninterpretedOption]) -> bool,
) -> bool {
    msg.options
        .as_ref()
        .is_some_and(|o| opts(&o.uninterpreted_option))
        || msg.field.iter().any(|f| {
            f.options
                .as_ref()
                .is_some_and(|o| opts(&o.uninterpreted_option))
        })
        || msg.oneof_decl.iter().any(|o| {
            o.options
                .as_ref()
                .is_some_and(|opts_msg| opts(&opts_msg.uninterpreted_option))
        })
        || msg.extension.iter().any(|e| {
            e.options
                .as_ref()
                .is_some_and(|o| opts(&o.uninterpreted_option))
        })
        || msg.extension_range.iter().any(|r| {
            r.options
                .as_ref()
                .is_some_and(|o| opts(&o.uninterpreted_option))
        })
        || msg
            .enum_type
            .iter()
            .any(|e| enum_needs_option_normalization(e, opts))
        || msg
            .nested_type
            .iter()
            .any(|nested| message_needs_option_normalization(nested, opts))
}

fn normalize_file_descriptor_options(file: &mut prost_types::FileDescriptorProto) {
    let rewrite = |uninterpreted: &mut [prost_types::UninterpretedOption]| {
        for opt in uninterpreted {
            if let Some(text) = opt.aggregate_value.as_deref()
                && let Some(normalized) = normalize_aggregate_text_format(text)
            {
                opt.aggregate_value = Some(normalized);
            }
        }
    };
    if let Some(options) = &mut file.options {
        rewrite(&mut options.uninterpreted_option);
    }
    for service in &mut file.service {
        if let Some(options) = &mut service.options {
            rewrite(&mut options.uninterpreted_option);
        }
        for method in &mut service.method {
            if let Some(options) = &mut method.options {
                rewrite(&mut options.uninterpreted_option);
            }
        }
    }
    for enum_type in &mut file.enum_type {
        normalize_enum_options(enum_type, &rewrite);
    }
    for ext in &mut file.extension {
        if let Some(options) = &mut ext.options {
            rewrite(&mut options.uninterpreted_option);
        }
    }
    for msg in &mut file.message_type {
        normalize_message_options(msg, &rewrite);
    }
}

fn normalize_enum_options(
    enum_type: &mut prost_types::EnumDescriptorProto,
    rewrite: &impl Fn(&mut [prost_types::UninterpretedOption]),
) {
    if let Some(options) = &mut enum_type.options {
        rewrite(&mut options.uninterpreted_option);
    }
    for value in &mut enum_type.value {
        if let Some(options) = &mut value.options {
            rewrite(&mut options.uninterpreted_option);
        }
    }
}

fn normalize_message_options(
    msg: &mut prost_types::DescriptorProto,
    rewrite: &impl Fn(&mut [prost_types::UninterpretedOption]),
) {
    if let Some(options) = &mut msg.options {
        rewrite(&mut options.uninterpreted_option);
    }
    for field in &mut msg.field {
        if let Some(options) = &mut field.options {
            rewrite(&mut options.uninterpreted_option);
        }
    }
    for oneof in &mut msg.oneof_decl {
        if let Some(options) = &mut oneof.options {
            rewrite(&mut options.uninterpreted_option);
        }
    }
    for ext in &mut msg.extension {
        if let Some(options) = &mut ext.options {
            rewrite(&mut options.uninterpreted_option);
        }
    }
    for range in &mut msg.extension_range {
        if let Some(options) = &mut range.options {
            rewrite(&mut options.uninterpreted_option);
        }
    }
    for enum_type in &mut msg.enum_type {
        normalize_enum_options(enum_type, rewrite);
    }
    for nested in &mut msg.nested_type {
        normalize_message_options(nested, rewrite);
    }
}

fn normalize_aggregate_text_format(input: &str) -> Option<String> {
    fn next_non_trivia_byte(bytes: &[u8], mut idx: usize) -> Option<u8> {
        while idx < bytes.len() {
            if bytes[idx].is_ascii_whitespace() {
                idx += 1;
            } else if bytes[idx] == b'#' {
                while idx < bytes.len() && bytes[idx] != b'\n' {
                    idx += 1;
                }
            } else {
                return Some(bytes[idx]);
            }
        }
        None
    }

    let bytes = input.as_bytes();
    let mut out: Option<String> = None;
    let mut copied = 0usize;
    let mut last_non_ws: Option<u8> = None;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'"' || b == b'\'' {
            let quote = b;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                } else if bytes[i] == quote {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            last_non_ws = Some(quote);
            continue;
        }
        if b == b'['
            && last_non_ws
                .is_some_and(|prev| prev.is_ascii_alphanumeric() || prev == b'_' || prev == b']')
            && matches!(next_non_trivia_byte(bytes, i + 1), Some(b'{' | b'<'))
        {
            let buf = out.get_or_insert_with(|| String::with_capacity(input.len() + 8));
            buf.push_str(&input[copied..i]);
            buf.push_str(": ");
            copied = i;
        }
        last_non_ws = Some(b);
        i += 1;
    }

    out.map(|mut buf| {
        buf.push_str(&input[copied..]);
        buf
    })
}

pub(crate) fn proto_virtual_name(path: &Path) -> Option<String> {
    let mut name = String::new();
    for component in path.components() {
        match component {
            std::path::Component::Normal(part) => {
                let part = part.to_str()?;
                if !name.is_empty() {
                    name.push('/');
                }
                name.push_str(part);
            }
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    (!name.is_empty()).then_some(name)
}

fn unsupported_edition_error(name: &str) -> protox::Error {
    protox::Error::new(format!(
        "Unsupported protobuf syntax \"editions\" in {name:?}: the descriptor adapter supports proto2/proto3; Editions are not yet supported"
    ))
}

/// Detect a leading Protobuf Editions header (`edition = "...";`) after
/// skipping BOM, whitespace, and `//` or `/* ... */` comments.
fn has_edition_header(source: &str) -> bool {
    let rest = skip_proto_trivia(source.strip_prefix('\u{feff}').unwrap_or(source));
    let Some(after_keyword) = rest.strip_prefix("edition") else {
        return false;
    };
    if after_keyword
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return false;
    }
    skip_proto_trivia(after_keyword).starts_with('=')
}

fn skip_proto_trivia(mut input: &str) -> &str {
    loop {
        input = input.trim_start();
        if let Some(after) = input.strip_prefix("//") {
            input = match after.find('\n') {
                Some(idx) => &after[idx + 1..],
                None => "",
            };
        } else if let Some(after) = input.strip_prefix("/*") {
            input = match after.find("*/") {
                Some(idx) => &after[idx + 2..],
                None => "",
            };
        } else {
            return input;
        }
    }
}

struct EditionCheckingIncludeResolver {
    include: PathBuf,
    inner: IncludeFileResolver,
}

impl EditionCheckingIncludeResolver {
    fn new(include: PathBuf) -> Self {
        Self {
            inner: IncludeFileResolver::new(include.clone()),
            include,
        }
    }
}

impl FileResolver for EditionCheckingIncludeResolver {
    fn resolve_path(&self, path: &Path) -> Option<String> {
        self.inner.resolve_path(path)
    }

    fn open_file(&self, name: &str) -> Result<ProtoxFile, protox::Error> {
        match self.inner.open_file(name) {
            Ok(file) => Ok(normalize_proto_file(file)),
            Err(err) if err.is_file_not_found() => Err(err),
            Err(err) => {
                if let Ok(source) = std::fs::read_to_string(self.include.join(name))
                    && has_edition_header(&source)
                {
                    return Err(unsupported_edition_error(name));
                }
                Err(err)
            }
        }
    }
}

#[cfg(feature = "cli")]
struct MemoryFileResolver {
    name: String,
    source: String,
}

#[cfg(feature = "cli")]
impl FileResolver for MemoryFileResolver {
    fn open_file(&self, name: &str) -> Result<ProtoxFile, protox::Error> {
        if name == self.name {
            parse_proto_source(name, &self.source)
        } else {
            Err(protox::Error::file_not_found(name))
        }
    }
}
thread_local! {
    /// Type entity IDs already hashed while a [`TypeIdCache`] scope is open.
    static TYPE_IDS: std::cell::RefCell<Option<HashMap<String, String>>> =
        const { std::cell::RefCell::new(None) };
}

/// Memoises type entity IDs for the duration of one adaptation or diff. Every
/// field, enum value and RPC names its parent and referenced types by ID, so a
/// large schema otherwise hashes the same few thousand names hundreds of
/// thousands of times. The cache is dropped with the outermost scope.
struct TypeIdCache {
    outermost: bool,
}

impl TypeIdCache {
    fn scope() -> Self {
        let outermost = TYPE_IDS.with_borrow_mut(|cache| {
            let outermost = cache.is_none();
            cache.get_or_insert_with(HashMap::new);
            outermost
        });
        Self { outermost }
    }
}

impl Drop for TypeIdCache {
    fn drop(&mut self) {
        if self.outermost {
            TYPE_IDS.with_borrow_mut(|cache| *cache = None);
        }
    }
}

fn id(kind: EntityKind, name: &str) -> String {
    if kind != EntityKind::Type {
        return entity_id(Format::Protobuf, kind, name);
    }
    TYPE_IDS.with_borrow_mut(|cache| match cache {
        Some(cache) => match cache.get(name) {
            Some(id) => id.clone(),
            None => {
                let id = entity_id(Format::Protobuf, kind, name);
                cache.insert(name.to_owned(), id.clone());
                id
            }
        },
        None => entity_id(Format::Protobuf, kind, name),
    })
}
fn options(mut message: DynamicMessage) -> Value {
    strip_source_retention(&mut message);
    let mut value = serde_json::to_value(&message).unwrap_or(Value::Null);
    sort_map_fields(&message, &mut value);
    value
}
/// Sorts the keys of every protobuf `map` field in a serialised message. A
/// map's entries are unordered and prost-reflect holds them in a `HashMap`, so
/// serialising one (an option such as an OpenAPI `extensions` map) otherwise
/// puts its keys in a different order on every run. Message fields keep their
/// declaration order.
fn sort_map_fields(message: &DynamicMessage, value: &mut Value) {
    let Value::Object(object) = value else {
        return;
    };
    let set = message
        .fields()
        .map(|(field, held)| (field.json_name().to_owned(), held))
        .chain(
            message
                .extensions()
                .map(|(extension, held)| (format!("[{}]", extension.full_name()), held)),
        );
    for (key, held) in set {
        if let Some(serialised) = object.get_mut(&key) {
            sort_map_values(held, serialised);
        }
    }
}
fn sort_map_values(held: &prost_reflect::Value, serialised: &mut Value) {
    match (held, serialised) {
        (prost_reflect::Value::Message(message), serialised) => {
            sort_map_fields(message, serialised);
        }
        (prost_reflect::Value::List(items), Value::Array(serialised)) => {
            for (item, serialised) in items.iter().zip(serialised) {
                sort_map_values(item, serialised);
            }
        }
        (prost_reflect::Value::Map(entries), Value::Object(serialised)) => {
            for (key, entry) in entries {
                let key = match key {
                    prost_reflect::MapKey::String(key) => key.clone(),
                    prost_reflect::MapKey::Bool(key) => key.to_string(),
                    prost_reflect::MapKey::I32(key) => key.to_string(),
                    prost_reflect::MapKey::I64(key) => key.to_string(),
                    prost_reflect::MapKey::U32(key) => key.to_string(),
                    prost_reflect::MapKey::U64(key) => key.to_string(),
                };
                if let Some(serialised) = serialised.get_mut(&key) {
                    sort_map_values(entry, serialised);
                }
            }
            serialised.sort_keys();
        }
        _ => {}
    }
}
/// `retention = RETENTION_SOURCE` read reflectively: prost-types predates the
/// field, and a pool whose descriptor.proto lacks it has no source retention.
fn is_source_retained(field_options: &DynamicMessage) -> bool {
    const RETENTION_SOURCE: i32 = 2;
    field_options
        .descriptor()
        .get_field_by_name("retention")
        .is_some_and(|f| field_options.get_field(&f).as_enum_number() == Some(RETENTION_SOURCE))
}
/// Drop applied options declared with source retention, recursively. protoc
/// strips them from descriptor output while protox keeps them, so comparing
/// only what survives into descriptors keeps `.pb`/`.proto` parity (#155).
fn strip_source_retention(message: &mut DynamicMessage) {
    let extensions: Vec<_> = message
        .extensions()
        .map(|(x, _)| x)
        .filter(|x| is_source_retained(&x.options()))
        .collect();
    for x in &extensions {
        message.clear_extension(x);
    }
    let fields: Vec<_> = message
        .fields()
        .map(|(f, _)| f)
        .filter(|f| is_source_retained(&f.options()))
        .collect();
    for f in &fields {
        message.clear_field(f);
    }
    let nested = |value: &mut prost_reflect::Value| match value {
        prost_reflect::Value::Message(m) => strip_source_retention(m),
        prost_reflect::Value::List(items) => items
            .iter_mut()
            .filter_map(|v| v.as_message_mut())
            .for_each(strip_source_retention),
        prost_reflect::Value::Map(entries) => entries
            .values_mut()
            .filter_map(|v| v.as_message_mut())
            .for_each(strip_source_retention),
        _ => {}
    };
    message.fields_mut().for_each(|(_, v)| nested(v));
    message.extensions_mut().for_each(|(_, v)| nested(v));
}
fn node(
    kind: EntityKind,
    name: &str,
    parent: Option<String>,
    number: Option<i32>,
    attrs: Value,
) -> Entity {
    let coordinate = match number {
        Some(n) => format!(
            "{}#{n}{}",
            parent.as_deref().unwrap_or(name),
            if kind == EntityKind::Value {
                format!(":{name}")
            } else {
                String::new()
            }
        ),
        None => name.to_owned(),
    };
    Entity {
        id: id(kind, &coordinate),
        kind,
        name: name.into(),
        parent,
        services: vec![],
        native: NativeLocation::Protobuf {
            full_name: name.into(),
            number,
        },
        attributes: attrs,
        references: vec![],
        extensions: IndexMap::new(),
    }
}
// Number identity uses the native parent FQN, never its hashed entity ID.
fn numbered(kind: EntityKind, name: &str, parent_name: &str, number: i32, attrs: Value) -> Entity {
    let mut e = node(
        kind,
        name,
        Some(id(EntityKind::Type, parent_name)),
        Some(number),
        attrs,
    );
    e.id = id(
        kind,
        &format!(
            "{parent_name}#{number}{}",
            if kind == EntityKind::Value {
                format!(":{name}")
            } else {
                String::new()
            }
        ),
    );
    e
}
fn type_name(kind: Kind) -> String {
    match kind {
        Kind::Message(m) => m.full_name().into(),
        Kind::Enum(e) => e.full_name().into(),
        k => format!("{k:?}").to_lowercase(),
    }
}
/// Adapt all files, including imported and nested symbols, into a sorted neutral surface.
pub fn adapt(doc: &Document) -> Contract {
    let _type_ids = TypeIdCache::scope();
    let comments = SourceComments::from_pool(&doc.pool);
    let mut entities = vec![];
    let mut packages = std::collections::BTreeSet::new();
    for file in doc.pool.files() {
        packages.insert(file.package_name().to_owned());
        entities.push(file_entity(file));
    }
    entities.extend(packages.into_iter().map(|name| package_entity(&name)));
    for m in doc.pool.all_messages() {
        let d = m.descriptor_proto();
        let file_name = m.parent_file().name().to_owned();
        let parent = m
            .parent_message()
            .map(|p| id(EntityKind::Type, p.full_name()));
        let entity = node(
            EntityKind::Type,
            m.full_name(),
            parent,
            None,
            json!({"kind":"message","description":comments.get(&file_name,m.path()),"package":m.parent_file().package_name(),"syntax":m.parent_file().file_descriptor_proto().syntax(),"options":options(m.options()),"deprecated":d.options.as_ref().is_some_and(|o|o.deprecated()),"reserved_numbers":d.reserved_range.iter().map(|r|json!([r.start(),r.end()])).collect::<Vec<_>>(),"reserved_names":d.reserved_name}),
        );
        entities.push(entity);
        for one in m.oneofs().filter(|o| !o.is_synthetic()) {
            entities.push(node(
                EntityKind::Type,
                one.full_name(),
                Some(id(EntityKind::Type, m.full_name())),
                None,
                json!({"kind":"oneof","description":comments.get(&file_name,one.path()),"options":options(one.options())}),
            ));
        }
        for f in m.fields() {
            let raw = f.field_descriptor_proto();
            let mut e = numbered(
                EntityKind::Field,
                f.full_name(),
                m.full_name(),
                f.number() as i32,
                json!({"description":comments.get(&file_name,f.path()),"type":type_name(f.kind()),"cardinality":format!("{:?}",f.cardinality()).to_lowercase(),"json_name":f.json_name(),"oneof":f.containing_oneof().filter(|o|!o.is_synthetic()).map(|o|o.full_name().to_owned()),"presence":f.supports_presence(),"default":default_value(f.default_value()),"group":f.is_group(),"deprecated":raw.options.as_ref().is_some_and(|o|o.deprecated()),"options":options(f.options())}),
            );
            match f.kind() {
                Kind::Message(t) => e.references.push(id(EntityKind::Type, t.full_name())),
                Kind::Enum(t) => e.references.push(id(EntityKind::Type, t.full_name())),
                _ => {}
            };
            entities.push(e);
        }
    }
    for extension in doc.pool.all_extensions() {
        let raw = extension.field_descriptor_proto();
        let mut e = numbered(
            EntityKind::Field,
            extension.full_name(),
            extension.containing_message().full_name(),
            extension.number() as i32,
            json!({
                "extension":true,"description":comments.get(extension.parent_file().name(),extension.path()),"type":type_name(extension.kind()),"cardinality":format!("{:?}",extension.cardinality()).to_lowercase(),"json_name":extension.json_name(),"oneof":null,"presence":extension.supports_presence(),"default":default_value(extension.default_value()),"group":extension.is_group(),"deprecated":raw.options.as_ref().is_some_and(|o|o.deprecated()),"options":options(extension.options())
            }),
        );
        match extension.kind() {
            Kind::Message(t) => e.references.push(id(EntityKind::Type, t.full_name())),
            Kind::Enum(t) => e.references.push(id(EntityKind::Type, t.full_name())),
            _ => {}
        }
        entities.push(e);
    }
    for en in doc.pool.all_enums() {
        let d = en.enum_descriptor_proto();
        let file_name = en.parent_file().name().to_owned();
        let entity = node(
            EntityKind::Type,
            en.full_name(),
            en.parent_message()
                .map(|p| id(EntityKind::Type, p.full_name())),
            None,
            json!({"kind":"enum","description":comments.get(&file_name,en.path()),"package":en.parent_file().package_name(),"syntax":en.parent_file().file_descriptor_proto().syntax(),"options":options(en.options()),"deprecated":d.options.as_ref().is_some_and(|o|o.deprecated()),"reserved_numbers":d.reserved_range.iter().map(|r|json!([r.start(),i64::from(r.end())+1])).collect::<Vec<_>>(),"reserved_names":d.reserved_name}),
        );
        entities.push(entity);
        for v in en.values() {
            entities.push(numbered(EntityKind::Value,v.full_name(),en.full_name(),v.number(),json!({"description":comments.get(&file_name,v.path()),"deprecated":v.enum_value_descriptor_proto().options.as_ref().is_some_and(|o|o.deprecated()),"options":options(v.options())})));
        }
    }
    for service in doc.pool.services() {
        let sid = id(EntityKind::Service, service.full_name());
        let file_name = service.parent_file().name().to_owned();
        let entity = node(
            EntityKind::Service,
            service.full_name(),
            None,
            None,
            json!({"description":comments.get(&file_name,service.path()),"package":service.package_name(),"syntax":service.parent_file_descriptor_proto().syntax(),"options":options(service.options()),"deprecated":service.service_descriptor_proto().options.as_ref().is_some_and(|o|o.deprecated())}),
        );
        entities.push(entity);
        for rpc in service.methods() {
            let mut e = node(
                EntityKind::Operation,
                rpc.full_name(),
                Some(sid.clone()),
                None,
                json!({"description":comments.get(&file_name,rpc.path()),"input":rpc.input().full_name(),"output":rpc.output().full_name(),"client_streaming":rpc.is_client_streaming(),"server_streaming":rpc.is_server_streaming(),"deprecated":rpc.method_descriptor_proto().options.as_ref().is_some_and(|o|o.deprecated()),"options":options(rpc.options())}),
            );
            e.services.push(sid.clone());
            e.references = vec![
                id(EntityKind::Type, rpc.input().full_name()),
                id(EntityKind::Type, rpc.output().full_name()),
            ];
            entities.push(e);
        }
    }
    entities.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    Contract {
        format: Format::Protobuf,
        title: "Protocol Buffers / gRPC".into(),
        version: String::new(),
        entities,
    }
}
#[cfg(test)]
mod formal_oracle;

/// Protobuf-native classification. Conservative type changes are wire-breaking;
/// field renames retain number identity and break source/JSON compatibility only.
pub struct ProtobufAdapter;
impl Adapter for ProtobufAdapter {
    fn normalize_attributes(&self, e: &Entity) -> Value {
        let mut v = e.attributes.clone();
        if let Some(syntax) = v.get_mut("syntax") {
            *syntax = effective_syntax(syntax);
        }
        if let Some(o) = v.get_mut("options").and_then(Value::as_object_mut) {
            o.remove("deprecated");
        }
        if let Some(o) = v.as_object_mut() {
            o.remove("description");
            o.remove("reserved_numbers");
            o.remove("reserved_names");
        }
        v
    }
    fn attribute_detail_value<'a>(
        &self,
        e: &'a Entity,
        pointer: &str,
        value: &'a Value,
    ) -> &'a Value {
        if pointer == "/syntax" {
            e.attributes.get("syntax").unwrap_or(value)
        } else {
            value
        }
    }
    fn structural_kind(&self, _: &Entity, f: &str) -> Option<ChangeKind> {
        match f {
            "name" => Some(ChangeKind::WireIdentityChanged),
            _ => None,
        }
    }
    fn attribute_kind(&self, _: &Entity, p: &str, _: &crate::diff::ValueChangeKind) -> ChangeKind {
        match p {
            "/deprecated" => ChangeKind::DeprecatedChanged,
            "/type" => ChangeKind::FieldTypeChanged,
            p if p.starts_with("/default") => ChangeKind::DefaultChanged,
            "/json_name" | "/oneof" | "/group" | "/client_streaming" | "/server_streaming" => {
                ChangeKind::WireIdentityChanged
            }
            _ => ChangeKind::ConstraintChanged,
        }
    }
    fn classify(&self, e: &Entity, k: ChangeKind, d: &Value) -> (Severity, Vec<String>) {
        let p = d["pointer"].as_str().unwrap_or("");
        let (s, imp) = match k {
            ChangeKind::FieldAdded if e.attributes["cardinality"] == "required" => {
                (Severity::Breaking, vec!["wire", "source"])
            }
            ChangeKind::ServiceAdded
            | ChangeKind::OperationAdded
            | ChangeKind::TypeAdded
            | ChangeKind::FieldAdded
            | ChangeKind::EnumValueAdded => (Severity::NonBreaking, vec![]),
            ChangeKind::DeprecatedChanged | ChangeKind::DefaultChanged => {
                (Severity::Review, vec!["source"])
            }
            ChangeKind::FieldTypeChanged => {
                (Severity::Breaking, vec!["wire", "source", "wire_json"])
            }
            ChangeKind::FieldRemoved | ChangeKind::EnumValueRemoved | ChangeKind::TypeRemoved => {
                (Severity::Breaking, vec!["source"])
            }
            // A gRPC client calls /package.Service/Method. A rename removes the old route.
            ChangeKind::ServiceRemoved | ChangeKind::OperationRemoved => {
                (Severity::Breaking, vec!["wire", "source"])
            }
            ChangeKind::WireIdentityChanged if p == "/oneof" => {
                (Severity::Breaking, vec!["wire", "source"])
            }
            ChangeKind::WireIdentityChanged if p == "/group" => {
                (Severity::Breaking, vec!["wire", "source"])
            }
            // Unary and streaming calls use different gRPC message framing, so
            // existing peers fail at runtime (buf `WIRE` category agrees).
            ChangeKind::WireIdentityChanged
                if p == "/client_streaming" || p == "/server_streaming" =>
            {
                (Severity::Breaking, vec!["wire", "source", "wire_json"])
            }
            ChangeKind::WireIdentityChanged => (Severity::Breaking, vec!["source", "wire_json"]),
            _ if ["/cardinality", "/input", "/output", "/syntax"].contains(&p) => {
                (Severity::Breaking, vec!["wire", "source"])
            }
            _ if p == "/presence" => (Severity::Breaking, vec!["source"]),
            _ => (Severity::Review, vec![]),
        };
        (s, imp.into_iter().map(str::to_owned).collect())
    }
}

/// An omitted protobuf syntax is the descriptor representation of proto2.
/// Keep the original value on adapted entities, but compare the two forms as
/// the same language version.
fn effective_syntax(syntax: &Value) -> Value {
    if syntax.as_str() == Some("") {
        json!("proto2")
    } else {
        syntax.clone()
    }
}
fn rule(c: &Change) -> &'static str {
    match (c.kind, c.details["pointer"].as_str().unwrap_or("")) {
        (ChangeKind::FieldRemoved, _) => "FIELD_NO_DELETE",
        (ChangeKind::EnumValueRemoved, _) => "ENUM_VALUE_NO_DELETE",
        (ChangeKind::TypeRemoved, _) => "TYPE_NO_DELETE",
        (ChangeKind::ServiceRemoved, _) => "SERVICE_NO_DELETE",
        (ChangeKind::OperationRemoved, _) => "RPC_NO_DELETE",
        (ChangeKind::FieldTypeChanged, _) => "FIELD_SAME_TYPE",
        (ChangeKind::WireIdentityChanged, "/json_name") => "FIELD_SAME_JSON_NAME",
        (ChangeKind::WireIdentityChanged, "/oneof") => "FIELD_SAME_ONEOF",
        (ChangeKind::WireIdentityChanged, "/group") => "FIELD_SAME_GROUP_ENCODING",
        (ChangeKind::WireIdentityChanged, "/client_streaming") => "RPC_SAME_CLIENT_STREAMING",
        (ChangeKind::WireIdentityChanged, "/server_streaming") => "RPC_SAME_SERVER_STREAMING",
        (ChangeKind::WireIdentityChanged, _) => "FIELD_SAME_NAME",
        (_, "/cardinality") => "FIELD_SAME_CARDINALITY",
        (_, "/presence") => "FIELD_SAME_PRESENCE",
        (_, "/input") => "RPC_SAME_REQUEST_TYPE",
        (_, "/output") => "RPC_SAME_RESPONSE_TYPE",
        (_, "/syntax") => "FILE_SAME_SYNTAX",
        (ChangeKind::DeprecatedChanged, _) => "DEPRECATED_CHANGED",
        _ => "PROTOBUF_SURFACE_CHANGED",
    }
}
/// The native kind `diff` gives a fact from the neutral comparison:
/// `FILE_OPTIONS_CHANGED` under `/file_options/`, else [`rule`]; a removed
/// type (`removed`, the old entity) by its `kind` attribute.
fn native_kind(c: &Change, removed: Option<&Entity>) -> &'static str {
    let native = if c.details["pointer"]
        .as_str()
        .is_some_and(|p| p.starts_with("/file_options/"))
    {
        "FILE_OPTIONS_CHANGED"
    } else {
        rule(c)
    };
    match removed {
        Some(e) if c.kind == ChangeKind::TypeRemoved => match e.attributes["kind"].as_str() {
            Some("message") => "MESSAGE_NO_DELETE",
            Some("enum") => "ENUM_NO_DELETE",
            Some("oneof") => "ONEOF_NO_DELETE",
            _ => "TYPE_NO_DELETE",
        },
        _ => native,
    }
}

/// `--breaking`: which compatibility dimensions fail `--fail-on-breaking`.
#[cfg(any(feature = "cli", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BreakingScope {
    /// Binary wire compatibility.
    Wire,
    /// Source and JSON compatibility.
    Source,
    /// Any Breaking fact.
    All,
}

/// Whether one fact fails `--fail-on-breaking` under `scope`: it is
/// Breaking and has an impact in the scope (`source` includes `wire_json`).
#[cfg(any(feature = "cli", test))]
pub(crate) fn breaking_gate(c: &Change, scope: BreakingScope) -> bool {
    c.severity == Severity::Breaking
        && match scope {
            BreakingScope::All => true,
            BreakingScope::Wire => c.impacts.iter().any(|i| i == "wire"),
            BreakingScope::Source => c.impacts.iter().any(|i| i == "source" || i == "wire_json"),
        }
}

fn fact(
    e: &Entity,
    kind: ChangeKind,
    native_kind: &str,
    details: Value,
    impacts: &[&str],
    severity: Severity,
) -> Change {
    let mut c = Change {
        id: String::new(),
        subject: e.id.clone(),
        kind,
        severity,
        impacts: impacts.iter().map(|s| (*s).into()).collect(),
        native: e.native.clone(),
        native_kind: native_kind.into(),
        details: details.into(),
        uses: Vec::new(),
        same_edit_as: Vec::new(),
        extensions: None,
        accepted: false,
        accept_reason: None,
    };
    c.refresh_id();
    c
}
pub(crate) fn number_reserved(entity: &Entity, number: i64) -> bool {
    entity.attributes["reserved_numbers"]
        .as_array()
        .is_some_and(|ranges| {
            ranges.iter().any(|r| {
                r[0].as_i64().is_some_and(|lo| number >= lo)
                    && r[1].as_i64().is_some_and(|hi| number < hi)
            })
        })
}

/// Compare native surfaces with adapter-owned source and wire verdicts.
///
/// Opt-in description facts (`DiffOptions::report_descriptions`) are emitted
/// by a dedicated pass that sets `native_kind: "DESCRIPTION_CHANGED"` and
/// `impacts: ["source"]` directly, bypassing `ProtobufAdapter::classify`
/// (which would return `[]` impacts for the new kinds) and `native_kind`/`rule`
/// (which would return `PROTOBUF_SURFACE_CHANGED`).
pub fn diff(old: &Document, new: &Document) -> Result<Vec<Change>> {
    diff_with_options(old, new, DiffOptions::default())
}

/// [`diff`] with opt-in comparison facts (`DiffOptions`).
pub fn diff_with_options(
    old: &Document,
    new: &Document,
    options: DiffOptions,
) -> Result<Vec<Change>> {
    diff_with_surfaces(old, new, options).map(|(changes, _, _)| changes)
}

/// [`diff_with_options`], also returning the two adapted surfaces it compared,
/// for a caller that reports them: adapting a large schema is most of a diff,
/// so it is done once per side.
pub(crate) fn diff_with_surfaces(
    old: &Document,
    new: &Document,
    options: DiffOptions,
) -> Result<(Vec<Change>, Contract, Contract)> {
    let _type_ids = TypeIdCache::scope();
    let old_surface = adapt(old);
    let new_surface = adapt(new);
    let changes = diff_adapted(old, new, &old_surface, &new_surface, options)?;
    Ok((changes, old_surface, new_surface))
}

/// Both removed package entities and FILE_SAME_PACKAGE refer to the old
/// package. Ordinary serialized messages do not carry its name.
fn package_impacts(had_service: bool) -> &'static [&'static str] {
    if had_service {
        &["wire", "source"]
    } else {
        &["source"]
    }
}

fn diff_adapted(
    old_doc: &Document,
    new_doc: &Document,
    old: &Contract,
    new: &Contract,
    options: DiffOptions,
) -> Result<Vec<Change>> {
    let mut changes = compare(old, new, &ProtobufAdapter)?;
    // Packages can span files. Index services once so every fact about a
    // package gets the same impacts regardless of descriptor order.
    let service_packages: std::collections::HashSet<_> = old_doc
        .pool
        .services()
        .map(|service| service.package_name().to_owned())
        .collect();
    let old_ids: std::collections::HashSet<_> =
        old.entities.iter().map(|e| e.id.as_str()).collect();
    for change in &mut changes {
        if change.kind == ChangeKind::FieldAdded
            && let Some(parent) = new
                .entities
                .iter()
                .find(|e| e.id == change.subject)
                .and_then(|e| e.parent.as_deref())
            && !old_ids.contains(parent)
        {
            // A required field in a newly introduced message has no prior
            // readers to break. Keep it additive just like the message itself.
            change.severity = Severity::NonBreaking;
            change.impacts.clear();
        }
    }
    changes.retain(|c| {
        if c.kind == ChangeKind::TypeRemoved
            && old
                .entities
                .iter()
                .any(|e| e.id == c.subject && e.attributes["kind"] == "file")
        {
            return false;
        }
        if c.kind == ChangeKind::TypeAdded
            && new
                .entities
                .iter()
                .any(|e| e.id == c.subject && e.attributes["kind"] == "file")
        {
            return false;
        }
        true
    });
    for c in &mut changes {
        let removed = if c.kind == ChangeKind::TypeRemoved {
            old.entities.iter().find(|e| e.id == c.subject)
        } else {
            None
        };
        if let Some(package) = removed.filter(|e| e.attributes["kind"] == "package") {
            c.impacts = package_impacts(service_packages.contains(&package.name))
                .iter()
                .map(|s| (*s).to_owned())
                .collect();
        }
        c.native_kind = native_kind(c, removed).into();
    }
    let old_file_names: std::collections::BTreeSet<_> =
        old_doc.pool.files().map(|f| f.name().to_owned()).collect();
    let new_file_names: std::collections::BTreeSet<_> =
        new_doc.pool.files().map(|f| f.name().to_owned()).collect();
    let old_file_entities: HashMap<_, _> = old
        .entities
        .iter()
        .filter(|e| e.attributes["kind"] == "file")
        .map(|e| (e.name.as_str(), e))
        .collect();
    let new_file_entities: HashMap<_, _> = new
        .entities
        .iter()
        .filter(|e| e.attributes["kind"] == "file")
        .map(|e| (e.name.as_str(), e))
        .collect();
    let mut renamed_pairs = vec![];
    for old_name in old_file_names.difference(&new_file_names) {
        let old_symbols = file_symbols(old_doc, old_name);
        let old_candidates = new_file_names
            .difference(&old_file_names)
            .filter(|new_name| !old_symbols.is_disjoint(&file_symbols(new_doc, new_name)))
            .collect::<Vec<_>>();
        if old_candidates.len() != 1 {
            continue;
        }
        let new_name = old_candidates[0];
        let new_symbols = file_symbols(new_doc, new_name);
        let reverse_candidates = old_file_names
            .difference(&new_file_names)
            .filter(|candidate| !new_symbols.is_disjoint(&file_symbols(old_doc, candidate)))
            .count();
        if reverse_candidates == 1 {
            renamed_pairs.push((old_name, new_name));
        }
    }
    for (old_name, new_name) in renamed_pairs {
        let old_entity = old_file_entities[old_name.as_str()];
        let new_entity = new_file_entities[new_name.as_str()];
        if effective_syntax(&old_entity.attributes["syntax"])
            != effective_syntax(&new_entity.attributes["syntax"])
        {
            changes.push(fact(
                old_entity,
                ChangeKind::ConstraintChanged,
                "FILE_SAME_SYNTAX",
                json!({
                    "pointer": "/syntax",
                    "before": {"present": true, "value": old_entity.attributes["syntax"]},
                    "after": {"present": true, "value": new_entity.attributes["syntax"]},
                }),
                &["wire", "source"],
                Severity::Breaking,
            ));
        }
        let mut values = vec![];
        crate::diff::diff_values(
            &old_entity.attributes["file_options"],
            &new_entity.attributes["file_options"],
            &mut String::new(),
            &mut values,
        );
        for value in values {
            use crate::diff::ValueChangeKind as V;
            let (before, after) = match &value.kind {
                V::Added(v) => (json!({"present":false}), json!({"present":true,"value":v})),
                V::Removed(v) => (json!({"present":true,"value":v}), json!({"present":false})),
                V::Changed { old, new } => (
                    json!({"present":true,"value":old}),
                    json!({"present":true,"value":new}),
                ),
            };
            changes.push(fact(
                old_entity,
                ChangeKind::ConstraintChanged,
                "FILE_OPTIONS_CHANGED",
                json!({"pointer":format!("/file_options{}",value.pointer),"before":before,"after":after}),
                &[],
                Severity::Review,
            ));
        }
    }
    let new_by_id: HashMap<_, _> = new.entities.iter().map(|e| (&e.id, e)).collect();
    /// The leaf names of each message's fields, by the message's entity ID.
    fn fields_by_parent(contract: &Contract) -> HashMap<&str, Vec<&str>> {
        let mut index: HashMap<&str, Vec<&str>> = HashMap::new();
        for field in &contract.entities {
            if field.kind == EntityKind::Field
                && let Some(parent) = field.parent.as_deref()
            {
                index
                    .entry(parent)
                    .or_default()
                    .push(field.name.rsplit('.').next().unwrap_or(""));
            }
        }
        index
    }
    let old_fields = fields_by_parent(old);
    let new_fields = fields_by_parent(new);
    let mut old_children: HashMap<&str, Vec<&Entity>> = HashMap::new();
    for entity in &old.entities {
        if let Some(parent) = entity.parent.as_deref() {
            old_children.entry(parent).or_default().push(entity);
        }
    }
    let mut new_children: HashMap<&str, Vec<&Entity>> = HashMap::new();
    for entity in &new.entities {
        if let Some(parent) = entity.parent.as_deref() {
            new_children.entry(parent).or_default().push(entity);
        }
    }
    for e in &old.entities {
        if matches!(e.kind, EntityKind::Field | EntityKind::Value) {
            let NativeLocation::Protobuf {
                number: Some(number),
                ..
            } = e.native
            else {
                continue;
            };
            if let Some(parent_id) = e.parent.as_ref()
                && let Some(parent) = new_by_id.get(parent_id)
            {
                let siblings_new = new_children
                    .get(parent_id.as_str())
                    .map_or(&[][..], Vec::as_slice);
                if !new_by_id.contains_key(&e.id) {
                    let reserved = number_reserved(parent, i64::from(number));
                    let reused = siblings_new.iter().any(|n| {
                        n.kind == e.kind
                            && matches!(
                                n.native,
                                NativeLocation::Protobuf {
                                    number: Some(n),
                                    ..
                                } if n == number
                            )
                    });
                    if !reserved && !reused {
                        changes.push(fact(
                            e,
                            ChangeKind::WireIdentityChanged,
                            if e.kind == EntityKind::Field {
                                "FIELD_NO_DELETE_UNLESS_NUMBER_RESERVED"
                            } else {
                                "ENUM_VALUE_NO_DELETE_UNLESS_NUMBER_RESERVED"
                            },
                            json!({"number":number,"reserved":false}),
                            &["wire"],
                            Severity::Breaking,
                        ));
                    }
                    if e.kind == EntityKind::Field
                        && e.attributes["cardinality"] == "required"
                        && !reused
                    {
                        changes.push(fact(
                            e,
                            ChangeKind::WireIdentityChanged,
                            "FIELD_REQUIRED_NO_DELETE",
                            json!({"number":number,"required":true,"reserved":reserved}),
                            &["wire", "source"],
                            Severity::Breaking,
                        ));
                    }
                }
                if e.kind == EntityKind::Value {
                    let siblings_old = old_children
                        .get(parent_id.as_str())
                        .map_or(&[][..], Vec::as_slice);
                    if siblings_new.iter().any(|n| {
                        n.kind == EntityKind::Value
                            && matches!(
                                n.native,
                                NativeLocation::Protobuf {
                                    number: Some(n),
                                    ..
                                } if n == number
                            )
                            && siblings_old.iter().any(|previous| {
                                previous.kind == EntityKind::Value
                                    && previous.name == n.name
                                    && previous.native != n.native
                            })
                    }) {
                        changes.push(fact(
                            e,
                            ChangeKind::WireIdentityChanged,
                            "ENUM_VALUE_NUMBER_REUSED",
                            json!({"number":number,"reused":true}),
                            &["wire"],
                            Severity::Breaking,
                        ));
                    }
                }
            }
        }
        if e.kind == EntityKind::Operation
            && let Some(next) = new_by_id.get(&e.id)
        {
            // The fields of an RPC's input and output messages come from an
            // index built once per side: scanning every entity (and hashing
            // an ID for each field) per RPC made a large schema's diff
            // quadratic.
            let shape = |fields_by_parent: &HashMap<&str, Vec<&str>>, rpc: &Entity| {
                let has = |key: &str, name: &str| {
                    let parent = id(EntityKind::Type, rpc.attributes[key].as_str().unwrap_or(""));
                    fields_by_parent
                        .get(parent.as_str())
                        .is_some_and(|fields| fields.contains(&name))
                };
                has("input", "page_size")
                    && has("input", "page_token")
                    && has("output", "next_page_token")
            };
            if shape(&old_fields, e) != shape(&new_fields, next) {
                changes.push(fact(
                    e,
                    ChangeKind::PaginationChanged,
                    "RPC_PAGINATION_CHANGED",
                    json!({"before":shape(&old_fields,e),"after":shape(&new_fields,next),"inferred":true}),
                    &["source"],
                    Severity::Review,
                ));
            }
        }
    }
    let old_by_id: HashMap<_, _> = old.entities.iter().map(|e| (&e.id, e)).collect();
    for e in &new.entities {
        if !matches!(e.kind, EntityKind::Field | EntityKind::Value) {
            continue;
        }
        let NativeLocation::Protobuf {
            number: Some(number),
            ..
        } = e.native
        else {
            continue;
        };
        if let Some(parent) = e.parent.as_ref().and_then(|p| old_by_id.get(p)) {
            let reserved = number_reserved(parent, i64::from(number));
            let name_reserved =
                parent.attributes["reserved_names"]
                    .as_array()
                    .is_some_and(|names| {
                        names
                            .iter()
                            .any(|n| n.as_str() == e.name.rsplit('.').next())
                    });
            if reserved || name_reserved {
                changes.push(fact(e,ChangeKind::WireIdentityChanged,"RESERVED_IDENTITY_REUSED",json!({"number":number,"number_reserved":reserved,"name_reserved":name_reserved}),if reserved {&["wire","source"]}else{&["source","wire_json"]},Severity::Breaking));
            }
        }
    }
    for file in old_doc.pool.files() {
        if let Some(next) = new_doc.pool.get_file_by_name(file.name())
            && file.package_name() != next.package_name()
        {
            let e = package_entity(file.package_name());
            changes.push(fact(
                &e,
                ChangeKind::WireIdentityChanged,
                "FILE_SAME_PACKAGE",
                json!({"before":file.package_name(),"after":next.package_name()}),
                package_impacts(service_packages.contains(file.package_name())),
                Severity::Breaking,
            ));
        }
    }
    if options.report_descriptions {
        append_description_facts(old_doc, new_doc, old, new, &mut changes);
    }
    // Compilers bundle their own copies of `google/protobuf/*.proto`, so a
    // descriptor set from one protoc release compared with sources compiled by
    // protox (or another protoc) differs inside those files without any change
    // to the user's contract (#155). Drop findings whose subject is defined only
    // in bundled files; user extensions of `google.protobuf.*Options`, applied
    // options and references to well-known types all live in user files and
    // stay reported. Inputs made solely of bundled files keep every finding.
    if has_user_files(old_doc) || has_user_files(new_doc) {
        let old_bundled = bundled_entity_ids(old_doc, old);
        let new_bundled = bundled_entity_ids(new_doc, new);
        changes.retain(|c| {
            let in_old = old_by_id.contains_key(&c.subject);
            let in_new = new_by_id.contains_key(&c.subject);
            let bundled = (!in_old || old_bundled.contains(&c.subject))
                && (!in_new || new_bundled.contains(&c.subject));
            !(bundled && (in_old || in_new))
        });
    }
    changes.sort_by(|a, b| a.subject.cmp(&b.subject).then(a.id.cmp(&b.id)));
    changes.dedup_by(|a, b| a.id == b.id);
    Ok(changes)
}

/// Map each protobuf entity's symbol name to its defining file name.
fn entity_home_files(doc: &Document) -> HashMap<String, String> {
    let mut home = HashMap::new();
    for m in doc.pool.all_messages() {
        let file = m.parent_file().name().to_owned();
        home.insert(m.full_name().to_owned(), file.clone());
        for f in m.fields() {
            home.insert(f.full_name().to_owned(), file.clone());
        }
        for o in m.oneofs() {
            home.insert(o.full_name().to_owned(), file.clone());
        }
    }
    for e in doc.pool.all_enums() {
        let file = e.parent_file().name().to_owned();
        home.insert(e.full_name().to_owned(), file.clone());
        for v in e.values() {
            home.insert(v.full_name().to_owned(), file.clone());
        }
    }
    for s in doc.pool.services() {
        let file = s.parent_file().name().to_owned();
        home.insert(s.full_name().to_owned(), file.clone());
        for rpc in s.methods() {
            home.insert(rpc.full_name().to_owned(), file.clone());
        }
    }
    for x in doc.pool.all_extensions() {
        home.insert(x.full_name().to_owned(), x.parent_file().name().to_owned());
    }
    home
}

/// Files whose descriptors carry non-empty `source_code_info` locations.
fn files_with_source_info(doc: &Document) -> std::collections::HashSet<String> {
    doc.pool
        .files()
        .filter(|file| {
            file.file_descriptor_proto()
                .source_code_info
                .as_ref()
                .is_some_and(|info| !info.location.is_empty())
        })
        .map(|file| file.name().to_owned())
        .collect()
}

/// Compare descriptions of surviving entities whose defining files carry
/// source-info locations on both sides.
fn append_description_facts(
    old_doc: &Document,
    new_doc: &Document,
    old: &Contract,
    new: &Contract,
    changes: &mut Vec<Change>,
) {
    let old_home = entity_home_files(old_doc);
    let new_home = entity_home_files(new_doc);
    let old_sources = files_with_source_info(old_doc);
    let new_sources = files_with_source_info(new_doc);
    let new_by_id: HashMap<&str, &Entity> = new
        .entities
        .iter()
        .map(|entity| (entity.id.as_str(), entity))
        .collect();
    for old_entity in &old.entities {
        let Some(new_entity) = new_by_id.get(old_entity.id.as_str()).copied() else {
            continue;
        };
        if old_entity.kind == EntityKind::Type
            && matches!(
                old_entity.attributes["kind"].as_str(),
                Some("file" | "package")
            )
        {
            continue;
        }
        if !matches!(
            old_entity.kind,
            EntityKind::Service
                | EntityKind::Operation
                | EntityKind::Type
                | EntityKind::Field
                | EntityKind::Value
        ) {
            continue;
        }
        let Some(old_file) = old_home.get(&old_entity.name) else {
            continue;
        };
        let Some(new_file) = new_home.get(&new_entity.name) else {
            continue;
        };
        if !old_sources.contains(old_file) || !new_sources.contains(new_file) {
            continue;
        }
        let old_desc = old_entity
            .attributes
            .get("description")
            .and_then(Value::as_str);
        let new_desc = new_entity
            .attributes
            .get("description")
            .and_then(Value::as_str);
        if old_desc == new_desc {
            continue;
        }
        let kind = if old_entity.kind == EntityKind::Value {
            ChangeKind::EnumValueDescriptionChanged
        } else {
            ChangeKind::DescriptionChanged
        };
        let before = match old_desc {
            Some(text) => json!({"present": true, "value": text}),
            None => json!({"present": false}),
        };
        let after = match new_desc {
            Some(text) => json!({"present": true, "value": text}),
            None => json!({"present": false}),
        };
        changes.push(fact(
            new_entity,
            kind,
            "DESCRIPTION_CHANGED",
            json!({"pointer": "/description", "before": before, "after": after}),
            &["source"],
            Severity::Review,
        ));
    }
}

/// Files every protobuf compiler ships itself (well-known types and
/// `descriptor.proto`); their content tracks the compiler release.
fn is_bundled_file(name: &str) -> bool {
    name.starts_with("google/protobuf/")
}

fn has_user_files(doc: &Document) -> bool {
    doc.pool.files().any(|f| !is_bundled_file(f.name()))
}

/// Entity IDs of `contract` whose symbol is defined in a bundled file.
fn bundled_entity_ids(doc: &Document, contract: &Contract) -> std::collections::HashSet<String> {
    let mut home: HashMap<String, bool> = HashMap::new();
    let mut put = |name: &str, file: &str| {
        home.insert(name.to_owned(), is_bundled_file(file));
    };
    for m in doc.pool.all_messages() {
        let file = m.parent_file();
        put(m.full_name(), file.name());
        for f in m.fields() {
            put(f.full_name(), file.name());
        }
        for o in m.oneofs() {
            put(o.full_name(), file.name());
        }
    }
    for e in doc.pool.all_enums() {
        let file = e.parent_file();
        put(e.full_name(), file.name());
        for v in e.values() {
            put(v.full_name(), file.name());
        }
    }
    for s in doc.pool.services() {
        let file = s.parent_file();
        put(s.full_name(), file.name());
        for rpc in s.methods() {
            put(rpc.full_name(), file.name());
        }
    }
    for x in doc.pool.all_extensions() {
        put(x.full_name(), x.parent_file().name());
    }
    let mut package_bundled: HashMap<String, bool> = HashMap::new();
    for f in doc.pool.files() {
        *package_bundled
            .entry(f.package_name().to_owned())
            .or_insert(true) &= is_bundled_file(f.name());
    }
    contract
        .entities
        .iter()
        .filter(|e| match e.attributes["kind"].as_str() {
            Some("file") => is_bundled_file(&e.name),
            Some("package") => package_bundled.get(e.name.as_str()) == Some(&true),
            _ => home.get(&e.name) == Some(&true),
        })
        .map(|e| e.id.clone())
        .collect()
}

fn package_entity(package: &str) -> Entity {
    let mut e = node(
        EntityKind::Type,
        package,
        None,
        None,
        json!({"kind":"package","description":null}),
    );
    e.id = id(EntityKind::Type, &format!("package\0{package}"));
    e
}

fn file_entity(file: prost_reflect::FileDescriptor) -> Entity {
    let name = file.name().to_owned();
    let mut e = node(
        EntityKind::Type,
        &name,
        None,
        None,
        json!({"kind":"file","description":null,"syntax":file.file_descriptor_proto().syntax(),"file_options":options(file.options())}),
    );
    e.id = id(EntityKind::Type, &format!("file\0{name}"));
    e
}

fn file_symbols(doc: &Document, filename: &str) -> std::collections::BTreeSet<String> {
    let mut symbols = std::collections::BTreeSet::new();
    symbols.extend(
        doc.pool
            .all_messages()
            .filter(|m| m.parent_file().name() == filename)
            .map(|m| m.full_name().to_owned()),
    );
    symbols.extend(
        doc.pool
            .all_enums()
            .filter(|e| e.parent_file().name() == filename)
            .map(|e| e.full_name().to_owned()),
    );
    symbols.extend(
        doc.pool
            .services()
            .filter(|s| s.parent_file().name() == filename)
            .map(|s| s.full_name().to_owned()),
    );
    symbols.extend(
        doc.pool
            .all_extensions()
            .filter(|e| e.parent_file().name() == filename)
            .map(|e| e.full_name().to_owned()),
    );
    symbols
}

/// Clean a protoc `source_code_info` comment string, stripping the single
/// leading space protoc leaves after `//` while preserving paragraph breaks.
fn clean_comment(raw: &str) -> Option<String> {
    let lines: Vec<&str> = raw
        .lines()
        .map(|line| line.strip_prefix(' ').unwrap_or(line).trim_end())
        .collect();
    let start = lines.iter().position(|line| !line.is_empty())?;
    let end = lines.iter().rposition(|line| !line.is_empty())?;
    Some(lines[start..=end].join("\n"))
}

/// Flatten a multiline comment into a single line for table cells and inline lists.
fn inline_comment(comment: &str) -> String {
    comment.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn annotate_block(comment: Option<&str>, note: String) -> Option<String> {
    Some(match comment {
        Some(text) if !text.is_empty() => format!("{text}\n\n{note}"),
        _ => note,
    })
}

fn annotate_inline(comment: Option<&str>, note: String) -> Option<String> {
    Some(match comment.map(inline_comment) {
        Some(text) if !text.is_empty() => format!("{text} ({note})"),
        _ => note,
    })
}

/// Source comments indexed by `(file_name, source_code_info path)`.
/// Used by [`adapt`] and [`documentation`]; neutral contract identity and diff
/// facts deliberately ignore comments.
struct SourceComments {
    by_file: HashMap<String, HashMap<Vec<i32>, String>>,
}

impl SourceComments {
    fn from_pool(pool: &DescriptorPool) -> Self {
        let mut by_file = HashMap::new();
        for file in pool.files() {
            let Some(info) = &file.file_descriptor_proto().source_code_info else {
                continue;
            };
            let mut entries: HashMap<Vec<i32>, String> = HashMap::new();
            for loc in &info.location {
                if loc.path.is_empty() {
                    continue;
                }
                let leading = loc.leading_comments.as_deref().and_then(clean_comment);
                let trailing = loc.trailing_comments.as_deref().and_then(clean_comment);
                let combined = match (leading, trailing) {
                    (Some(l), Some(t)) => Some(format!("{l}\n\n{t}")),
                    (Some(l), None) => Some(l),
                    (None, Some(t)) => Some(t),
                    (None, None) => None,
                };
                if let Some(comment) = combined {
                    entries.entry(loc.path.clone()).or_insert(comment);
                }
            }
            if !entries.is_empty() {
                by_file.insert(file.name().to_owned(), entries);
            }
        }
        Self { by_file }
    }

    fn get(&self, file_name: &str, path: &[i32]) -> Option<&str> {
        self.by_file
            .get(file_name)
            .and_then(|entries| entries.get(path))
            .map(String::as_str)
    }
}

/// Convert native descriptors to the renderer IR. RPC is a native operation
/// label, not an HTTP method; `result` is not an HTTP status code.
pub fn documentation(doc: &Document) -> crate::ApiDocumentation {
    use crate::{Endpoint, Parameter, Response, Schema, Service};
    use indexmap::IndexMap;
    let comments = SourceComments::from_pool(&doc.pool);
    let reference = |name: &str| Schema {
        reference: Some(format!("#/components/schemas/{name}")),
        ..Default::default()
    };
    let mut schemas = IndexMap::new();
    let mut messages = doc.pool.all_messages().collect::<Vec<_>>();
    messages.sort_by(|a, b| a.full_name().cmp(b.full_name()));
    for m in messages {
        let mut fields = m.fields().collect::<Vec<_>>();
        fields.sort_by_key(|f| f.number());
        let properties = fields
            .into_iter()
            .map(|f| {
                let mut schema = match f.kind() {
                    Kind::Message(t) => reference(t.full_name()),
                    Kind::Enum(t) => reference(t.full_name()),
                    _ => Schema {
                        schema_type: Some(type_name(f.kind())),
                        ..Default::default()
                    },
                };
                if f.is_list() {
                    schema = Schema {
                        schema_type: Some("array".into()),
                        items: Some(Box::new(schema)),
                        ..Default::default()
                    };
                }
                let field_note = format!(
                    "Field #{}; JSON name `{}`{}{}{}",
                    f.number(),
                    f.json_name(),
                    f.containing_oneof()
                        .filter(|o| !o.is_synthetic())
                        .map(|o| format!("; oneof `{}`", o.name()))
                        .unwrap_or_default(),
                    if f.field_descriptor_proto()
                        .options
                        .as_ref()
                        .is_some_and(|o| o.deprecated())
                    {
                        "; deprecated"
                    } else {
                        ""
                    },
                    if f.supports_presence() {
                        "; explicit presence"
                    } else {
                        ""
                    }
                );
                schema.description =
                    annotate_inline(comments.get(f.parent_file().name(), f.path()), field_note);
                if schema.reference.is_some() {
                    schema.extensions.insert(
                        crate::markdown::PREFER_REF_DESCRIPTION_EXT.into(),
                        json!(true),
                    );
                }
                (f.name().to_owned(), schema)
            })
            .collect();
        schemas.insert(
            m.full_name().into(),
            Schema {
                schema_type: Some("object".into()),
                title: Some(m.full_name().into()),
                description: annotate_block(
                    comments.get(m.parent_file().name(), m.path()),
                    "Protocol Buffers message".into(),
                ),
                properties: Some(properties),
                required: Some(
                    m.fields()
                        .filter(|f| f.cardinality() == prost_reflect::Cardinality::Required)
                        .map(|f| f.name().into())
                        .collect(),
                ),
                ..Default::default()
            },
        );
    }
    let mut enums = doc.pool.all_enums().collect::<Vec<_>>();
    enums.sort_by(|a, b| a.full_name().cmp(b.full_name()));
    for en in enums {
        let mut values = en.values().collect::<Vec<_>>();
        values.sort_by_key(|v| (v.number(), v.name().to_owned()));
        let enum_file = en.parent_file().name().to_owned();
        let values_summary = values
            .iter()
            .map(
                |v| match comments.get(&enum_file, v.path()).map(inline_comment) {
                    Some(text) if !text.is_empty() => {
                        format!("`{}` = {} ({text})", v.name(), v.number())
                    }
                    _ => format!("`{}` = {}", v.name(), v.number()),
                },
            )
            .collect::<Vec<_>>()
            .join(", ");
        schemas.insert(
            en.full_name().into(),
            Schema {
                schema_type: Some("enum".into()),
                title: Some(en.full_name().into()),
                description: annotate_block(comments.get(&enum_file, en.path()), values_summary),
                enum_values: Some(values.iter().map(|v| json!(v.name())).collect()),
                ..Default::default()
            },
        );
    }
    let mut services = vec![];
    let mut endpoints = vec![];
    for s in doc.pool.services() {
        let service_file = s.parent_file().name().to_owned();
        services.push(Service {
            name: s.full_name().into(),
            description: annotate_block(
                comments.get(&service_file, s.path()),
                "gRPC service".into(),
            ),
        });
        for rpc in s.methods() {
            let streaming = match (rpc.is_client_streaming(), rpc.is_server_streaming()) {
                (false, false) => "unary",
                (true, false) => "client streaming",
                (false, true) => "server streaming",
                (true, true) => "bidirectional streaming",
            };
            let mut responses = IndexMap::new();
            responses.insert(
                "result".into(),
                Response {
                    reference: None,
                    description: Some(rpc.output().full_name().into()),
                    summary: None,
                    schema: Some(reference(rpc.output().full_name())),
                    content: None,
                    extensions: HashMap::new(),
                },
            );
            let rpc_note = format!(
                "{streaming}; input `{}` → result `{}`",
                rpc.input().full_name(),
                rpc.output().full_name()
            );
            endpoints.push(Endpoint {
                path: rpc.full_name().into(),
                method: "RPC".into(),
                surface: crate::OperationSurface::Path,
                servers: Vec::new(),
                services: vec![s.full_name().into()],
                summary: Some(rpc.name().into()),
                description: annotate_block(comments.get(&service_file, rpc.path()), rpc_note),
                operation_id: Some(rpc.full_name().into()),
                parameters: vec![Parameter {
                    reference: None,
                    name: rpc.input().full_name().into(),
                    description: Some("RPC input message".into()),
                    summary: None,
                    parameter_in: "body".into(),
                    required: Some(true),
                    schema: Some(reference(rpc.input().full_name())),
                    example: None,
                    examples: None,
                    extensions: HashMap::new(),
                    media_type: None,
                }],
                responses,
                deprecated: rpc
                    .method_descriptor_proto()
                    .options
                    .as_ref()
                    .is_some_and(|o| o.deprecated()),
                security: None,
                untagged: false,
                extensions: IndexMap::new(),
            });
        }
    }
    services.sort_by(|a, b| a.name.cmp(&b.name));
    endpoints.sort_by(|a, b| a.path.cmp(&b.path));
    let declared_services = services.iter().map(|s| s.name.clone()).collect();
    crate::ApiDocumentation{title:"Protocol Buffers / gRPC".into(),version:String::new(),summary:None,license:None,json_schema_dialect:None,pointer_targets:IndexMap::new(),description:Some("Native Protocol Buffers contract. RPC selectors use fully qualified method names; schemas use fully qualified type names.".into()),services,endpoints,servers:vec![],security_schemes:IndexMap::new(),security_definitions:IndexMap::new(),security:None,schemas,unparsed_schemas:IndexMap::new(),examples:IndexMap::new(),declared_services,source:Default::default()}
}
/// Human-readable diff containing native rules and compatibility dimensions.
pub fn write_diff(
    writer: &mut impl std::io::Write,
    changes: &[Change],
    report: bool,
    old: &Document,
    new: &Document,
) -> Result<()> {
    write_diff_with_warnings(writer, changes, report, old, new, &[])
}

/// [`write_diff`] with CLI accept-entry warning lines rendered after the title.
pub(crate) fn write_diff_with_warnings(
    writer: &mut impl std::io::Write,
    changes: &[Change],
    report: bool,
    old: &Document,
    new: &Document,
    accept_warnings: &[String],
) -> Result<()> {
    writeln!(writer, "# Protocol Buffers / gRPC changes\n")?;
    for message in accept_warnings {
        writeln!(writer, "> **Warning:** {message}.\n")?;
    }
    if changes.is_empty() {
        writeln!(writer, "No contract changes.")?;
    }
    for c in changes {
        let NativeLocation::Protobuf { full_name, number } = &c.native else {
            continue;
        };
        writeln!(
            writer,
            "- **{:?}** `{full_name}`{} — `{}` ({}){}\n  - {:?}: `{}`",
            c.severity,
            number.map(|n| format!(" #{n}")).unwrap_or_default(),
            c.native_kind,
            c.impacts.join(", "),
            if c.accepted { " (accepted)" } else { "" },
            c.kind,
            crate::diff::json::canonical_json(&c.details)
        )?;
    }
    crate::diff::write_accepted_changes(writer, changes, |c| match &c.native {
        NativeLocation::Protobuf { full_name, number } => match number {
            Some(number) => format!("{full_name} #{number}"),
            None => full_name.clone(),
        },
        _ => "-".to_string(),
    })?;
    if report {
        writeln!(
            writer,
            "\n## Report\n\n| Surface | Old | New |\n|---|---:|---:|\n| Entities | {} | {} |\n| Descriptor files | {} | {} |",
            adapt(old).entities.len(),
            adapt(new).entities.len(),
            old.pool.files().len(),
            new.pool.files().len()
        )?;
    }
    writer.flush()?;
    Ok(())
}
