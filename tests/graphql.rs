//! GraphQL adapter: real-schema fixtures, one test per compatibility rule,
//! SDL/introspection parity, multi-file merging and focused context.
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use vimanam::contract::graphql::{self, Document};
use vimanam::contract::{Change, ChangeKind, Severity};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/graphql")
        .join(name)
}
fn sdl(text: &str) -> Document {
    Document::from_sdl(&[("inline.graphql".into(), text.into())]).unwrap()
}
fn changes(old: &str, new: &str) -> Vec<Change> {
    graphql::diff(&sdl(old), &sdl(new)).unwrap()
}
fn coordinate(c: &Change) -> &str {
    match &c.native {
        vimanam::contract::NativeLocation::Graphql { coordinate } => coordinate,
        _ => panic!("non-GraphQL location"),
    }
}
/// Exactly one fact with this native rule; return it.
fn only(changes: &[Change], native_kind: &str) -> Change {
    let matching: Vec<_> = changes
        .iter()
        .filter(|c| c.native_kind == native_kind)
        .collect();
    assert_eq!(matching.len(), 1, "{native_kind} in {changes:#?}");
    matching[0].clone()
}
fn assert_rule(
    old: &str,
    new: &str,
    native_kind: &str,
    at: &str,
    kind: ChangeKind,
    severity: Severity,
) {
    let all = changes(old, new);
    let c = only(&all, native_kind);
    assert_eq!(coordinate(&c), at);
    assert_eq!(c.kind, kind);
    assert_eq!(c.severity, severity, "{native_kind}");
}
fn summary(changes: &[Change]) -> Vec<Value> {
    let mut rows: Vec<_> = changes
        .iter()
        .map(|c| {
            json!({"coordinate": coordinate(c), "kind": c.kind, "native_kind": c.native_kind, "severity": c.severity})
        })
        .collect();
    rows.sort_by_key(|r| (r["coordinate"].to_string(), r["native_kind"].to_string()));
    rows
}

const BASE: &str = r#"
type Query { user(id: ID!): User  users(first: Int = 10): [User!]! }
type User implements Node { id: ID!  name: String!  role: Role  bio: String }
interface Node { id: ID! }
enum Role { ADMIN USER }
input Filter { name: String  limit: Int = 5 }
union Search = User | Post
type Post { id: ID! }
"#;

// ----------------------------------------------------------------------------
// Real public schema at two versions

#[test]
fn real_schema_matches_checked_in_expected_change_list() {
    let expected: Value =
        serde_json::from_slice(&std::fs::read(fixture("spacex-land-expected.json")).unwrap())
            .unwrap();
    let old = Document::read(&fixture("spacex-land-64a7fa9.graphql")).unwrap();
    let new = Document::read(&fixture("spacex-land-0a482d1.graphql")).unwrap();
    let facts = graphql::diff(&old, &new).unwrap();
    assert_eq!(Value::Array(summary(&facts)), expected);
    // Introspection inputs of the same versions yield the same list and IDs.
    let old_i = Document::read(&fixture("spacex-land-64a7fa9.introspection.json")).unwrap();
    let new_i = Document::read(&fixture("spacex-land-0a482d1.introspection.json")).unwrap();
    assert_eq!(old_i.source, graphql::SourceKind::Introspection);
    let from_introspection = graphql::diff(&old_i, &new_i).unwrap();
    assert_eq!(from_introspection, facts);
}

#[test]
fn sdl_and_introspection_are_the_same_surface() {
    for version in ["64a7fa9", "0a482d1"] {
        let s = Document::read(&fixture(&format!("spacex-land-{version}.graphql"))).unwrap();
        let i = Document::read(&fixture(&format!(
            "spacex-land-{version}.introspection.json"
        )))
        .unwrap();
        assert!(graphql::diff(&s, &i).unwrap().is_empty(), "{version}");
        assert_eq!(graphql::adapt(&s), graphql::adapt(&i), "{version}");
    }
}

#[test]
fn v2_json_summary_and_has_breaking() {
    let old = Document::read(&fixture("spacex-land-64a7fa9.graphql")).unwrap();
    let new = Document::read(&fixture("spacex-land-0a482d1.graphql")).unwrap();
    let doc = vimanam::contract::json::to_json(
        graphql::adapt(&old),
        graphql::adapt(&new),
        graphql::diff(&old, &new).unwrap(),
        "a",
        "b",
        None,
    );
    let value = serde_json::to_value(&doc).unwrap();
    assert_eq!(value["schema_version"], 2);
    assert_eq!(value["old"]["contract"]["format"], "graphql");
    assert_eq!(value["summary"]["operations_added"], 4);
    assert_eq!(value["summary"]["breaking"], 1);
    assert_eq!(value["summary"]["non_breaking"], 8);
    // Result.count is reachable from the surviving launchesPastResult field
    // but is a type-level fact, so operations_changed stays zero.
    assert_eq!(value["summary"]["operations_changed"], 0);
    assert!(doc.has_breaking());
    let round: vimanam::contract::json::JsonDiff = serde_json::from_value(value).unwrap();
    assert_eq!(round.changes.len(), 9);
}

// ----------------------------------------------------------------------------
// Breaking rules, one test each

#[test]
fn breaking_removed_type() {
    assert_rule(
        BASE,
        &BASE
            .replace("type Post { id: ID! }", "")
            .replace("| Post", ""),
        "TYPE_REMOVED",
        "Post",
        ChangeKind::TypeRemoved,
        Severity::Breaking,
    );
}

#[test]
fn breaking_removed_field() {
    assert_rule(
        BASE,
        &BASE.replace("bio: String }", "}"),
        "FIELD_REMOVED",
        "User.bio",
        ChangeKind::FieldRemoved,
        Severity::Breaking,
    );
}

#[test]
fn breaking_removed_root_field_is_operation_removed() {
    assert_rule(
        BASE,
        &BASE.replace("users(first: Int = 10): [User!]! ", ""),
        "FIELD_REMOVED",
        "Query.users",
        ChangeKind::OperationRemoved,
        Severity::Breaking,
    );
}

#[test]
fn breaking_removed_argument() {
    assert_rule(
        BASE,
        &BASE.replace("users(first: Int = 10)", "users"),
        "ARG_REMOVED",
        "Query.users(first:)",
        ChangeKind::ArgumentRemoved,
        Severity::Breaking,
    );
}

#[test]
fn breaking_removed_input_field() {
    assert_rule(
        BASE,
        &BASE.replace("name: String  limit", "limit"),
        "INPUT_FIELD_REMOVED",
        "Filter.name",
        ChangeKind::FieldRemoved,
        Severity::Breaking,
    );
}

#[test]
fn breaking_removed_enum_value() {
    assert_rule(
        BASE,
        &BASE.replace("ADMIN USER", "USER"),
        "ENUM_VALUE_REMOVED",
        "Role.ADMIN",
        ChangeKind::EnumValueRemoved,
        Severity::Breaking,
    );
}

#[test]
fn breaking_output_field_made_nullable() {
    assert_rule(
        BASE,
        &BASE.replace("name: String!", "name: String"),
        "FIELD_MADE_NULLABLE",
        "User.name",
        ChangeKind::NullabilityChanged,
        Severity::Breaking,
    );
    // Inner list nullability is directional too.
    assert_rule(
        BASE,
        &BASE.replace("[User!]!", "[User]!"),
        "FIELD_MADE_NULLABLE",
        "Query.users",
        ChangeKind::NullabilityChanged,
        Severity::Breaking,
    );
}

#[test]
fn breaking_input_field_made_non_null_without_default() {
    assert_rule(
        BASE,
        &BASE.replace(
            "input Filter { name: String ",
            "input Filter { name: String! ",
        ),
        "INPUT_FIELD_MADE_NON_NULL",
        "Filter.name",
        ChangeKind::FieldRequiredChanged,
        Severity::Breaking,
    );
}

#[test]
fn breaking_argument_made_non_null_without_default() {
    assert_rule(
        BASE,
        &BASE.replace("users(first: Int = 10)", "users(first: Int!)"),
        "ARG_MADE_NON_NULL",
        "Query.users(first:)",
        ChangeKind::ArgumentRequiredChanged,
        Severity::Breaking,
    );
}

#[test]
fn breaking_added_required_argument() {
    assert_rule(
        BASE,
        &BASE.replace("user(id: ID!)", "user(id: ID!, org: ID!)"),
        "ARG_ADDED_REQUIRED",
        "Query.user(org:)",
        ChangeKind::ArgumentAdded,
        Severity::Breaking,
    );
}

#[test]
fn breaking_added_required_input_field() {
    assert_rule(
        BASE,
        &BASE.replace("limit: Int = 5 }", "limit: Int = 5  org: ID! }"),
        "INPUT_FIELD_ADDED_REQUIRED",
        "Filter.org",
        ChangeKind::FieldAdded,
        Severity::Breaking,
    );
}

#[test]
fn breaking_argument_type_changed() {
    assert_rule(
        BASE,
        &BASE.replace("user(id: ID!)", "user(id: String!)"),
        "ARG_TYPE_CHANGED",
        "Query.user(id:)",
        ChangeKind::ArgumentTypeChanged,
        Severity::Breaking,
    );
}

#[test]
fn breaking_input_field_type_changed() {
    assert_rule(
        BASE,
        &BASE.replace("limit: Int = 5", "limit: [Int] = 5"),
        "INPUT_FIELD_TYPE_CHANGED",
        "Filter.limit",
        ChangeKind::FieldTypeChanged,
        Severity::Breaking,
    );
}

#[test]
fn breaking_output_field_type_changed() {
    assert_rule(
        BASE,
        &BASE.replace("bio: String", "bio: Int"),
        "FIELD_TYPE_CHANGED",
        "User.bio",
        ChangeKind::FieldTypeChanged,
        Severity::Breaking,
    );
}

#[test]
fn breaking_type_removed_from_union() {
    assert_rule(
        BASE,
        &BASE.replace("User | Post", "User"),
        "UNION_MEMBER_REMOVED",
        "Search",
        ChangeKind::ConstraintChanged,
        Severity::Breaking,
    );
}

