//! The parsed source model (`spec`, `schema`) and the version-agnostic
//! intermediate representation (`ir`) the generator and the differ consume.
//!
//! The parts are private modules; everything another module names is
//! re-exported here, so `crate::models::X` (and `lib.rs`'s public re-exports)
//! keep resolving regardless of which part holds the item.

mod ir;
mod schema;
mod source_node;
mod spec;

pub use ir::{
    ApiDocumentation, DetailLevel, DocConfig, Endpoint, GroupBy, OperationRef, OperationSelector,
    OperationSurface, SchemeReference, SecurityDefinition, SecurityRequirement, Service,
    SortMethod, SourceText, TokenEstimator, UnparsedSchema, UnresolvedReason, UnresolvedReference,
};
pub(crate) use ir::{GRAPHQL_OPERATION_METHODS, SplitMode, is_proto_source};
#[cfg(feature = "openapi")]
#[cfg(feature = "openapi")]
pub(crate) use ir::{SourceSyntax, read_source};
pub(crate) use schema::TYPE_UNION_SEPARATOR;
pub use schema::{AdditionalProperties, Schema, Schema31, Schema31Field};
pub(crate) use source_node::SourceNode;
pub use spec::{Encoding, Example, Header, License, MediaType, Parameter, Response};
pub(crate) use spec::{OpenApiSpec, PathItem, RequestBody};
