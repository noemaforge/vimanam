//! Parse OpenAPI specs, compare their contracts, and render focused Markdown context.
//! Protobuf and GraphQL adapters live in `contract::protobuf` and
//! `contract::graphql` (enabled by the `protobuf` and `graphql` features),
//! mapped onto the format-neutral [`contract`] model.
//!
//! Default features include the CLI binary and every adapter (`openapi`,
//! `yaml`, `protobuf`, `graphql`, `gitrefs`). Library and `wasm32-unknown-unknown`
//! consumers can opt into only the adapters they need, e.g.
//! `vimanam = { version = "...", default-features = false, features = ["openapi"] }`.
//! Library routines never write to stdout/stderr: rendering accepts a writer,
//! optional notices go to a caller callback, and parsing logs through `log`.
//!
//! ```no_run
//! # fn main() -> anyhow::Result<()> {
//! # #[cfg(feature = "openapi")]
//! # {
//! let old = vimanam::parse_openapi("immich-v1.105.1.json")?;
//! let new = vimanam::parse_openapi("immich-v1.106.0.json")?;
//! let old_sha = vimanam::diff::json::sha256_hex(&std::fs::read("immich-v1.105.1.json")?);
//! let new_sha = vimanam::diff::json::sha256_hex(&std::fs::read("immich-v1.106.0.json")?);
//! let diff = vimanam::diff::diff(&old, &new);
//! let document = vimanam::diff::json::to_json(&diff, None, &old_sha, &new_sha);
//! for change in &document.changes {
//!     println!("{} {:?} {:?}", change.id, change.kind, change.severity);
//! }
//! # }
//! # Ok(())
//! # }
//! ```
//!
//! For hashes tied to exactly the bytes parsed, use `parse_openapi_bytes`.
//! Select operations with [`DocConfig::operation_selector`] and schemas with
//! [`DocConfig::schema_names`] or [`DocConfig::schema_fields`], then call
//! [`markdown::generate_markdown`]. See [`DocConfig::unfiltered`] for defaults.

#![warn(missing_docs)]

pub mod contract;
#[cfg(feature = "cli")]
mod costs;
pub mod diff;
#[cfg(feature = "gitrefs")]
pub mod gitrefs;
pub mod markdown;
#[cfg_attr(not(feature = "openapi"), allow(dead_code))]
mod models;
#[cfg(feature = "openapi")]
mod parser;
mod report;
#[cfg_attr(not(feature = "openapi"), allow(dead_code))]
mod resolve;
#[cfg(feature = "openapi")]
mod security_schemes;
pub mod selection;
#[cfg(feature = "cli")]
mod stats;
#[cfg_attr(not(feature = "openapi"), allow(dead_code))]
mod utils;

// The argument/application adapter is outside the core library surface.
#[cfg(feature = "cli")]
#[doc(hidden)]
#[allow(missing_docs)]
pub mod cli;

pub use models::{
    AdditionalProperties, ApiDocumentation, DetailLevel, DocConfig, Encoding, Endpoint, Example,
    GroupBy, Header, License, MediaType, OperationRef, OperationSelector, OperationSurface,
    Parameter, Response, Schema, Schema31, Schema31Field, SchemeReference, SecurityDefinition,
    SecurityRequirement, Service, SortMethod, SourceText, TokenEstimator, UnparsedSchema,
    UnresolvedReason, UnresolvedReference,
};
#[cfg(feature = "openapi")]
pub use parser::{parse_openapi, parse_openapi_bytes};