#[test]
fn breaking_interface_removed_from_object() {
    assert_rule(
        BASE,
        &BASE.replace("type User implements Node", "type User"),
        "INTERFACE_REMOVED",
        "User",
        ChangeKind::ConstraintChanged,
        Severity::Breaking,
    );
}

#[test]
fn breaking_changed_type_kind() {
    let all = changes(
        BASE,
        &BASE
            .replace("type Post { id: ID! }", "input Post { id: ID! }")
            .replace("| Post", ""),
    );
    let c = only(&all, "TYPE_KIND_CHANGED");
    assert_eq!(coordinate(&c), "Post");
    assert_eq!(c.kind, ChangeKind::TypeKindChanged);
    assert_eq!(c.severity, Severity::Breaking);
    assert_eq!(
        c.details,
        json!({"before": "OBJECT", "after": "INPUT_OBJECT"})
    );
}

#[test]
fn breaking_root_type_removed() {
    let old = format!("{BASE} type Mutation {{ ping: Boolean }}");
    let all = changes(&old, BASE);
    assert_eq!(only(&all, "ROOT_TYPE_REMOVED").severity, Severity::Breaking);
    let op = only(&all, "FIELD_REMOVED");
    assert_eq!(coordinate(&op), "Mutation.ping");
    assert_eq!(op.kind, ChangeKind::OperationRemoved);
}

// ----------------------------------------------------------------------------
// Non-breaking and review rules

#[test]
fn non_breaking_rules() {
    for (new, native, kind) in [
        (
            BASE.replace("user(id: ID!)", "user(id: ID!, org: ID)"),
            "ARG_ADDED_OPTIONAL",
            ChangeKind::ArgumentAdded,
        ),
        (
            BASE.replace("user(id: ID!)", "user(id: ID!, n: Int! = 1)"),
            "ARG_ADDED_OPTIONAL",
            ChangeKind::ArgumentAdded,
        ),
        (
            BASE.replace("bio: String }", "bio: String  age: Int }"),
            "FIELD_ADDED",
            ChangeKind::FieldAdded,
        ),
        (
            format!("{BASE} type Extra {{ x: Int }}"),
            "TYPE_ADDED",
            ChangeKind::TypeAdded,
        ),
        (
            BASE.replace("bio: String", "bio: String!"),
            "FIELD_MADE_NON_NULL",
            ChangeKind::NullabilityChanged,
        ),
        (
            BASE.replace("user(id: ID!)", "user(id: ID)"),
            "ARG_MADE_NULLABLE",
            ChangeKind::ArgumentRequiredChanged,
        ),
        (
            BASE.replace("users(first: Int = 10)", "users(first: Int! = 10)"),
            "ARG_MADE_NON_NULL_WITH_DEFAULT",
            ChangeKind::ArgumentRequiredChanged,
        ),
        (
            BASE.replace("limit: Int = 5 }", "limit: Int = 5  org: ID }"),
            "INPUT_FIELD_ADDED_OPTIONAL",
            ChangeKind::FieldAdded,
        ),
        (
            BASE.replace(
                "type User implements Node",
                "type User implements Node & Extra",
            )
            .replace(
                "interface Node",
                "interface Extra { id: ID! } interface Node",
            ),
            "INTERFACE_ADDED",
            ChangeKind::ConstraintChanged,
        ),
    ] {
        let all = changes(BASE, &new);
        let c = only(&all, native);
        assert_eq!(c.kind, kind, "{native}");
        assert_eq!(c.severity, Severity::NonBreaking, "{native}");
        assert!(
            all.iter().all(|c| c.severity != Severity::Breaking),
            "{native}: {all:#?}"
        );
    }
}

#[test]
fn review_enum_value_added_to_output_enum() {
    assert_rule(
        BASE,
        &BASE.replace("ADMIN USER", "ADMIN USER GUEST"),
        "ENUM_VALUE_ADDED_TO_OUTPUT",
        "Role.GUEST",
        ChangeKind::EnumValueAdded,
        Severity::Review,
    );
}

#[test]
fn input_only_enum_value_added_is_non_breaking() {
    let old = format!("{BASE} enum Sort {{ ASC }} input Order {{ sort: Sort }}");
    let new = old.replace("{ ASC }", "{ ASC DESC }");
    let c = only(&changes(&old, &new), "ENUM_VALUE_ADDED");
    assert_eq!(c.severity, Severity::NonBreaking);
}

#[test]
fn review_default_value_changed() {
    assert_rule(
        BASE,
        &BASE.replace("first: Int = 10", "first: Int = 20"),
        "ARG_DEFAULT_CHANGED",
        "Query.users(first:)",
        ChangeKind::DefaultChanged,
        Severity::Review,
    );
    assert_rule(
        BASE,
        &BASE.replace("limit: Int = 5", "limit: Int"),
        "INPUT_FIELD_DEFAULT_CHANGED",
        "Filter.limit",
        ChangeKind::DefaultChanged,
        Severity::Review,
    );
}

#[test]
fn review_union_member_added() {
    let new = format!(
        "{} type Comment {{ id: ID! }}",
        BASE.replace("User | Post", "User | Post | Comment")
    );
    let c = only(&changes(BASE, &new), "UNION_MEMBER_ADDED");
    assert_eq!(c.severity, Severity::Review);
}

#[test]
fn description_only_changes_are_not_reported() {
    let described = r#"
"The root" type Query { "Find" user("which" id: ID!): User  users(first: Int = 10): [User!]! }
"A person" type User implements Node { "id" id: ID!  name: String!  role: Role  bio: String }
interface Node { id: ID! }
enum Role { "admin" ADMIN USER }
input Filter { "n" name: String  limit: Int = 5 }
union Search = User | Post
type Post { id: ID! }
"#;
    assert!(changes(BASE, described).is_empty());
}

#[test]
fn deprecation_is_an_advisory_fact() {
    let all = changes(
        BASE,
        &BASE.replace("bio: String", "bio: String @deprecated"),
    );
    let c = only(&all, "DEPRECATION_ADDED");
    assert_eq!(c.kind, ChangeKind::DeprecatedChanged);
    assert_eq!(c.severity, Severity::NonBreaking);
    assert_eq!(
        c.details["after"]["deprecation_reason"],
        "No longer supported"
    );
    let reason = changes(
        &BASE.replace("bio: String", "bio: String @deprecated"),
        &BASE.replace(
            "bio: String",
            r#"bio: String @deprecated(reason: "Use about")"#,
        ),
    );
    assert_eq!(
        only(&reason, "DEPRECATION_REASON_CHANGED").severity,
        Severity::NonBreaking
    );
}

// ----------------------------------------------------------------------------
// Relay pagination

const CONNECTION: &str = r#"
type PageInfo { hasNextPage: Boolean! endCursor: String }
type UserEdge { node: User cursor: String! }
type UserConnection { edges: [UserEdge] pageInfo: PageInfo! }
"#;

#[test]
fn list_becoming_relay_connection_is_breaking_pagination_change() {
    let old = format!("{BASE}{CONNECTION}");
    let new = old.replace(
        "users(first: Int = 10): [User!]!",
        "users(first: Int = 10, after: String): UserConnection!",
    );
    let all = changes(&old, &new);
    let p = only(&all, "RELAY_CONNECTION_ADOPTED");
    assert_eq!(coordinate(&p), "Query.users");
    assert_eq!(p.kind, ChangeKind::PaginationChanged);
    assert_eq!(p.severity, Severity::Breaking);
    assert_eq!(p.details["before"]["shape"], "list");
    assert_eq!(p.details["after"]["shape"], "connection");
    assert_eq!(p.details["after"]["item"], "User");
    // The underlying type fact is reported separately.
    assert_eq!(
        only(&all, "FIELD_TYPE_CHANGED").severity,
        Severity::Breaking
    );
    // And the reverse.
    assert_eq!(
        only(&changes(&new, &old), "RELAY_CONNECTION_REMOVED").severity,
        Severity::Breaking
    );
}

#[test]
fn connection_default_change_is_review_pagination_change() {
    let old = format!("{BASE}{CONNECTION}").replace(
        "users(first: Int = 10): [User!]!",
        "users(first: Int = 10, after: String): UserConnection!",
    );
    let new = old.replace("first: Int = 10", "first: Int = 50");
    let all = changes(&old, &new);
    let p = only(&all, "RELAY_CONNECTION_CONTROLS_CHANGED");
    assert_eq!(p.severity, Severity::Review);
    assert_eq!(p.details["before"]["controls"]["first"]["default"], "10");
    assert_eq!(p.details["after"]["controls"]["first"]["default"], "50");
    assert_eq!(only(&all, "ARG_DEFAULT_CHANGED").severity, Severity::Review);
}

#[test]
fn connection_shape_without_first_after_is_not_pagination() {
    let old = format!("{BASE}{CONNECTION}");
    let new = old.replace(
        "users(first: Int = 10): [User!]!",
        "users(first: Int = 10): UserConnection!",
    );
    assert!(
        changes(&old, &new)
            .iter()
            .all(|c| c.kind != ChangeKind::PaginationChanged)
    );
}

/// Matrix 3 of #139: `items` becomes `ItemConnection` with these fields.
fn connection_adoption(fields: &str, args: &str, page_info: &str) -> Vec<Change> {
    let old = "type Item { id: ID! }\ntype Query { items: [Item!]! }\n";
    let new = format!(
        "type Item {{ id: ID! }}\ntype PageInfo {{ {page_info} }}\n\
         type ItemEdge {{ node: Item! cursor: String! }}\n\
         type ItemConnection {{ {fields} }}\ntype Query {{ items({args}): ItemConnection! }}\n"
    );
    changes(old, &new)
}
const FULL_PAGE_INFO: &str = "endCursor: String hasNextPage: Boolean!";

#[test]
fn nodes_connections_are_pagination_with_matched_fields() {
    for (fields, args, matched) in [
        (
            "edges: [ItemEdge!]! pageInfo: PageInfo!",
            "first: Int, after: String",
            "edges",
        ),
        (
            "nodes: [Item!]! pageInfo: PageInfo!",
            "first: Int, after: String",
            "nodes",
        ),
        (
            "edges: [ItemEdge!]! nodes: [Item!]! pageInfo: PageInfo!",
            "first: Int, after: String",
            "edges+nodes",
        ),
        (
            "edges: [ItemEdge!]! pageInfo: PageInfo!",
            "last: Int, before: String",
            "edges",
        ),
        (
            "nodes: [Item!]! pageInfo: PageInfo! totalCount: Int!",
            "first: Int, after: String",
            "nodes",
        ),
        (
            "nodes: [Item!]! pageInfo: PageInfo!",
            "last: Int, before: String",
            "nodes",
        ),
    ] {
        let all = connection_adoption(fields, args, FULL_PAGE_INFO);
        let p = only(&all, "RELAY_CONNECTION_ADOPTED");
        assert_eq!(p.kind, ChangeKind::PaginationChanged, "{fields}");
        assert_eq!(p.severity, Severity::Breaking, "{fields}");
        assert_eq!(p.details["confidence"], "declared", "{fields}");
        assert_eq!(p.details["connection_fields"], matched, "{fields}");
        assert_eq!(p.details["after"]["item"], "Item", "{fields}");
        assert_eq!(p.details["after"]["connection"], "ItemConnection");
    }
}

#[test]
fn nodes_connection_without_full_page_info_is_inferred() {
    let all = connection_adoption(
        "nodes: [Item!]! pageInfo: PageInfo!",
        "first: Int, after: String",
        "hasNextPage: Boolean!",
    );
    let p = only(&all, "RELAY_CONNECTION_ADOPTED");
    assert_eq!(p.details["confidence"], "inferred");
    assert_eq!(p.details["connection_fields"], "nodes");
    // Relay `edges` stays declared whatever `pageInfo` declares.
    let all = connection_adoption(
        "edges: [ItemEdge!]! pageInfo: PageInfo!",
        "first: Int, after: String",
        "hasNextPage: Boolean!",
    );
    assert_eq!(
        only(&all, "RELAY_CONNECTION_ADOPTED").details["confidence"],
        "declared"
    );
}

#[test]
fn non_connection_shapes_stay_undetected() {
    for (fields, args) in [
        (
            "items: [Item!]! nextCursor: String",
            "limit: Int, cursor: String",
        ),
        ("edges: [ItemEdge!]!", "first: Int, after: String"),
        ("nodes: [Item!]!", "first: Int, after: String"),
        // `nodes` must be a list.
        (
            "nodes: Item pageInfo: PageInfo!",
            "first: Int, after: String",
        ),
        (
            "nodes: [Item!]! pageInfo: PageInfo!",
            "limit: Int, cursor: String",
        ),
    ] {
        assert!(
            connection_adoption(fields, args, FULL_PAGE_INFO)
                .iter()
                .all(|c| c.kind != ChangeKind::PaginationChanged),
            "{fields} ({args})"
        );
    }
}

#[test]
fn adding_nodes_beside_edges_is_not_a_pagination_change() {
    let before = format!(
        "type Item {{ id: ID! }}\ntype PageInfo {{ {FULL_PAGE_INFO} }}\n\
         type ItemEdge {{ node: Item! cursor: String! }}\n\
         type ItemConnection {{ edges: [ItemEdge!]! pageInfo: PageInfo! }}\n\
         type Query {{ items(first: Int, after: String): ItemConnection! }}\n"
    );
    let after = before.replace(
        "edges: [ItemEdge!]! pageInfo",
        "edges: [ItemEdge!]! nodes: [Item!]! pageInfo",
    );
    assert!(
        changes(&before, &after)
            .iter()
            .all(|c| c.kind != ChangeKind::PaginationChanged)
    );
    // Removing a nodes connection reports the shape it had.
    let nodes = after.replace("edges: [ItemEdge!]! ", "");
    let list = "type Item { id: ID! }\ntype Query { items: [Item!]! }\n";
    let p = only(&changes(&nodes, list), "RELAY_CONNECTION_REMOVED");
    assert_eq!(p.details["connection_fields"], "nodes");
}

// ----------------------------------------------------------------------------
// Input handling

#[test]
fn multi_file_sdl_merges_extensions_in_any_order() {
    let merged = Document::from_sdl(&[
        (
            "a.graphql".into(),
            "extend type Query { posts: [Post!]! } extend enum Role { GUEST }".into(),
        ),
        ("b.graphql".into(), BASE.into()),
    ])
    .unwrap();
    let single = sdl(&BASE
        .replace("[User!]! }", "[User!]!  posts: [Post!]! }")
        .replace("ADMIN USER", "ADMIN USER GUEST"));
    assert!(graphql::diff(&single, &merged).unwrap().is_empty());
    assert_eq!(graphql::adapt(&single), graphql::adapt(&merged));
}

#[test]
fn merge_errors_name_the_files() {
    let duplicate = Document::from_sdl(&[
        ("a.graphql".into(), BASE.into()),
        ("b.graphql".into(), "type Post { id: ID! }".into()),
    ])
    .unwrap_err()
    .to_string();
    assert!(
        duplicate.contains("Duplicate GraphQL type Post in b.graphql and a.graphql"),
        "{duplicate}"
    );
    let unknown = Document::from_sdl(&[("a.graphql".into(), "type Query { x: Missing }".into())])
        .unwrap_err()
        .to_string();
    assert!(
        unknown.contains("Unknown GraphQL type Missing referenced by Query.x"),
        "{unknown}"
    );
    let dangling = Document::from_sdl(&[(
        "a.graphql".into(),
        "type Query { x: Int } extend type Nope { y: Int }".into(),
    )])
    .unwrap_err()
    .to_string();
    assert!(
        dangling.contains("extends undefined type Nope"),
        "{dangling}"
    );
    let field = Document::from_sdl(&[(
        "a.graphql".into(),
        "type Query { x: Int } extend type Query { x: Int }".into(),
    )])
    .unwrap_err()
    .to_string();
    assert!(field.contains("Duplicate GraphQL field Query.x"), "{field}");
}

#[test]
fn custom_schema_roots_are_respected() {
    let doc = sdl("schema { query: Root } type Root { a: Int } type Query { b: Int }");
    assert_eq!(doc.roots.get("query").map(String::as_str), Some("Root"));
    let docs = graphql::documentation(&doc);
    assert_eq!(docs.endpoints.len(), 1);
    assert_eq!(docs.endpoints[0].path, "Root.a");
    assert!(docs.schemas.contains_key("Query"));
}

#[test]
fn introspection_defaults_compare_canonically_with_sdl() {
    let s = sdl(
        r#"type Query { f(o: In = {b: 2, a: "x"}, l: [Int] = [1, 2], e: Role = A): Int } input In { a: String b: Int } enum Role { A }"#,
    );
    let intro = json!({"__schema": {
    "queryType": {"name": "Query"}, "mutationType": null, "subscriptionType": null,
    "types": [
        {"kind": "OBJECT", "name": "Query", "fields": [{"name": "f", "args": [
            {"name": "o", "type": {"kind": "INPUT_OBJECT", "name": "In"}, "defaultValue": "{a: \"x\", b: 2}"},
            {"name": "l", "type": {"kind": "LIST", "ofType": {"kind": "SCALAR", "name": "Int"}}, "defaultValue": "[1,2]"},
            {"name": "e", "type": {"kind": "ENUM", "name": "Role"}, "defaultValue": "A"}
        ], "type": {"kind": "SCALAR", "name": "Int"}, "isDeprecated": false}], "interfaces": []},
        {"kind": "INPUT_OBJECT", "name": "In", "inputFields": [
            {"name": "a", "type": {"kind": "SCALAR", "name": "String"}, "defaultValue": null},
            {"name": "b", "type": {"kind": "SCALAR", "name": "Int"}, "defaultValue": null}
        ]},
        {"kind": "ENUM", "name": "Role", "enumValues": [{"name": "A", "isDeprecated": false}]},
        {"kind": "SCALAR", "name": "Int"}, {"kind": "SCALAR", "name": "String"},
        {"kind": "OBJECT", "name": "__Type", "fields": []}
    ]}});
    let i =
        Document::from_introspection(serde_json::to_string(&intro).unwrap().as_bytes()).unwrap();
    assert!(
        graphql::diff(&s, &i).unwrap().is_empty(),
        "{:#?}",
        graphql::diff(&s, &i)
    );
}

#[test]
fn ids_are_stable_and_independent_of_order_and_descriptions() {
    let a = graphql::adapt(&sdl(BASE));
    let reordered = sdl(&format!(
        "{}\n{}",
        "\"x\" type Post { id: ID! }",
        BASE.replace("type Post { id: ID! }", "")
    ));
    let b = graphql::adapt(&reordered);
    let ids = |c: &vimanam::contract::Contract| {
        let mut v: Vec<_> = c.entities.iter().map(|e| e.id.clone()).collect();
        v.sort();
        v
    };
    assert_eq!(ids(&a), ids(&b));
    let first = changes(BASE, &BASE.replace("bio: String }", "}"));
    let second = changes(BASE, &BASE.replace("bio: String }", "}"));
    assert_eq!(first[0].id, second[0].id);
    assert!(first[0].id.starts_with("vc2_"));
}

// ----------------------------------------------------------------------------
// Focused context

#[test]
fn focused_context_renders_changed_root_fields_with_reachable_types_within_budget() {
    let old = Document::read(&fixture("spacex-land-64a7fa9.graphql")).unwrap();
    let new = Document::read(&fixture("spacex-land-0a482d1.graphql")).unwrap();
    let facts = graphql::diff(&old, &new).unwrap();
    let affected = graphql::affected_operations(&new, &facts);
    // Added root fields plus the surviving field reaching the changed Result type.
    assert_eq!(
        affected.into_iter().collect::<Vec<_>>(),
        [
            "Query.historiesResult",
            "Query.launchesPastResult",
            "Query.missionsResult",
            "Query.rocketsResult",
            "Query.shipsResult",
        ]
    );
    let mut unbounded = Vec::new();
    graphql::write_focused_context(&mut unbounded, &new, &facts, None, &mut |_| {}).unwrap();
    let text = String::from_utf8(unbounded.clone()).unwrap();
    assert!(text.contains("### Query.historiesResult"));
    assert!(text.contains("#### Arguments"));
    assert!(text.contains("#### Result"));
    assert!(text.contains("HistoriesResult"), "reachable result type");
    assert!(
        text.contains("totalCount"),
        "transitively reachable Result type"
    );
    assert!(
        !text.contains("### Query.rockets "),
        "unaffected root field"
    );
    assert!(!text.contains("### Query.launches\n"));
    for budget in [400usize, 1200] {
        let mut out = Vec::new();
        let mut notices = vec![];
        graphql::write_focused_context(&mut out, &new, &facts, Some(budget), &mut |n| {
            notices.push(n.to_owned())
        })
        .unwrap();
        assert!(
            notices.iter().any(|n| n.contains("reduced to --detail")),
            "{notices:?}"
        );
        assert!(
            vimanam::markdown::estimate_tokens(&out) <= budget,
            "budget {budget}: {}",
            vimanam::markdown::estimate_tokens(&out)
        );
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("Query.historiesResult")
        );
    }
    assert!(vimanam::markdown::estimate_tokens(&unbounded) > 1200);
}

#[test]
fn focused_context_without_affected_fields_says_so() {
    let mut out = Vec::new();
    let doc = sdl(BASE);
    graphql::write_focused_context(&mut out, &doc, &[], Some(100), &mut |_| {}).unwrap();
    assert!(
        String::from_utf8(out)
            .unwrap()
            .contains("No surviving root fields")
    );
}

#[test]
fn focused_context_reports_budget_overage() {
    let old = Document::read(&fixture("spacex-land-64a7fa9.graphql")).unwrap();
    let new = Document::read(&fixture("spacex-land-0a482d1.graphql")).unwrap();
    let facts = graphql::diff(&old, &new).unwrap();
    let mut notices = vec![];
    let mut out = Vec::new();
    graphql::write_focused_context(&mut out, &new, &facts, Some(5), &mut |n| {
        notices.push(n.to_owned())
    })
    .unwrap();
    assert!(
        notices.iter().any(|n| n.contains("5-token budget")),
        "{notices:?}"
    );
}

#[test]
fn extend_schema_merges_roots_and_rejects_duplicates() {
    // Implicit Query root + `extend schema` adding a mutation root.
    let doc = Document::from_sdl(&[(
        "a.graphql".into(),
        "type Query { a: Int } type M { b: Int }\nextend schema { mutation: M }".into(),
    )])
    .unwrap();
    assert_eq!(doc.roots.get("query").map(String::as_str), Some("Query"));
    assert_eq!(doc.roots.get("mutation").map(String::as_str), Some("M"));

    // Explicit schema definition + multi-file `extend schema`.
    let multi = Document::from_sdl(&[
        (
            "schema.graphql".into(),
            "\"Schema description\" schema { query: Root } type Root { ping: String }".into(),
        ),
        (
            "sub.graphql".into(),
            "extend schema { subscription: Events } type Events { tick: Int }".into(),
        ),
    ])
    .unwrap();
    assert_eq!(multi.roots.get("query").map(String::as_str), Some("Root"));
    assert_eq!(
        multi.roots.get("subscription").map(String::as_str),
        Some("Events")
    );
    assert!(!multi.roots.contains_key("mutation"));

    // Duplicate root operation kind from `extend schema` is rejected.
    let err = Document::from_sdl(&[
        (
            "a.graphql".into(),
            "schema { query: Root } type Root { a: Int } type Other { b: Int }".into(),
        ),
        ("b.graphql".into(), "extend schema { query: Other }".into()),
    ])
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("Duplicate GraphQL query root operation in b.graphql"),
        "{err}"
    );

    // `extend schema` cannot override or duplicate an implicit Query root.
    for (label, text) in [
        (
            "override.graphql",
            "type Query { a: Int } type Other { b: Int } extend schema { query: Other }",
        ),
        (
            "same.graphql",
            "type Query { a: Int } extend schema { query: Query }",
        ),
    ] {
        let err = Document::from_sdl(&[(label.into(), text.into())])
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(&format!(
                "Duplicate GraphQL query root operation in {label}"
            )),
            "{err}"
        );
    }

    // Executable operations are rejected in SDL inputs.
    let exec_err = Document::from_sdl(&[("q.graphql".into(), "query { viewer { id } }".into())])
        .unwrap_err()
        .to_string();
    assert!(exec_err.contains("executable definitions"), "{exec_err}");

    // Modern GraphQL SDL: repeatable directives and @oneOf parse cleanly.
    let modern = sdl(r#"
directive @tag(name: String!) repeatable on FIELD_DEFINITION
input Lookup @oneOf { id: ID, slug: String }
"extend schema" type Query {
  a(x: String = "extend schema", by: Lookup): Int @tag(name: "v1") @tag(name: "public")
}
"#);
    assert!(modern.types.contains_key("Lookup"));
}

#[test]
fn openapi_json_mentioning_schema_key_is_not_introspection() {
    let openapi = br#"{"openapi":"3.0.0","info":{"title":"t","version":"1"},"paths":{},"components":{"schemas":{"__schema":{"type":"object"}}}}"#;
    assert!(!graphql::is_introspection_bytes(openapi));
    assert!(graphql::is_introspection_bytes(
        br#"{"data":{"__schema":{"types":[]}}}"#
    ));
    assert!(graphql::is_introspection_bytes(
        br#"{"__schema":{"types":[]}}"#
    ));
}

#[test]
fn subscription_roots_are_operations() {
    let old = format!("{BASE} type Subscription {{ userChanged(id: ID!): User }}");
    let new = old.replace(
        "userChanged(id: ID!)",
        "userChanged(id: ID!, all: Boolean!)",
    );
    let c = only(&changes(&old, &new), "ARG_ADDED_REQUIRED");
    assert_eq!(coordinate(&c), "Subscription.userChanged(all:)");
    let docs = graphql::documentation(&sdl(&old));
    assert!(
        docs.endpoints
            .iter()
            .any(|e| e.method == "SUBSCRIPTION" && e.path == "Subscription.userChanged")
    );
}

const BACKWARD: &str = "users(last: Int = 10, before: String): UserConnection!";

#[test]
fn backward_only_connection_is_detected() {
    let doc =
        sdl(&format!("{BASE}{CONNECTION}").replace("users(first: Int = 10): [User!]!", BACKWARD));
    let field = doc.types["Query"]
        .fields
        .iter()
        .find(|f| f.name == "users")
        .unwrap();
    let evidence = graphql::pagination_evidence(&doc, field).unwrap();
    assert_eq!(evidence["shape"], "connection");
    assert_eq!(evidence["controls"]["last"]["default"], "10");
    assert!(evidence["controls"].get("first").is_none());
}

#[test]
fn list_to_backward_connection_is_pagination_changed() {
    let old = format!("{BASE}{CONNECTION}");
    let new = old.replace("users(first: Int = 10): [User!]!", BACKWARD);
    let p = only(&changes(&old, &new), "RELAY_CONNECTION_ADOPTED");
    assert_eq!(p.kind, ChangeKind::PaginationChanged);
    assert_eq!(p.severity, Severity::Breaking);
}

#[test]
fn backward_control_changes_are_review() {
    let old = format!("{BASE}{CONNECTION}").replace("users(first: Int = 10): [User!]!", BACKWARD);
    let default = changes(&old, &old.replace("last: Int = 10", "last: Int = 25"));
    assert_eq!(
        only(&default, "RELAY_CONNECTION_CONTROLS_CHANGED").severity,
        Severity::Review
    );
    assert_eq!(
        only(&default, "ARG_DEFAULT_CHANGED").severity,
        Severity::Review
    );
    let retyped = changes(&old, &old.replace("before: String", "before: ID"));
    let p = only(&retyped, "RELAY_CONNECTION_CONTROLS_CHANGED");
    assert_eq!(p.severity, Severity::Review);
    assert_eq!(p.details["after"]["controls"]["before"]["type"], "ID");
}

#[cfg(unix)]
#[test]
fn symlinked_sdl_is_followed_once_and_loops_terminate() {
    use std::os::unix::fs::symlink;
    let t = tempfile::tempdir().unwrap();
    let shared = t.path().join("shared");
    std::fs::create_dir(&shared).unwrap();
    std::fs::write(shared.join("types.graphql"), "type Extra { x: Int }").unwrap();
    let root = t.path().join("schema");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("query.graphql"), "type Query { e: Extra }").unwrap();
    symlink(shared.join("types.graphql"), root.join("link.graphql")).unwrap();
    symlink(&shared, root.join("shared-dir")).unwrap(); // same file again via a dir link
    symlink(&root, root.join("loop")).unwrap(); // cycle back to the root
    let files = graphql::sdl_files(&root).unwrap();
    assert_eq!(
        files,
        [root.join("link.graphql"), root.join("query.graphql")]
    );
    let doc = Document::read(&root).unwrap();
    assert!(doc.types.contains_key("Extra"));
    symlink(
        t.path().join("missing.graphql"),
        root.join("dangling.graphql"),
    )
    .unwrap();
    assert!(
        graphql::sdl_files(&root)
            .unwrap_err()
            .to_string()
            .contains("dangling.graphql")
    );
}

#[test]
fn braceless_or_empty_schema_definitions_are_rejected() {
    for (label, text) in [
        ("braceless.graphql", "schema\ntype Query { a: Int }"),
        (
            "directive_only.graphql",
            "schema @dir\ntype Query { a: Int }",
        ),
        ("empty.graphql", "schema {}\ntype Query { a: Int }"),
        ("empty_ext.graphql", "type Query { a: Int }\nextend schema"),
        (
            "empty_ext_braces.graphql",
            "type Query { a: Int }\nextend schema {}",
        ),
        (
            "empty_ext_dir_braces.graphql",
            "type Query { a: Int }\nextend schema @dir {}",
        ),
    ] {
        let err = Document::from_sdl(&[(label.into(), text.into())])
            .unwrap_err()
            .to_string();
        assert!(err.contains(label), "{label}: {err}");
    }

    // Directive-only `extend schema @dir` is valid per spec and keeps implicit Query.
    let doc = Document::from_sdl(&[(
        "dir_ext.graphql".into(),
        "directive @dir on SCHEMA\ntype Query { a: Int }\nextend schema @dir".into(),
    )])
    .unwrap();
    assert_eq!(doc.roots.get("query").map(String::as_str), Some("Query"));
}

#[test]
fn canonical_literal_rejects_injections_and_allows_trailing_comments() {
    for invalid in ["42 @deprecated", "42) { x } #", "42) { x }", "42, $x: Int"] {
        assert!(
            graphql::canonical_literal(invalid).is_err(),
            "expected error for {invalid:?}"
        );
    }
    assert_eq!(graphql::canonical_literal("42 # comment").unwrap(), "42");
    assert_eq!(
        graphql::canonical_literal("{ b: 2, a: 1 } # trailing").unwrap(),
        "{a: 1, b: 2}"
    );
}

#[test]
fn canonical_literal_rejects_malformed_and_duplicate_object_fields() {
    for invalid in [
        "{ a }",
        "{ a b }",
        "{ broken, b: 1 }",
        "{ a: 1, b }",
        "[{ a }]",
        "{ a: 1, a: 2 }",
        "{ a: [{ b: 1, b: 2 }] }",
    ] {
        assert!(
            graphql::canonical_literal(invalid).is_err(),
            "expected error for {invalid:?}"
        );
    }
    assert_eq!(
        graphql::canonical_literal("{ a: { a: 1 } }").unwrap(),
        "{a: {a: 1}}"
    );
    assert_eq!(graphql::canonical_literal("{}").unwrap(), "{}");
    assert_eq!(graphql::canonical_literal("[]").unwrap(), "[]");
}

#[test]
fn sdl_rejects_malformed_arguments_object_fields_duplicates_and_incomplete_roots() {
    for (label, text, expected_line) in [
        (
            "broken_default_obj.graphql",
            "input In { broken: Int ok: Int }\ntype Query { f(x: In = { broken, ok: 1 }): Int }",
            "line 2",
        ),
        (
            "missing_colon_deprecated.graphql",
            "type Query {\n  f: Int @deprecated(reason)\n}",
            "line 2",
        ),
        (
            "missing_colon_directive_arg.graphql",
            "type Query @foo(bar) { f: Int }",
            "line 1",
        ),
        (
            "duplicate_default_obj_key.graphql",
            "input In { a: Int }\ntype Query { f(x: In = { a: 1, a: 2 }): Int }",
            "line 2",
        ),
        (
            "duplicate_directive_obj_key.graphql",
            "type Query {\n  f: Int @foo(arg: { a: 1, a: 2 })\n}",
            "line 2",
        ),
        (
            "duplicate_directive_arg.graphql",
            "type Query { f: Int @foo(a: 1, a: 2) }",
            "line 1",
        ),
        (
            "missing_root_type.graphql",
            "schema {\n  query:\n}\ntype Query { f: Int }",
            "line 2",
        ),
        (
            "missing_ext_root_type.graphql",
            "type Query { f: Int }\nextend schema { mutation: }",
            "line 2",
        ),
        (
            "directive_def_broken_default.graphql",
            "input In { broken: Int ok: Int }\ndirective @foo(x: In = { broken, ok: 1 }) on FIELD_DEFINITION\ntype Query { f: Int }",
            "line 2",
        ),
    ] {
        let err = Document::from_sdl(&[(label.into(), text.into())])
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(label) && err.contains(expected_line),
            "{label}: {err}"
        );
    }

    // Valid nested input objects reusing the same key name at different levels remain accepted.
    let ok = sdl(
        "input Inner { a: Int }\ninput Outer { a: Inner }\ntype Query { f(x: Outer = { a: { a: 1 } }): Int }",
    );
    assert_eq!(
        ok.types["Query"].fields[0].args[0].default.as_deref(),
        Some("{a: {a: 1}}")
    );
}

/// #163: a member repeated inside one SDL definition with a different type,
/// arguments, default or deprecation is rejected.
#[test]
fn conflicting_duplicate_members_within_one_definition_are_rejected() {
    let cases = [
        (
            "type Query { x: Int x: String }",
            "Duplicate GraphQL field Query.x in a.graphql with a conflicting definition",
        ),
        (
            "type Query { x: Int } interface Node { id: ID id: ID! }",
            "Duplicate GraphQL field Node.id in a.graphql",
        ),
        (
            "type Query { x(a: Int): Int x(a: Int, b: Int): Int }",
            "Duplicate GraphQL field Query.x in a.graphql",
        ),
        (
            "type Query { x(a: Int, a: String): Int }",
            "Duplicate GraphQL argument Query.x.a in a.graphql",
        ),
        (
            "type Query { x(f: F): Int } input F { a: Int a: Int = 1 }",
            "Duplicate GraphQL input field F.a in a.graphql",
        ),
        (
            "type Query { x: E } enum E { A B A @deprecated }",
            "Duplicate GraphQL enum value E.A in a.graphql",
        ),
        (
            "type Query { x: Int } extend type Query { y(a: Int, a: Float): Int }",
            "Duplicate GraphQL argument Query.y.a in a.graphql",
        ),
        (
            "type Query { x: Int } interface I { y: Int } extend interface I { z(a: Int, a: ID): Int }",
            "Duplicate GraphQL argument I.z.a in a.graphql",
        ),
    ];
    for (text, expected) in cases {
        let message = Document::from_sdl(&[("a.graphql".into(), text.into())])
            .unwrap_err()
            .to_string();
        assert!(message.contains(expected), "{text}: {message}");
    }
    // Same name in different scopes is fine.
    sdl("type Query { x(a: Int): Int y(a: Int): Int } input F { x: Int } enum E { x }");
}

/// #163: an identical repeat (published GitHub SDL repeats a field verbatim)
/// is dropped with one warning naming the type and member; the first
/// occurrence, including its description, is kept.
#[test]
fn identical_duplicate_members_are_dropped_with_a_warning() {
    let text = r#"
        type Query { x(a: Int = 1, a: Int = 1): Int "first" n: Node "second" n: Node u: U e: E }
        interface Node { id: ID }
        interface Other { id: ID }
        type A implements Node & Other & Node { id: ID }
        union U = A | A
        enum E { X Y X }
        input F { a: Int a: Int }
        extend type Query { f(i: F, i: F): Int }
        extend interface Other { z(b: ID, b: ID): Int }
    "#;
    let mut warnings = vec![];
    let doc =
        Document::from_sdl_reporting(&[("a.graphql".into(), text.into())], &mut warnings).unwrap();
    let mut expected = [
        "argument Query.x.a",
        "field Query.n",
        "interface A.Node",
        "union member U.A",
        "enum value E.X",
        "input field F.a",
        "argument Query.f.i",
        "argument Other.z.b",
    ]
    .map(|m| {
        format!("vimanam: ignoring identical duplicate GraphQL {m} in a.graphql (2 identical definitions)")
    });
    expected.sort();
    warnings.sort();
    assert_eq!(warnings, expected);

    let query = &doc.types["Query"];
    let names: Vec<_> = query.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["x", "n", "u", "e", "f"]);
    assert_eq!(query.fields[0].args.len(), 1);
    assert_eq!(query.fields[1].description.as_deref(), Some("first"));
    assert_eq!(doc.types["A"].interfaces, ["Node", "Other"]);
    assert_eq!(doc.types["U"].members, ["A"]);
    assert_eq!(doc.types["E"].values.len(), 2);
    assert_eq!(doc.types["F"].input_fields.len(), 1);
    // The non-reporting constructor accepts the same schema.
    sdl(text);
}

/// #163: introspection input follows the same duplicate-member rule as SDL.
#[test]
fn introspection_duplicate_members_follow_the_sdl_rule() {
    let field = |ty: &str| {
        json!({"name": "x", "description": null, "args": [], "isDeprecated": false,
               "deprecationReason": null,
               "type": {"kind": "SCALAR", "name": ty, "ofType": null}})
    };
    let schema = |second: Value| {
        serde_json::to_vec(&json!({"__schema": {
            "queryType": {"name": "Query"}, "mutationType": null, "subscriptionType": null,
            "types": [{"kind": "OBJECT", "name": "Query", "description": null,
                       "fields": [field("Int"), second], "inputFields": null,
                       "interfaces": [], "enumValues": null, "possibleTypes": null}]
        }}))
        .unwrap()
    };
    let mut warnings = vec![];
    let doc = Document::from_introspection_reporting(&schema(field("Int")), &mut warnings).unwrap();
    assert_eq!(doc.types["Query"].fields.len(), 1);
    assert_eq!(
        warnings,
        [
            "vimanam: ignoring identical duplicate GraphQL field Query.x in introspection result (2 identical definitions)"
        ]
    );
    let err = Document::from_introspection(&schema(field("String")))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains(
            "Duplicate GraphQL field Query.x in introspection result with a conflicting definition"
        ),
        "{err}"
    );
}

/// #163: three copies give one warning with a count; arguments match by name
/// (a reordered argument list is identical); an extension block's own
/// repeats follow the single-definition rule before merging.
#[test]
fn duplicate_members_count_reorder_and_extension_blocks() {
    let parse = |text: &str| {
        let mut warnings = vec![];
        Document::from_sdl_reporting(&[("a.graphql".into(), text.into())], &mut warnings)
            .map(|doc| (doc, warnings))
    };

    let (doc, warnings) = parse("type Query { a: Int a: Int a: Int }").unwrap();
    assert_eq!(doc.types["Query"].fields.len(), 1);
    assert_eq!(
        warnings,
        [
            "vimanam: ignoring identical duplicate GraphQL field Query.a in a.graphql (3 identical definitions)"
        ]
    );

    let (doc, warnings) =
        parse("type Query { x(p: Int, q: Int): Int x(q: Int, p: Int): Int }").unwrap();
    let args: Vec<_> = doc.types["Query"].fields[0]
        .args
        .iter()
        .map(|a| a.name.as_str())
        .collect();
    assert_eq!(args, ["p", "q"], "first copy's order is kept");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let err = parse("type Query { x(p: Int, q: Int): Int x(q: Int, p: ID): Int }")
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("Duplicate GraphQL field Query.x in a.graphql with a conflicting definition"),
        "{err}"
    );

    let (doc, warnings) = parse(
        "type Query { a: Int } extend type Query { b: Int b: Int } enum E { A } extend enum E { B B } input F { a: Int } extend input F { b: Int b: Int }",
    )
    .unwrap();
    assert_eq!(doc.types["Query"].fields.len(), 2);
    assert_eq!(doc.types["E"].values.len(), 2);
    assert_eq!(doc.types["F"].input_fields.len(), 2);
    let mut warnings = warnings;
    warnings.sort();
    assert_eq!(
        warnings,
        [
            "vimanam: ignoring identical duplicate GraphQL enum value E.B in a.graphql (2 identical definitions)",
            "vimanam: ignoring identical duplicate GraphQL field Query.b in a.graphql (2 identical definitions)",
            "vimanam: ignoring identical duplicate GraphQL input field F.b in a.graphql (2 identical definitions)",
        ]
    );
    let conflict = parse("type Query { a: Int } extend type Query { b: Int b: ID }")
        .unwrap_err()
        .to_string();
    assert!(
        conflict
            .contains("Duplicate GraphQL field Query.b in a.graphql with a conflicting definition"),
        "{conflict}"
    );
    // A member already on the type is still an error, even if identical.
    let merged = parse("type Query { a: Int } extend type Query { a: Int }")
        .unwrap_err()
        .to_string();
    assert!(
        merged.contains("Duplicate GraphQL field Query.a from extension in a.graphql"),
        "{merged}"
    );
}

#[test]
fn issue_201_directive_removal_and_required_argument_are_breaking() {
    let old = r#"
directive @defer(label: String) on FRAGMENT_SPREAD | INLINE_FRAGMENT
directive @tag(name: String!) on FIELD_DEFINITION
type Query { a: String }
"#;
    let new = r#"
directive @tag(name: String!, extra: Int!) on FIELD_DEFINITION
type Query { a: String }
"#;
    let facts = changes(old, new);
    assert_eq!(facts.len(), 2, "{facts:?}");

    let removed = only(&facts, "DIRECTIVE_REMOVED");
    assert_eq!(coordinate(&removed), "@defer");
    assert_eq!(removed.kind, ChangeKind::TypeRemoved);
    assert_eq!(removed.severity, Severity::Breaking);
    assert_eq!(removed.details, json!({"kind": "directive"}));

    let added_arg = only(&facts, "ARG_ADDED_REQUIRED");
    assert_eq!(coordinate(&added_arg), "@tag(extra:)");
    assert_eq!(added_arg.kind, ChangeKind::ArgumentAdded);
    assert_eq!(added_arg.severity, Severity::Breaking);
}

#[test]
fn directive_diff_rules_cover_all_breaking_non_breaking_and_review_cases() {
    // Directive added (non-breaking), repeatable added/removed, locations added/removed.
    let old = r#"
directive @trace(
  id: ID!
  level: String = "info"
  removedArg: Boolean
  widened: Int!
  narrowed: String
  defaulted: String
  retyped: Int
  deprecatedArg: String
) repeatable on FIELD | FRAGMENT_SPREAD | INLINE_FRAGMENT
directive @cache on FIELD_DEFINITION
type Query { a: String }
"#;
    let new = r#"
directive @trace(
  id: ID!
  level: String = "debug"
  widened: Int
  narrowed: String!
  defaulted: String! = "ok"
  retyped: String
  deprecatedArg: String @deprecated(reason: "use level")
  optArg: Int
  optDefault: Int! = 1
  reqArg: ID!
) on FIELD | INLINE_FRAGMENT | QUERY
directive @cache repeatable on FIELD_DEFINITION | OBJECT
directive @added(flag: Boolean) on FIELD
type Query { a: String }
"#;
    let facts = changes(old, new);

    let added_dir = only(&facts, "DIRECTIVE_ADDED");
    assert_eq!(coordinate(&added_dir), "@added");
    assert_eq!(added_dir.kind, ChangeKind::TypeAdded);
    assert_eq!(added_dir.severity, Severity::NonBreaking);

    let rep_removed = only(&facts, "DIRECTIVE_REPEATABLE_REMOVED");
    assert_eq!(coordinate(&rep_removed), "@trace");
    assert_eq!(rep_removed.kind, ChangeKind::ConstraintChanged);
    assert_eq!(rep_removed.severity, Severity::Breaking);
    assert_eq!(
        rep_removed.details,
        json!({"attribute": "repeatable", "before": true, "after": false})
    );

    let rep_added = only(&facts, "DIRECTIVE_REPEATABLE_ADDED");
    assert_eq!(coordinate(&rep_added), "@cache");
    assert_eq!(rep_added.kind, ChangeKind::ConstraintChanged);
    assert_eq!(rep_added.severity, Severity::NonBreaking);
    assert_eq!(
        rep_added.details,
        json!({"attribute": "repeatable", "before": false, "after": true})
    );

    let loc_removed = only(&facts, "DIRECTIVE_LOCATION_REMOVED");
    assert_eq!(coordinate(&loc_removed), "@trace");
    assert_eq!(loc_removed.kind, ChangeKind::ConstraintChanged);
    assert_eq!(loc_removed.severity, Severity::Breaking);
    assert_eq!(
        loc_removed.details,
        json!({"location": "FRAGMENT_SPREAD", "before": true, "after": false})
    );

    let loc_added: Vec<_> = facts
        .iter()
        .filter(|f| f.native_kind == "DIRECTIVE_LOCATION_ADDED")
        .collect();
    assert_eq!(loc_added.len(), 2, "{loc_added:?}");
    assert!(
        loc_added
            .iter()
            .all(|f| f.severity == Severity::NonBreaking)
    );
    assert!(
        loc_added
            .iter()
            .any(|f| coordinate(f) == "@trace" && f.details["location"] == "QUERY")
    );
    assert!(
        loc_added
            .iter()
            .any(|f| coordinate(f) == "@cache" && f.details["location"] == "OBJECT")
    );

    assert_eq!(only(&facts, "ARG_REMOVED").severity, Severity::Breaking);
    assert_eq!(
        coordinate(&only(&facts, "ARG_REMOVED")),
        "@trace(removedArg:)"
    );

    assert_eq!(
        only(&facts, "ARG_ADDED_REQUIRED").severity,
        Severity::Breaking
    );
    assert_eq!(
        coordinate(&only(&facts, "ARG_ADDED_REQUIRED")),
        "@trace(reqArg:)"
    );

    let opt_added: Vec<_> = facts
        .iter()
        .filter(|f| f.native_kind == "ARG_ADDED_OPTIONAL")
        .collect();
    assert_eq!(opt_added.len(), 2, "{opt_added:?}");
    assert!(
        opt_added
            .iter()
            .all(|f| f.severity == Severity::NonBreaking)
    );

    assert_eq!(
        only(&facts, "ARG_MADE_NON_NULL").severity,
        Severity::Breaking
    );
    assert_eq!(
        coordinate(&only(&facts, "ARG_MADE_NON_NULL")),
        "@trace(narrowed:)"
    );

    assert_eq!(
        only(&facts, "ARG_MADE_NON_NULL_WITH_DEFAULT").severity,
        Severity::NonBreaking
    );
    assert_eq!(
        coordinate(&only(&facts, "ARG_MADE_NON_NULL_WITH_DEFAULT")),
        "@trace(defaulted:)"
    );

    assert_eq!(
        only(&facts, "ARG_MADE_NULLABLE").severity,
        Severity::NonBreaking
    );
    assert_eq!(
        coordinate(&only(&facts, "ARG_MADE_NULLABLE")),
        "@trace(widened:)"
    );

    assert_eq!(
        only(&facts, "ARG_TYPE_CHANGED").severity,
        Severity::Breaking
    );
    assert_eq!(
        coordinate(&only(&facts, "ARG_TYPE_CHANGED")),
        "@trace(retyped:)"
    );

    let defaults: Vec<_> = facts
        .iter()
        .filter(|f| f.native_kind == "ARG_DEFAULT_CHANGED")
        .collect();
    assert!(defaults.iter().all(|f| f.severity == Severity::Review));
    assert!(defaults.iter().any(|f| coordinate(f) == "@trace(level:)"));

    let dep = only(&facts, "DEPRECATION_ADDED");
    assert_eq!(coordinate(&dep), "@trace(deprecatedArg:)");
    assert_eq!(dep.severity, Severity::NonBreaking);
}

#[test]
fn directive_sdl_introspection_builtins_and_order_invariance() {
    // Re-declaring built-in directives in SDL must be ignored like built-in scalars,
    // and reordering locations/arguments or editing descriptions must yield zero diff.
    let sdl_a = sdl(r#"
directive @skip(if: Boolean!) on FIELD | FRAGMENT_SPREAD | INLINE_FRAGMENT
directive @include(if: Boolean!) on FIELD | FRAGMENT_SPREAD | INLINE_FRAGMENT
directive @deprecated(reason: String = "No longer supported") on FIELD_DEFINITION | ENUM_VALUE
directive @specifiedBy(url: String!) on SCALAR
directive @oneOf on INPUT_OBJECT

"Old directive doc"
directive @policy(
  "Old arg doc"
  role: Role! = ADMIN
  scope: String
) repeatable on OBJECT | FIELD_DEFINITION

enum Role { ADMIN MEMBER }
type Query { ok: Boolean }
"#);
    let sdl_b = sdl(r#"
"New directive doc"
directive @policy(
  "New arg doc"
  scope: String
  role: Role! = ADMIN
) repeatable on FIELD_DEFINITION | OBJECT

enum Role { ADMIN MEMBER }
type Query { ok: Boolean }
"#);
    assert_eq!(sdl_a.directives.len(), 1);
    assert!(sdl_a.directives.contains_key("policy"));
    assert!(graphql::diff(&sdl_a, &sdl_b).unwrap().is_empty());

    // Introspection JSON with built-ins + custom directive compares equal to SDL.
    let intro = json!({
        "__schema": {
            "queryType": { "name": "Query" },
            "types": [
                {
                    "kind": "OBJECT",
                    "name": "Query",
                    "fields": [{
                        "name": "ok",
                        "args": [],
                        "type": { "kind": "SCALAR", "name": "Boolean", "ofType": null }
                    }]
                },
                {
                    "kind": "ENUM",
                    "name": "Role",
                    "enumValues": [
                        { "name": "ADMIN" },
                        { "name": "MEMBER" }
                    ]
                }
            ],
            "directives": [
                { "name": "skip", "locations": ["FIELD"], "args": [] },
                { "name": "include", "locations": ["FIELD"], "args": [] },
                { "name": "deprecated", "locations": ["FIELD_DEFINITION"], "args": [] },
                { "name": "specifiedBy", "locations": ["SCALAR"], "args": [] },
                { "name": "oneOf", "locations": ["INPUT_OBJECT"], "args": [] },
                {
                    "name": "policy",
                    "description": "Introspection doc",
                    "isRepeatable": true,
                    "locations": ["FIELD_DEFINITION", "OBJECT"],
                    "args": [
                        {
                            "name": "role",
                            "type": { "kind": "NON_NULL", "ofType": { "kind": "ENUM", "name": "Role", "ofType": null } },
                            "defaultValue": "ADMIN"
                        },
                        {
                            "name": "scope",
                            "type": { "kind": "SCALAR", "name": "String", "ofType": null },
                            "defaultValue": null
                        }
                    ]
                }
            ]
        }
    });
    let from_intro = Document::from_introspection(&serde_json::to_vec(&intro).unwrap()).unwrap();
    assert!(graphql::diff(&sdl_a, &from_intro).unwrap().is_empty());
    assert_eq!(
        graphql::adapt(&sdl_a)
            .entities
            .iter()
            .map(|e| &e.id)
            .collect::<Vec<_>>(),
        graphql::adapt(&from_intro)
            .entities
            .iter()
            .map(|e| &e.id)
            .collect::<Vec<_>>()
    );
    let mut matching_intro = intro.clone();
    matching_intro["__schema"]["directives"][5]["description"] = json!("Old directive doc");
    matching_intro["__schema"]["directives"][5]["args"][0]["description"] = json!("Old arg doc");
    let from_matching_intro =
        Document::from_introspection(&serde_json::to_vec(&matching_intro).unwrap()).unwrap();
    assert_eq!(graphql::adapt(&sdl_a), graphql::adapt(&from_matching_intro));

    // Verify argument entity references the named enum type.
    let surface = graphql::adapt(&sdl_a);
    let role_arg = surface
        .entities
        .iter()
        .find(|e| e.name == "@policy(role:)")
        .unwrap();
    let role_type = surface.entities.iter().find(|e| e.name == "Role").unwrap();
    assert_eq!(role_arg.references, vec![role_type.id.clone()]);

    // Older introspection without `isRepeatable` defaults repeatable to false.
    let intro_no_rep = json!({
        "__schema": {
            "queryType": { "name": "Query" },
            "types": [{
                "kind": "OBJECT",
                "name": "Query",
                "fields": [{ "name": "ok", "args": [], "type": { "kind": "SCALAR", "name": "Boolean", "ofType": null } }]
            }],
            "directives": [{
                "name": "legacy",
                "locations": ["FIELD"],
                "args": []
            }]
        }
    });
    let legacy_doc =
        Document::from_introspection(&serde_json::to_vec(&intro_no_rep).unwrap()).unwrap();
    assert!(!legacy_doc.directives["legacy"].repeatable);
}

#[test]
fn directive_validation_duplicates_and_focused_context() {
    // Duplicate directive definitions fail naming the files.
    let dup = Document::from_sdl(&[
        (
            "a.graphql".into(),
            "directive @x on FIELD\ntype Query { a: Int }".into(),
        ),
        ("b.graphql".into(), "directive @x on OBJECT".into()),
    ])
    .unwrap_err()
    .to_string();
    assert!(
        dup.contains("Duplicate GraphQL directive @x in b.graphql and a.graphql"),
        "{dup}"
    );

    // Unknown argument type on a directive fails validation.
    let unknown = Document::from_sdl(&[(
        "a.graphql".into(),
        "directive @x(arg: MissingInput!) on FIELD\ntype Query { a: Int }".into(),
    )])
    .unwrap_err()
    .to_string();
    assert!(
        unknown.contains("Unknown GraphQL type MissingInput referenced by @x(arg:)"),
        "{unknown}"
    );

    // Identical duplicate argument and location warn and keep first; conflicting arg fails.
    let mut warnings = vec![];
    let doc = Document::from_sdl_reporting(
        &[(
            "a.graphql".into(),
            "directive @x(a: Int, a: Int) on FIELD | FIELD\ntype Query { q: Int }".into(),
        )],
        &mut warnings,
    )
    .unwrap();
    assert_eq!(doc.directives["x"].args.len(), 1);
    assert_eq!(doc.directives["x"].locations, ["FIELD"]);
    assert_eq!(warnings.len(), 2, "{warnings:?}");

    let conflict = Document::from_sdl(&[(
        "a.graphql".into(),
        "directive @x(a: Int, a: String) on FIELD\ntype Query { q: Int }".into(),
    )])
    .unwrap_err()
    .to_string();
    assert!(
        conflict
            .contains("Duplicate GraphQL argument @x.a in a.graphql with a conflicting definition"),
        "{conflict}"
    );

    // Directive-only changes do not fabricate affected root fields in --context.
    let old = sdl("directive @defer(label: String) on FRAGMENT_SPREAD\ntype Query { a: String }");
    let new = sdl("type Query { a: String }");
    let facts = graphql::diff(&old, &new).unwrap();
    assert!(graphql::affected_operations(&new, &facts).is_empty());
    let mut out = Vec::new();
    graphql::write_focused_context(&mut out, &new, &facts, None, &mut |_| {}).unwrap();
    assert!(
        String::from_utf8(out)
            .unwrap()
            .contains("No surviving root fields are affected by these changes.")
    );

    // All 19 standard GraphQL executable and type-system directive locations parse cleanly.
    let all_locs = sdl(r#"
directive @everywhere on
  QUERY | MUTATION | SUBSCRIPTION | FIELD | FRAGMENT_DEFINITION | FRAGMENT_SPREAD |
  INLINE_FRAGMENT | VARIABLE_DEFINITION | SCHEMA | SCALAR | OBJECT | FIELD_DEFINITION |
  ARGUMENT_DEFINITION | INTERFACE | UNION | ENUM | ENUM_VALUE | INPUT_OBJECT |
  INPUT_FIELD_DEFINITION
type Query { ok: Boolean }
"#);
    assert_eq!(all_locs.directives["everywhere"].locations.len(), 19);

    // Leading pipe is valid GraphQL SDL; malformed directives and empty parens fail.
    let leading_pipe = sdl("directive @pipe on | FIELD | OBJECT\ntype Query { ok: Boolean }");
    assert_eq!(
        leading_pipe.directives["pipe"].locations,
        ["FIELD", "OBJECT"]
    );
    for bad in [
        "directive @x() on FIELD\ntype Query { ok: Boolean }",
        "directive @x\ntype Query { ok: Boolean }",
        "directive @x on BOGUS\ntype Query { ok: Boolean }",
    ] {
        assert!(
            Document::from_sdl(&[("bad.graphql".into(), bad.into())]).is_err(),
            "expected error for: {bad}"
        );
    }

    // List/non-null wrapped unknown type on a directive argument fails validation.
    let wrapped_unknown = Document::from_sdl(&[(
        "a.graphql".into(),
        "directive @x(arg: [MissingInput!]) on FIELD\ntype Query { a: Int }".into(),
    )])
    .unwrap_err()
    .to_string();
    assert!(
        wrapped_unknown.contains("Unknown GraphQL type MissingInput referenced by @x(arg:)"),
        "{wrapped_unknown}"
    );

    // Duplicate directive within a single SDL file fails.
    let single_file_dup = Document::from_sdl(&[(
        "a.graphql".into(),
        "directive @x on FIELD\ndirective @x on OBJECT\ntype Query { a: Int }".into(),
    )])
    .unwrap_err()
    .to_string();
    assert!(
        single_file_dup.contains("Duplicate GraphQL directive @x in a.graphql and a.graphql"),
        "{single_file_dup}"
    );
}

#[test]
fn introspection_directive_validation_rejects_malformed_and_incomplete_metadata() {
    let base_types = json!([{
        "kind": "OBJECT",
        "name": "Query",
        "fields": [{
            "name": "ok",
            "args": [],
            "type": { "kind": "SCALAR", "name": "Boolean", "ofType": null }
        }]
    }]);
    let parse_schema = |directives_val: Value| {
        let payload = json!({
            "__schema": {
                "queryType": { "name": "Query" },
                "types": base_types,
                "directives": directives_val,
            }
        });
        Document::from_introspection(&serde_json::to_vec(&payload).unwrap())
    };

    // Null directives, null/missing args, and null isRepeatable are accepted.
    assert!(parse_schema(Value::Null).unwrap().directives.is_empty());
    let ok = parse_schema(json!([{
        "name": "tag",
        "locations": ["FIELD_DEFINITION"],
        "args": null,
        "isRepeatable": null
    }]))
    .unwrap();
    assert!(ok.directives.contains_key("tag"));
    assert!(!ok.directives["tag"].repeatable);

    // Malformed / incomplete introspection directives must fail rather than
    // silently coercing to empty slices and fabricating breaking diffs.
    let cases: &[(&str, Value, &str)] = &[
        (
            "non-array directives",
            json!({}),
            "__schema.directives must be an array",
        ),
        (
            "missing locations",
            json!([{"name": "tag", "args": []}]),
            "locations on directive @tag must be an array",
        ),
        (
            "empty locations",
            json!([{"name": "tag", "locations": [], "args": []}]),
            "must declare at least one location",
        ),
        (
            "non-array locations",
            json!([{"name": "tag", "locations": "FIELD_DEFINITION", "args": []}]),
            "locations on directive @tag must be an array",
        ),
        (
            "unknown location",
            json!([{"name": "tag", "locations": ["BOGUS"], "args": []}]),
            "Unknown GraphQL directive location",
        ),
        (
            "lowercase location",
            json!([{"name": "tag", "locations": ["field"], "args": []}]),
            "Unknown GraphQL directive location",
        ),
        (
            "non-array args",
            json!([{"name": "tag", "locations": ["FIELD"], "args": {}}]),
            "args on directive @tag must be an array",
        ),
        (
            "non-bool isRepeatable",
            json!([{"name": "tag", "locations": ["FIELD"], "args": [], "isRepeatable": "true"}]),
            "isRepeatable on directive @tag must be a boolean",
        ),
        (
            "empty directive name",
            json!([{"name": "", "locations": ["FIELD"], "args": []}]),
            "Invalid GraphQL directive name",
        ),
        (
            "at-prefixed directive name",
            json!([{"name": "@tag", "locations": ["FIELD"], "args": []}]),
            "Invalid GraphQL directive name",
        ),
        (
            "punctuation in directive name",
            json!([{"name": "a(b)", "locations": ["FIELD"], "args": []}]),
            "Invalid GraphQL directive name",
        ),
        (
            "duplicate directive",
            json!([
                {"name": "tag", "locations": ["FIELD"], "args": []},
                {"name": "tag", "locations": ["OBJECT"], "args": []}
            ]),
            "Duplicate GraphQL directive @tag in introspection result",
        ),
    ];
    for (label, val, expected_substr) in cases {
        let err = parse_schema(val.clone())
            .expect_err(&format!("case {label} should fail"))
            .to_string();
        assert!(
            err.contains(expected_substr),
            "case {label}: expected {expected_substr:?} in {err:?}"
        );
    }
}

#[test]
fn v2_surface_descriptions_match_between_sdl_and_introspection_and_stay_out_of_change_details() {
    let sdl_text = r#"
"""Root query operations."""
type Query {
  "Fetch a user by ID."
  user("Target user ID." id: ID!, includeArchived: Boolean = false): User
}

"Custom auth directive."
directive @auth("Required role." role: Role!) on FIELD_DEFINITION

"Custom timestamp scalar."
scalar Timestamp

"Identifiable entity."
interface Node {
  "Global ID."
  id: ID!
}

"Account record."
type User implements Node {
  "Global ID."
  id: ID!
  bio: String
}

"User filter input."
input UserFilter {
  "Substring match."
  query: String
}

"Access role."
enum Role {
  "Administrator."
  ADMIN
  GUEST
}

"Search result."
union SearchHit = User
"#;
    let intro = json!({
        "__schema": {
            "description": "Schema-level doc ignored on entities",
            "queryType": { "name": "Query" },
            "mutationType": null,
            "subscriptionType": null,
            "types": [
                {
                    "kind": "OBJECT",
                    "name": "Query",
                    "description": "Root query operations.",
                    "fields": [{
                        "name": "user",
                        "description": "Fetch a user by ID.",
                        "args": [
                            {
                                "name": "id",
                                "description": "Target user ID.",
                                "type": { "kind": "NON_NULL", "ofType": { "kind": "SCALAR", "name": "ID", "ofType": null } },
                                "defaultValue": null
                            },
                            {
                                "name": "includeArchived",
                                "description": null,
                                "type": { "kind": "SCALAR", "name": "Boolean", "ofType": null },
                                "defaultValue": "false"
                            }
                        ],
                        "type": { "kind": "OBJECT", "name": "User", "ofType": null },
                        "isDeprecated": false,
                        "deprecationReason": null
                    }],
                    "interfaces": []
                },
                {
                    "kind": "SCALAR",
                    "name": "Timestamp",
                    "description": "Custom timestamp scalar."
                },
                {
                    "kind": "INTERFACE",
                    "name": "Node",
                    "description": "Identifiable entity.",
                    "fields": [{
                        "name": "id",
                        "description": "Global ID.",
                        "args": [],
                        "type": { "kind": "NON_NULL", "ofType": { "kind": "SCALAR", "name": "ID", "ofType": null } },
                        "isDeprecated": false,
                        "deprecationReason": null
                    }],
                    "interfaces": []
                },
                {
                    "kind": "OBJECT",
                    "name": "User",
                    "description": "Account record.",
                    "fields": [
                        {
                            "name": "id",
                            "description": "Global ID.",
                            "args": [],
                            "type": { "kind": "NON_NULL", "ofType": { "kind": "SCALAR", "name": "ID", "ofType": null } },
                            "isDeprecated": false,
                            "deprecationReason": null
                        },
                        {
                            "name": "bio",
                            "description": null,
                            "args": [],
                            "type": { "kind": "SCALAR", "name": "String", "ofType": null },
                            "isDeprecated": false,
                            "deprecationReason": null
                        }
                    ],
                    "interfaces": [{ "name": "Node" }]
                },
                {
                    "kind": "INPUT_OBJECT",
                    "name": "UserFilter",
                    "description": "User filter input.",
                    "inputFields": [{
                        "name": "query",
                        "description": "Substring match.",
                        "type": { "kind": "SCALAR", "name": "String", "ofType": null },
                        "defaultValue": null
                    }]
                },
                {
                    "kind": "ENUM",
                    "name": "Role",
                    "description": "Access role.",
                    "enumValues": [
                        { "name": "ADMIN", "description": "Administrator.", "isDeprecated": false, "deprecationReason": null },
                        { "name": "GUEST", "description": null, "isDeprecated": false, "deprecationReason": null }
                    ]
                },
                {
                    "kind": "UNION",
                    "name": "SearchHit",
                    "description": "Search result.",
                    "possibleTypes": [{ "name": "User" }]
                }
            ],
            "directives": [{
                "name": "auth",
                "description": "Custom auth directive.",
                "isRepeatable": false,
                "locations": ["FIELD_DEFINITION"],
                "args": [{
                    "name": "role",
                    "description": "Required role.",
                    "type": { "kind": "NON_NULL", "ofType": { "kind": "ENUM", "name": "Role", "ofType": null } },
                    "defaultValue": null
                }]
            }]
        }
    });

    let from_sdl = sdl(sdl_text);
    let from_intro = Document::from_introspection(&serde_json::to_vec(&intro).unwrap()).unwrap();
    let surface_sdl = graphql::adapt(&from_sdl);
    let surface_intro = graphql::adapt(&from_intro);
    assert_eq!(surface_sdl, surface_intro);

    let find = |kind: vimanam::contract::EntityKind, name: &str| -> Value {
        surface_sdl
            .entities
            .iter()
            .find(|e| e.kind == kind && e.name == name)
            .unwrap_or_else(|| panic!("missing {kind:?} {name}"))
            .attributes["description"]
            .clone()
    };
    use vimanam::contract::EntityKind as K;
    assert_eq!(find(K::Service, "Query"), json!("Root query operations."));
    assert_eq!(find(K::Type, "Query"), json!("Root query operations."));
    assert_eq!(
        find(K::Operation, "Query.user"),
        json!("Fetch a user by ID.")
    );
    assert_eq!(
        find(K::Argument, "Query.user(id:)"),
        json!("Target user ID.")
    );
    assert_eq!(
        find(K::Argument, "Query.user(includeArchived:)"),
        Value::Null
    );
    assert_eq!(
        find(K::Type, "Timestamp"),
        json!("Custom timestamp scalar.")
    );
    assert_eq!(find(K::Type, "Node"), json!("Identifiable entity."));
    assert_eq!(find(K::Field, "Node.id"), json!("Global ID."));
    assert_eq!(find(K::Type, "User"), json!("Account record."));
    assert_eq!(find(K::Field, "User.bio"), Value::Null);
    assert_eq!(find(K::Type, "UserFilter"), json!("User filter input."));
    assert_eq!(
        find(K::Field, "UserFilter.query"),
        json!("Substring match.")
    );
    assert_eq!(find(K::Type, "Role"), json!("Access role."));
    assert_eq!(find(K::Value, "Role.ADMIN"), json!("Administrator."));
    assert_eq!(find(K::Value, "Role.GUEST"), Value::Null);
    assert_eq!(find(K::Type, "SearchHit"), json!("Search result."));
    assert_eq!(find(K::Type, "@auth"), json!("Custom auth directive."));
    assert_eq!(find(K::Argument, "@auth(role:)"), json!("Required role."));

    // Added/removed fields, arguments, and input fields must NEVER leak `description` into `Change.details`.
    let minimal = sdl("type Query { ok: Boolean }\ninput UserFilter { x: Int }");
    for facts in [
        graphql::diff(&minimal, &from_sdl).unwrap(),
        graphql::diff(&from_sdl, &minimal).unwrap(),
    ] {
        assert!(!facts.is_empty());
        for fact in &facts {
            for side in ["before", "after"] {
                if let Some(obj) = fact.details.get(side).and_then(Value::as_object) {
                    assert!(
                        !obj.contains_key("description"),
                        "description leaked into Change.details[{side}] on {fact:#?}"
                    );
                }
            }
        }
    }
}
