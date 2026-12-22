//! `--exclude-extension`: excluded operations take the schemas and services
//! only they use with them (#270), in `diff`, `surface` and every conversion
//! mode (#240).

use crate::common::{vimanam, write_spec};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

const EXCLUDE: [&str; 2] = ["--exclude-extension", "x-internal=true"];

fn run(args: &[&str]) -> (i32, String, String) {
    let output = vimanam().args(args).output().unwrap();
    (
        output.status.code().unwrap(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn ok_body(schema: &str) -> Value {
    json!({"200": {"description": "ok", "content": {"application/json": {
        "schema": {"$ref": format!("#/components/schemas/{schema}")}
    }}}})
}

fn public_op() -> Value {
    json!({"get": {"tags": ["Pets"], "operationId": "listPets", "responses": ok_body("Pet")}})
}

fn internal_op(schema: &str) -> Value {
    json!({"get": {
        "tags": ["Admin"], "operationId": "adminReport", "x-internal": true,
        "responses": ok_body(schema)
    }})
}

fn spec(tags: Value, paths: Value, schemas: Value) -> Value {
    json!({
        "openapi": "3.0.3",
        "info": {"title": "Shop", "version": "1"},
        "tags": tags,
        "paths": paths,
        "components": {"schemas": schemas}
    })
}

/// A public `Pet` operation and an internal `AdminReport` one. `Shared` is used
/// by both, `AdminDetail` only through `AdminReport`, `Unused` by nothing.
fn mixed_spec() -> Value {
    spec(
        json!([{"name": "Admin"}, {"name": "Pets"}]),
        json!({"/admin": internal_op("AdminReport"), "/pets": public_op()}),
        json!({
            "Pet": {"type": "object", "properties": {
                "shared": {"$ref": "#/components/schemas/Shared"}}},
            "Shared": {"type": "object", "properties": {"id": {"type": "string"}}},
            "AdminReport": {"type": "object", "properties": {
                "shared": {"$ref": "#/components/schemas/Shared"},
                "detail": {"$ref": "#/components/schemas/AdminDetail"}}},
            "AdminDetail": {"type": "object", "properties": {"n": {"type": "integer"}}},
            "Unused": {"type": "object"}
        }),
    )
}

/// `KIND NAME` of every v2 change, by coordinate for types and services.
fn changes(old: &Value, new: &Value, extra: &[&str]) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", old);
    let new = write_spec(&dir, "new.json", new);
    let args = [&["diff", &old, &new, "--format", "json"][..], extra].concat();
    let (code, stdout, stderr) = run(&args);
    assert_eq!(code, 0, "{stderr}");
    let document: Value = serde_json::from_str(&stdout).unwrap();
    document["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| {
            format!(
                "{} {}",
                change["kind"].as_str().unwrap(),
                change["native"]["pointer"].as_str().unwrap_or("-")
            )
        })
        .collect()
}

/// The type and service names on the surface of `spec` after exclusion.
fn surface_names(spec: &Value) -> BTreeSet<String> {
    let dir = tempfile::tempdir().unwrap();
    let path = write_spec(&dir, "spec.json", spec);
    let (code, stdout, stderr) = run(&["surface", &path, EXCLUDE[0], EXCLUDE[1]]);
    assert_eq!(code, 0, "{stderr}");
    let document: Value = serde_json::from_str(&stdout).unwrap();
    document["contract"]["entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entity| matches!(entity["kind"].as_str(), Some("type" | "service")))
        .map(|entity| entity["name"].as_str().unwrap().to_owned())
        .collect()
}

fn names(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|name| name.to_string()).collect()
}

#[test]
fn diff_leaves_out_types_and_services_used_only_by_excluded_operations() {
    let old = spec(
        json!([{"name": "Pets"}]),
        json!({"/pets": public_op()}),
        json!({
            "Pet": mixed_spec()["components"]["schemas"]["Pet"],
            "Shared": mixed_spec()["components"]["schemas"]["Shared"]
        }),
    );
    let added = changes(&old, &mixed_spec(), &EXCLUDE);
    // `Unused` was used by no operation to begin with, so it is still news.
    assert_eq!(added, ["type_added /types/Unused"]);
    let removed = changes(&mixed_spec(), &old, &EXCLUDE);
    assert_eq!(removed, ["type_removed /types/Unused"]);
    // Without the flag everything is reported as before.
    let all = changes(&old, &mixed_spec(), &[]);
    for expected in [
        "type_added /types/AdminReport",
        "service_added /services/Admin",
    ] {
        assert!(all.iter().any(|change| change == expected), "{all:?}");
    }
}

/// An internal type or tag must not surface because the operation using it is
/// absent on the other side.
#[test]
fn deleting_only_the_internal_operation_reports_nothing() {
    let mut without = mixed_spec();
    without["paths"].as_object_mut().unwrap().remove("/admin");
    assert_eq!(changes(&mixed_spec(), &without, &EXCLUDE), [""; 0]);
    assert_eq!(changes(&without, &mixed_spec(), &EXCLUDE), [""; 0]);
}

#[test]
fn a_type_that_becomes_public_is_reported_as_added() {
    let mut published = mixed_spec();
    published["paths"]["/admin"]["get"]
        .as_object_mut()
        .unwrap()
        .remove("x-internal");
    let reported = changes(&mixed_spec(), &published, &EXCLUDE);
    for expected in [
        "type_added /types/AdminReport",
        "type_added /types/AdminDetail",
        "service_added /services/Admin",
    ] {
        assert!(reported.iter().any(|c| c == expected), "{reported:?}");
    }
}

#[test]
fn surface_keeps_shared_and_unused_types() {
    assert_eq!(
        surface_names(&mixed_spec()),
        names(&["Pet", "Pets", "Shared", "Unused"])
    );
}

/// A public operation can reach a schema through a component that is not itself
/// a schema; the schema must survive even though an internal operation also
/// uses it directly.
#[test]
fn schemas_reached_through_other_components_stay_public() {
    let mut document = spec(
        json!([]),
        json!({
            "/admin": internal_op("Quota"),
            "/callback-admin": internal_op("Event"),
            "/pointer-admin": internal_op("Partial"),
            "/pets": {"post": {
                "tags": ["Pets"],
                "parameters": [{"name": "p", "in": "query", "schema": {
                    "$ref": "#/components/schemas/Partial/properties/id"}}],
                "responses": {"200": {"description": "ok", "headers": {
                    "X-Quota": {"$ref": "#/components/headers/Quota"}}}},
                "callbacks": {"done": {"{$request.body#/url}": {"post": {
                    "requestBody": {"content": {"application/json": {
                        "schema": {"$ref": "#/components/schemas/Event"}}}},
                    "responses": {"200": {"description": "ok"}}}}}}
            }}
        }),
        json!({
            "Quota": {"type": "integer"},
            "Event": {"type": "object"},
            "Partial": {"type": "object", "properties": {"id": {"type": "string"}}}
        }),
    );
    document["components"]["headers"] =
        json!({"Quota": {"schema": {"$ref": "#/components/schemas/Quota"}}});
    let kept = surface_names(&document);
    for name in ["Quota", "Event", "Partial"] {
        assert!(kept.contains(name), "{name} dropped: {kept:?}");
    }
}

/// Subtypes of a discriminator are named by the discriminator (its mapping, or
/// implicitly by schema name), not by any `$ref` from the base.
#[test]
fn discriminator_subtypes_follow_their_base() {
    let family = |base: &str, mapped: &str, implicit: &str| {
        json!({
            base: {"type": "object", "discriminator": {
                "propertyName": "kind", "mapping": {"m": mapped}}},
            mapped: {"type": "object"},
            implicit: {"allOf": [
                {"$ref": format!("#/components/schemas/{base}")}, {"type": "object"}]}
        })
    };
    let mut schemas = family("AdminEvent", "AdminMapped", "AdminImplicit");
    schemas
        .as_object_mut()
        .unwrap()
        .extend(family("Pet", "Cat", "Dog").as_object().unwrap().clone());
    let document = spec(
        json!([]),
        json!({"/admin": internal_op("AdminEvent"), "/pets": public_op()}),
        schemas,
    );
    assert_eq!(
        surface_names(&document),
        names(&["Cat", "Dog", "Pet", "Pets"])
    );
}

/// Reads every file below `dir` into one string, names included.
fn tree_text(dir: &Path) -> String {
    let mut text = String::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        text.push_str(&format!(
            "{}\n",
            path.file_name().unwrap().to_string_lossy()
        ));
        if path.is_dir() {
            text.push_str(&tree_text(&path));
        } else {
            text.push_str(&std::fs::read_to_string(&path).unwrap());
        }
    }
    text
}

const FULL: [&str; 3] = ["--detail", "full", "--include-schemas"];

#[test]
fn every_conversion_mode_leaves_internal_names_out() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_spec(&dir, "api.json", &mixed_spec());
    let mut outputs = Vec::new();
    for mode in [
        &[][..],
        &["--flat"],
        &["--method"],
        &["--group-by", "path"],
        &["--inline-schemas"],
        &["--stats"],
        &["--costs"],
    ] {
        let args = [&[path.as_str()][..], &FULL, &EXCLUDE, mode].concat();
        let (code, stdout, stderr) = run(&args);
        assert_eq!((code, stderr.as_str()), (0, ""), "{mode:?}");
        outputs.push((format!("{mode:?}"), stdout));
    }
    for (index, mode) in [
        &["--split", "service"][..],
        &["--split", "tag"],
        &["--split", "endpoint"],
        &["--output-mode", "skill"],
    ]
    .into_iter()
    .enumerate()
    {
        let out = dir.path().join(format!("tree{index}"));
        let args = [
            &[path.as_str()][..],
            &FULL,
            &EXCLUDE,
            mode,
            &["-o", out.to_str().unwrap()],
        ]
        .concat();
        let (code, _, stderr) = run(&args);
        assert_eq!((code, stderr.as_str()), (0, ""), "{mode:?}");
        outputs.push((format!("{mode:?}"), tree_text(&out)));
    }
    for (mode, text) in outputs {
        // `--stats` lists services and `--costs` lists operations.
        assert!(
            text.contains("Pets") || text.contains("/pets"),
            "{mode}: {text}"
        );
        for leaked in ["Admin", "admin"] {
            assert!(!text.contains(leaked), "{mode} leaks {leaked}: {text}");
        }
    }
}

/// Excluding operations gives the document written without them.
#[test]
fn conversion_equals_the_hand_filtered_spec() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_spec(&dir, "api.json", &mixed_spec());
    let mut by_hand = mixed_spec();
    by_hand["paths"].as_object_mut().unwrap().remove("/admin");
    by_hand["tags"] = json!([{"name": "Pets"}]);
    for name in ["AdminReport", "AdminDetail"] {
        by_hand["components"]["schemas"]
            .as_object_mut()
            .unwrap()
            .remove(name);
    }
    let by_hand = write_spec(&dir, "by_hand.json", &by_hand);
    let filtered = run(&[&[path.as_str()][..], &FULL, &EXCLUDE].concat());
    assert_eq!(filtered, run(&[&[by_hand.as_str()][..], &FULL].concat()));
    assert_eq!(filtered.0, 0);
}

/// Following a generated command must not bring excluded operations back.
#[test]
fn retrieval_commands_repeat_the_exclusion() {
    let dir = tempfile::tempdir().unwrap();
    let mut document = mixed_spec();
    document["paths"]["/pets"]["get"]["responses"]["200"]["content"]["application/json"]["schema"] = json!({"type": "object", "properties": {"a": {"type": "object", "properties": {
            "b": {"type": "string"}}}}});
    let path = write_spec(&dir, "api.json", &document);
    let args = [&[path.as_str(), "--schema-depth", "0"][..], &FULL, &EXCLUDE].concat();
    let (_, stdout, _) = run(&args);
    assert!(
        stdout.contains("--exclude-extension 'x-internal=true'"),
        "{stdout}"
    );
    let out = dir.path().join("tree");
    let args = [
        &[path.as_str(), "--split", "service"][..],
        &EXCLUDE,
        &["-o", out.to_str().unwrap()],
    ]
    .concat();
    assert_eq!(run(&args).0, 0);
    let text = tree_text(&out);
    for line in text.lines().filter(|line| line.contains("--split")) {
        assert!(
            line.contains("--exclude-extension 'x-internal=true'"),
            "{line}"
        );
    }
    assert!(text.contains("--split"), "{text}");
}

#[test]
fn selecting_something_excluded_names_the_cause() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_spec(&dir, "api.json", &mixed_spec());
    let out = dir.path().join("never.md");
    for (selection, expected) in [
        (
            &["--operation", "GET /admin"][..],
            r#"--operation "GET /admin" names an operation removed by --exclude-extension"#,
        ),
        (
            &["--operation-id", "adminReport"],
            r#"--operation-id "adminReport" names an operation removed by --exclude-extension"#,
        ),
        (
            &[
                "--method-filter",
                "POST",
                "--include-operation",
                "GET /admin",
            ],
            r#"--include-operation "GET /admin" names an operation removed by --exclude-extension"#,
        ),
        (
            &["--schema", "AdminReport"],
            r#"--schema "AdminReport" names a schema used only by operations removed by --exclude-extension"#,
        ),
        (
            &["--schema-field", "AdminDetail#/properties/n"],
            r#"--schema-field "AdminDetail#/properties/n" names a schema used only by"#,
        ),
    ] {
        let args = [
            &[path.as_str(), "-o", out.to_str().unwrap()][..],
            &EXCLUDE,
            selection,
        ]
        .concat();
        let (code, _, stderr) = run(&args);
        assert_eq!(code, 1, "{selection:?}: {stderr}");
        assert!(stderr.contains(expected), "{selection:?}: {stderr}");
        assert!(!out.exists(), "{selection:?} created output");
    }
    let (code, stdout, _) = run(&[&path, EXCLUDE[0], EXCLUDE[1], "--schema", "Unused"]);
    assert_eq!(code, 0);
    assert!(stdout.contains("Unused"));
}

#[test]
fn a_filter_that_matches_nothing_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_spec(&dir, "api.json", &mixed_spec());
    let (code, stdout, stderr) = run(&[&path, "--exclude-extension", "x-interal=true"]);
    assert_eq!(code, 0);
    assert_eq!(
        stderr,
        "vimanam: --exclude-extension matched no operation: x-interal=true\n"
    );
    assert_eq!(stdout, run(&[&path]).1);

    // One filter that matches does not hide the typo in another.
    let both = [
        &[path.as_str()][..],
        &EXCLUDE,
        &["--exclude-extension", "x-interal=true"],
    ];
    assert_eq!(run(&both.concat()).2, stderr);
}

/// The parser inlines a referenced component into the operation, so the
/// component itself must not count as a use of what it references.
#[test]
fn types_behind_referenced_components_are_internal() {
    let schema = json!({"$ref": "#/components/schemas/AdminReport"});
    let content = json!({"application/json": {"schema": schema}});
    let ok = json!({"200": {"description": "ok"}});
    let response = json!({"description": "ok", "content": content});
    let operation = |extra: Value| {
        let mut operation = json!({"tags": ["Pets"], "x-internal": true, "responses": ok});
        operation
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        json!({"post": operation})
    };
    let to = |section: &str| json!({"$ref": format!("#/components/{section}/X")});
    let cases = [
        (
            "responses",
            response.clone(),
            operation(json!({"responses": {"200": to("responses")}})),
        ),
        (
            "requestBodies",
            json!({"content": content}),
            operation(json!({"requestBody": to("requestBodies")})),
        ),
        (
            "parameters",
            json!({"name": "q", "in": "query", "content": content}),
            operation(json!({"parameters": [to("parameters")]})),
        ),
        (
            "headers",
            json!({"content": content}),
            operation(
                json!({"responses": {"200": {"description": "ok", "headers": {"H": to("headers")}}}}),
            ),
        ),
        (
            "callbacks",
            json!({"{$request.body#/url}": {"post": {"responses": {"200": response}}}}),
            operation(json!({"callbacks": {"done": to("callbacks")}})),
        ),
        (
            "pathItems",
            operation(json!({"responses": {"200": response}})),
            to("pathItems"),
        ),
    ];
    let schemas = json!({
        "Pet": {"type": "object"},
        "AdminReport": {"properties": {"d": {"$ref": "#/components/schemas/AdminDetail"}}},
        "AdminDetail": {"type": "object"}
    });
    let old = spec(
        json!([]),
        json!({"/pets": public_op()}),
        json!({"Pet": {"type": "object"}}),
    );
    for (section, component, path_item) in cases {
        let mut new = spec(
            json!([]),
            json!({"/pets": public_op(), "/admin": path_item}),
            schemas.clone(),
        );
        new["openapi"] = json!("3.1.0");
        new["components"][section] = json!({"X": component});
        let mut old = old.clone();
        old["openapi"] = json!("3.1.0");
        let without = changes(&old, &new, &[]);
        assert!(
            without.iter().any(|c| c.contains("AdminDetail")),
            "{section}: {without:?}"
        );
        assert_eq!(
            changes(&old, &new, &EXCLUDE),
            Vec::<String>::new(),
            "{section}"
        );
    }

    let swagger = |paths: Value, definitions: Value| {
        json!({
            "swagger": "2.0", "info": {"title": "S", "version": "1"}, "paths": paths,
            "responses": {"AR": {"description": "ok", "schema": {"$ref": "#/definitions/Admin"}}},
            "definitions": definitions
        })
    };
    let public = json!({"get": {"responses": {"200": {"description": "ok"}}}});
    let old = swagger(json!({"/p": public}), json!({}));
    let new = swagger(
        json!({"/p": public, "/a": {"get": {"x-internal": true, "responses": {"200": {"$ref": "#/responses/AR"}}}}}),
        json!({"Admin": {"type": "object"}}),
    );
    assert_eq!(changes(&old, &new, &EXCLUDE), Vec::<String>::new());
}

/// An untagged operation did not choose the first declared tag, so it does not
/// keep an internal one; it moves to the first tag that is left.
#[test]
fn an_untagged_operation_does_not_keep_an_internal_tag() {
    let health = json!({"get": {"responses": {"200": {"description": "ok"}}}});
    let tags = json!([{"name": "Admin", "description": "Internal staff tools"}, {"name": "Pets"}]);
    let schemas = json!({"Pet": {"type": "object"}});
    let new = spec(
        tags,
        json!({"/health": health, "/pets": public_op(), "/admin": internal_op("Pet")}),
        schemas.clone(),
    );
    let old = spec(
        json!([{"name": "Pets"}]),
        json!({"/health": health, "/pets": public_op()}),
        schemas,
    );
    assert_eq!(changes(&old, &new, &EXCLUDE), Vec::<String>::new());
    assert_eq!(changes(&new, &old, &EXCLUDE), Vec::<String>::new());

    let dir = tempfile::tempdir().unwrap();
    let new = write_spec(&dir, "api.json", &new);
    let old = write_spec(&dir, "hand.json", &old);
    let flags = ["--detail", "full", "--no-report"];
    let filtered = run(&[&[new.as_str()][..], &flags, &EXCLUDE].concat()).1;
    assert_eq!(filtered, run(&[&[old.as_str()][..], &flags].concat()).1);
}

/// Each way a public operation can reach a type an internal one references
/// directly. Missing one would hide the change made to the type.
#[test]
fn every_kind_of_reference_keeps_a_type_public() {
    let reference = |text: &str| json!({"$ref": text});
    let subtype = |base: &str| {
        json!({"allOf": [
            reference(&format!("#/components/schemas/{base}")),
            {"properties": {"c": {"type": "string"}}}
        ]})
    };
    let leaf = json!({"$anchor": "leaf", "properties": {"c": {"type": "string"}}});
    let discriminator = json!({"propertyName": "kind"});
    // What the public operation returns, the other schemas, the internal type.
    let cases = [
        (
            "grandchild of a discriminated base",
            reference("#/components/schemas/Base"),
            json!({"Base": {"discriminator": discriminator}, "Mid": subtype("Base"), "Leaf": subtype("Mid")}),
            "Leaf",
        ),
        (
            "discriminator in an inline allOf member",
            reference("#/components/schemas/Base"),
            json!({"Base": {"allOf": [{"discriminator": discriminator}]}, "Leaf": subtype("Base")}),
            "Leaf",
        ),
        (
            "percent-encoded name",
            reference("#/components/schemas/Page%5BA%5D"),
            json!({"Page[A]": leaf}),
            "Page[A]",
        ),
        ("anchor", reference("#leaf"), json!({"Leaf": leaf}), "Leaf"),
        (
            "dynamic reference",
            json!({"$dynamicRef": "#/components/schemas/Leaf"}),
            json!({"Leaf": leaf}),
            "Leaf",
        ),
    ];
    for (case, returned, schemas, internal) in cases {
        let public = json!({"get": {"tags": ["Pets"], "responses": {"200": {
            "description": "ok", "content": {"application/json": {"schema": returned}}}}}});
        let mut old = spec(
            json!([]),
            json!({"/p": public, "/admin": internal_op(internal)}),
            schemas,
        );
        old["openapi"] = json!("3.1.0");
        let mut new = old.clone();
        let edited = &mut new["components"]["schemas"][internal];
        match edited.get_mut("allOf") {
            Some(all_of) => all_of[1] = json!({}),
            None => edited["properties"] = json!({}),
        }
        let found = changes(&old, &new, &EXCLUDE);
        assert!(!found.is_empty(), "{case}: the change is hidden");
    }

    // An allOf child of a base without a discriminator is not selectable.
    let plain = spec(
        json!([]),
        json!({"/pets": public_op(), "/admin": internal_op("Leaf")}),
        json!({"Pet": {"type": "object"}, "Leaf": subtype("Pet")}),
    );
    let kept = surface_names(&plain);
    assert!(!kept.contains("Leaf"), "{kept:?}");
}

#[test]
fn a_percent_encoded_internal_type_is_left_out() {
    let old = spec(
        json!([]),
        json!({"/pets": public_op()}),
        json!({"Pet": {"type": "object"}}),
    );
    let new = spec(
        json!([]),
        json!({"/pets": public_op(), "/admin": internal_op("Page%5BAdmin%5D")}),
        json!({
            "Pet": {"type": "object"},
            "Page[Admin]": {"properties": {"a": {"$ref": "#/components/schemas/Admin"}}},
            "Admin": {"type": "object"}
        }),
    );
    let found = changes(&old, &new, &EXCLUDE);
    assert!(
        !found.iter().any(|change| change.contains("type_added")),
        "{found:?}"
    );
}

#[test]
fn invalid_filters_and_other_formats_fail_before_creating_output() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_spec(&dir, "api.json", &mixed_spec());
    let graphql = dir.path().join("schema.graphql");
    std::fs::write(&graphql, "type Query { a: Int }").unwrap();
    let proto = dir.path().join("a.proto");
    std::fs::write(&proto, "syntax = \"proto3\"; message A {}").unwrap();
    let out = dir.path().join("never.md");
    for (input, filter, expected) in [
        (path.as_str(), "x-internal", "expected KEY=VALUE"),
        (
            path.as_str(),
            "internal=true",
            "Invalid --exclude-extension",
        ),
        (graphql.to_str().unwrap(), EXCLUDE[1], "OpenAPI-only"),
        (proto.to_str().unwrap(), EXCLUDE[1], "OpenAPI-only"),
    ] {
        let (code, stdout, stderr) = run(&[
            input,
            "--exclude-extension",
            filter,
            "-o",
            out.to_str().unwrap(),
        ]);
        assert_eq!((code, stdout.as_str()), (1, ""), "{input} {filter}");
        assert!(stderr.contains(expected), "{input} {filter}: {stderr}");
        assert!(!out.exists(), "{input} {filter} created output");
    }
}

/// Operation bodies that use type `T` where the typed document has no field for
/// the reference, so only the source text shows it: with the components each
/// needs.
fn uses_only_the_source_shows() -> Vec<(&'static str, Value, Value)> {
    let schema = json!({"$ref": "#/components/schemas/T"});
    let content = json!({"application/json": {"schema": schema}});
    let to = |section: &str, name: &str| json!({"$ref": format!("#/components/{section}/{name}")});
    let ok = json!({"200": {"description": "ok"}});
    let encoding = |header: Value| {
        json!({"responses": ok, "requestBody": {"content": {"multipart/form-data": {
            "schema": {"type": "object", "properties": {"file": {"type": "string"}}},
            "encoding": {"file": {"headers": {"X-Trace": header}}}
        }}}})
    };
    let response_header = json!({"responses": {"200": {
        "description": "ok", "headers": {"H": to("headers", "X")}}}});
    let callback = |operation: Value| {
        let mut operation = operation;
        operation["responses"] = ok.clone();
        json!({"responses": ok, "callbacks": {"done": {"{$request.body#/url}": {"post": operation}}}})
    };
    let mut cases = vec![
        (
            "multipart header, inline schema",
            encoding(json!({"schema": schema})),
            json!({}),
        ),
        (
            "multipart header, content",
            encoding(json!({"content": content})),
            json!({}),
        ),
        (
            "multipart header, $ref",
            encoding(to("headers", "X")),
            json!({"headers": {"X": {"content": content}}}),
        ),
        (
            "request body behind two references",
            json!({"responses": ok, "requestBody": to("requestBodies", "X")}),
            json!({"requestBodies": {
                "X": to("requestBodies", "Y"),
                "Y": {"required": true, "content": content}
            }}),
        ),
        (
            "response header with content",
            response_header.clone(),
            json!({"headers": {"X": {"content": content}}}),
        ),
    ];
    // A boolean `required` is what no Schema Object has.
    for required in [true, false] {
        cases.extend([
            (
                "response header with `required`",
                response_header.clone(),
                json!({"headers": {"X": {"required": required, "schema": schema}}}),
            ),
            (
                "callback request body with `required`",
                callback(json!({"requestBody": to("requestBodies", "X")})),
                json!({"requestBodies": {"X": {"required": required, "content": content}}}),
            ),
            (
                "callback parameter with `required`",
                callback(json!({"parameters": [to("parameters", "X")]})),
                json!({"parameters": {"X": {
                    "name": "q", "in": "query", "required": required, "schema": schema}}}),
            ),
        ]);
    }
    cases
}

/// [`changes`] on the same specs written as YAML.
fn yaml_changes(old: &Value, new: &Value, extra: &[&str]) -> Vec<String> {
    // JSON is YAML; the extension selects the YAML parser.
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.yaml", old);
    let new = write_spec(&dir, "new.yaml", new);
    let (code, stdout, stderr) =
        run(&[&["diff", &old, &new, "--format", "json"][..], extra].concat());
    assert_eq!(code, 0, "{stderr}");
    assert!(!stderr.contains("Cannot re-read"), "{stderr}");
    let document: Value = serde_json::from_str(&stdout).unwrap();
    let changes = document["changes"].as_array().unwrap();
    changes
        .iter()
        .map(|change| change["kind"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_type_used_where_the_typed_document_has_no_field_is_still_used() {
    let typed = json!({"type": "object", "properties": {"id": {"type": "string"}}});
    for (case, operation, components) in uses_only_the_source_shows() {
        let document = |paths: Value, schemas: Value| {
            let mut document = spec(json!([]), paths, schemas);
            let all = document["components"].as_object_mut().unwrap();
            all.extend(components.as_object().unwrap().clone());
            document
        };

        // A public operation uses T there and an internal one returns it: the
        // change to T is public.
        let paths = json!({"/public": {"post": operation}, "/admin": internal_op("T")});
        let old = document(paths.clone(), json!({"T": typed}));
        let new = document(paths, json!({"T": {"type": "object"}}));
        assert!(
            !changes(&old, &new, &EXCLUDE).is_empty(),
            "{case}: the change to a public type is hidden"
        );
        assert!(
            !yaml_changes(&old, &new, &EXCLUDE).is_empty(),
            "{case}: the change to a public type is hidden in YAML"
        );

        // Only an internal operation uses T there: T is internal.
        let mut internal = operation.clone();
        internal["x-internal"] = json!(true);
        let pet = json!({"type": "object"});
        let old = document(json!({"/pets": public_op()}), json!({"Pet": pet}));
        let new = document(
            json!({"/pets": public_op(), "/upload": {"post": internal}}),
            json!({"Pet": pet, "T": typed}),
        );
        assert_eq!(
            changes(&old, &new, &EXCLUDE),
            Vec::<String>::new(),
            "{case}"
        );
        assert_eq!(
            yaml_changes(&old, &new, &EXCLUDE),
            Vec::<String>::new(),
            "{case}, YAML"
        );
    }
}

/// Conversion reads the source text for those uses too, from either format.
#[test]
fn a_conversion_keeps_a_type_only_the_source_shows_in_use() {
    for (case, operation, components) in uses_only_the_source_shows() {
        let mut document = spec(
            json!([]),
            json!({"/public": {"post": operation}, "/admin": internal_op("T")}),
            json!({"T": {"type": "object"}}),
        );
        let all = document["components"].as_object_mut().unwrap();
        all.extend(components.as_object().unwrap().clone());

        let dir = tempfile::tempdir().unwrap();
        for file in ["spec.json", "spec.yaml"] {
            let input = write_spec(&dir, file, &document);
            let args = [
                &[input.as_str(), "--schema", "T", "--no-report"][..],
                &EXCLUDE,
            ]
            .concat();
            let (code, _, stderr) = run(&args);
            assert_eq!(code, 0, "{case}, {file}: T was dropped: {stderr}");
        }
    }
}

/// An operation does not use a shared path parameter that it overrides.
#[test]
fn an_overridden_path_parameter_is_not_a_use() {
    let parameter = |schema: Value| json!([{"name": "q", "in": "query", "schema": schema}]);
    let mut public = public_op();
    public["parameters"] = parameter(json!({"$ref": "#/components/schemas/Old"}));
    public["get"]["parameters"] = parameter(json!({"type": "string"}));
    let document = spec(
        json!([]),
        json!({"/pets": public, "/admin": internal_op("Old")}),
        json!({"Pet": {"type": "object"}, "Old": {"type": "object"}}),
    );
    assert_eq!(surface_names(&document), names(&["Pet", "Pets"]));
}

/// `{` and `}` have to be percent-encoded in a reference, so this is how one
/// points into a templated path. Path items and webhooks behind a `$ref` are
/// found in the source too.
#[test]
fn source_references_are_followed_through_paths_webhooks_and_path_items() {
    let pointed = json!({"get": {"responses": {"200": {"description": "ok", "content": {
        "application/json": {"schema": {"$ref":
            "#/paths/~1admin~1%7Bid%7D/get/responses/200/content/application~1json/schema"}}}}}}});
    let header = json!({"post": {"responses": {"200": {"description": "ok", "headers": {
        "H": {"$ref": "#/components/headers/X"}}}}}});
    let cases = [
        ("percent-encoded pointer", json!({"/p": pointed}), json!({})),
        (
            "shared path parameters",
            json!({"/p": {
                "parameters": [{"name": "q", "in": "query", "content": {"application/json": {
                    "schema": {"$ref": "#/components/schemas/T"}}}}],
                "get": {"responses": {"200": {"description": "ok"}}}}}),
            json!({}),
        ),
        (
            "path item behind two references",
            json!({"/p": {"$ref": "#/components/pathItems/A"}}),
            json!({}),
        ),
        ("webhook", json!({}), json!({"done": header})),
    ];
    for (case, mut paths, webhooks) in cases {
        paths["/admin/{id}"] = json!({"get": {"x-internal": true, "responses": {"200": {
            "description": "ok", "content": {"application/json": {"schema": {
                "properties": {"t": {"$ref": "#/components/schemas/T"}}}}}}}}});
        let document = |kind: &str| {
            json!({
                "openapi": "3.1.0", "info": {"title": "T", "version": "1"},
                "paths": paths, "webhooks": webhooks,
                "components": {
                    "headers": {"X": {"required": true, "schema": {"$ref": "#/components/schemas/T"}}},
                    "pathItems": {"A": {"$ref": "#/components/pathItems/B"}, "B": header},
                    "schemas": {"T": {"type": kind}}
                }
            })
        };
        let found = changes(&document("string"), &document("integer"), &EXCLUDE);
        assert!(!found.is_empty(), "{case}: the change is hidden");
    }
}

/// A public operation that uses any part of a discriminated hierarchy uses all
/// of it. `Cat` and `PetWithOwner` extend `Pet` alike, but a `PetWithOwner` may
/// be a `Cat`; taking the one for the other would hide a change to a public type.
#[test]
fn a_discriminated_hierarchy_stays_whole() {
    let reference = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
    let pet = |kind: Value| {
        json!({"type": "object", "discriminator": {"propertyName": "kind"},
            "properties": {"kind": kind}})
    };
    let any = json!({"type": "string"});
    let listed = json!({"type": "string", "enum": ["cat", "dog"]});
    let owner = json!({"properties": {"owner": {"type": "string"}}});
    let extending = |base: &str, part: &Value| json!({"allOf": [reference(base), part]});
    // The public operation returns `Returned`, the internal one `Cat`.
    let cases = [
        (
            "the base",
            json!({"Returned": pet(any.clone()), "Cat": extending("Returned", &owner)}),
        ),
        (
            "a wrapper",
            json!({"Pet": pet(any.clone()), "Returned": extending("Pet", &owner),
                "Cat": extending("Pet", &owner)}),
        ),
        (
            "a wrapper around listed kinds",
            json!({"Pet": pet(listed.clone()), "Returned": extending("Pet", &owner),
                "Cat": extending("Pet", &owner)}),
        ),
        (
            "a wrapper of a wrapper that lists the kinds",
            json!({"Pet": pet(any.clone()), "Owned": extending("Pet", &owner),
                "Returned": extending("Owned", &json!({"properties": {"kind": listed}})),
                "Cat": extending("Pet", &owner)}),
        ),
        (
            "a wrapper an outer base lists",
            json!({"Resource": pet(json!({"enum": ["pet", "returned"]})),
                "Pet": {"allOf": [reference("Resource"), {
                    "discriminator": {"propertyName": "species"},
                    "properties": {"species": {"enum": ["cat"]}}}]},
                "Returned": extending("Pet", &owner), "Cat": extending("Pet", &owner)}),
        ),
        (
            "a kind that extends an alias",
            json!({"Returned": pet(any.clone()), "Alias": reference("Returned"),
                "Cat": extending("Alias", &owner)}),
        ),
        (
            "a kind that is an alias",
            json!({"Returned": pet(any.clone()), "CatV2": extending("Returned", &owner),
                "Cat": reference("CatV2")}),
        ),
        (
            "a kind that extends beside its reference",
            json!({"Returned": pet(any.clone()), "Cat": {"$ref": "#/components/schemas/Returned",
                "properties": {"claws": {"type": "integer"}}}}),
        ),
        (
            "a second discriminator",
            json!({"Returned": pet(listed.clone()),
                "Feline": {"allOf": [reference("Returned"), {
                    "discriminator": {"propertyName": "breed"},
                    "properties": {"breed": {"type": "string"}}}]},
                "Cat": extending("Feline", &owner)}),
        ),
    ];
    for (name, schemas) in cases {
        let every: BTreeSet<String> = schemas.as_object().unwrap().keys().cloned().collect();
        assert_eq!(kept(schemas, "Returned", "Cat"), every, "{name}");
    }

    // Without a discriminator nothing says a base may be what extends it.
    let plain = json!({"Pet": {"type": "object"}, "Returned": extending("Pet", &owner),
        "Cat": extending("Pet", &owner)});
    assert_eq!(kept(plain, "Returned", "Cat"), names(&["Pet", "Returned"]));
}

/// The names left on the surface when `/p` returns `public` and an internal
/// operation returns `internal`.
fn kept(schemas: Value, public: &str, internal: &str) -> BTreeSet<String> {
    let paths = json!({"/p": {"get": {"tags": ["Pets"], "responses": ok_body(public)}},
        "/admin": internal_op(internal)});
    let mut document = spec(json!([]), paths, schemas);
    document["openapi"] = json!("3.1.0");
    let mut names = surface_names(&document);
    names.remove("Pets");
    names
}

/// A relative reference may mean any `$id` that ends the same way.
#[test]
fn a_relative_reference_keeps_every_schema_it_may_name() {
    for (reference, id) in [
        ("pet.json", "https://x.test/v1/pet.json"),
        ("../pet/", "https://x.test/pet/"),
        ("./v1:pet", "https://x.test/v1:pet"),
        ("./", "https://x.test/v1/"),
        ("..", "https://x.test/"),
        ("?v=2", "https://x.test/v1/order.json?v=2"),
        ("https://x.test/v1/../v1/pet", "https://x.test/v1/pet"),
        ("HTTPS://x.test/pet", "https://x.test/pet"),
    ] {
        let schemas = json!({
            "Order": {"$id": "https://x.test/v1/order.json", "properties": {"pet": {"$ref": reference}}},
            "Pet": {"$id": id, "type": "object"},
            "Other": {"$id": "pet.json", "type": "object"}
        });
        assert!(kept(schemas, "Order", "Pet").contains("Pet"), "{reference}");
    }
}

/// `$id` is one more way to name a schema of the same document.
#[test]
fn a_schema_referenced_by_its_id_is_used() {
    for reference in [
        "https://example.com/pet",
        "https://example.com/pet#/properties/id",
        // Relative to the `$id` of an enclosing schema.
        "pet",
        "/pet#/properties/id",
    ] {
        let document = |kind: &str| {
            let mut document = spec(
                json!([]),
                json!({"/admin": internal_op("Pet"), "/pets": {"get": {"responses": {"200": {
                    "description": "ok", "content": {"application/json": {"schema": {
                        "$ref": reference}}}}}}}}),
                json!({"Pet": {
                    "$id": "https://example.com/pet", "properties": {"id": {"type": kind}}}}),
            );
            document["openapi"] = json!("3.1.0");
            document
        };
        let found = changes(&document("string"), &document("integer"), &EXCLUDE);
        assert!(!found.is_empty(), "{reference}: the change is hidden");
    }
}

/// The names of the operations a path item reaches in unusual ways count as
/// uses on the side their own marker puts them.
#[test]
fn operations_beside_a_path_item_reference_and_encoded_names_are_uses() {
    let schema = json!({"$ref": "#/components/schemas/T"});
    let encoding = json!({"requestBody": {"content": {"multipart/form-data": {
        "schema": {"type": "object"},
        "encoding": {"file": {"headers": {"H": {"schema": schema}}}}}}},
        "responses": {"200": {"description": "ok"}}});
    let ok = json!({"responses": {"200": {"description": "ok"}}});
    let parameter = json!({"name": "q", "in": "query", "schema": schema});
    let cases = [
        (
            "operation beside the reference",
            json!({"$ref": "#/components/pathItems/A", "post": encoding}),
            json!({"pathItems": {"A": {"get": ok}}}),
        ),
        (
            "operation beside a second reference",
            json!({"$ref": "#/components/pathItems/A"}),
            json!({"pathItems": {
                "A": {"$ref": "#/components/pathItems/B", "post": encoding}, "B": {"get": ok}}}),
        ),
        (
            "operation beside a reference that dangles",
            json!({"$ref": "#/components/pathItems/A"}),
            json!({"pathItems": {"A": {"$ref": "other.yaml#/x", "post": encoding}}}),
        ),
        (
            "percent-encoded path item",
            json!({"$ref": "#/components/pathItems/A%20B"}),
            json!({"pathItems": {"A B": {"post": encoding}}}),
        ),
        (
            "percent-encoded shared parameter",
            json!({"parameters": [{"$ref": "#/components/parameters/f%5Ba%5D"}], "post": ok}),
            json!({"parameters": {"f[a]": parameter}}),
        ),
    ];
    for (case, path_item, components) in cases {
        let document = |kind: &str| {
            let mut document = spec(
                json!([]),
                json!({"/p": path_item, "/admin": internal_op("T")}),
                json!({"T": {"type": kind}}),
            );
            document["openapi"] = json!("3.1.0");
            let all = document["components"].as_object_mut().unwrap();
            all.extend(components.as_object().unwrap().clone());
            document
        };
        let found = changes(&document("string"), &document("integer"), &EXCLUDE);
        assert!(!found.is_empty(), "{case}: the change is hidden");
    }
}

/// OpenAPI 3.2 operations the tool does not list still use their types.
#[test]
fn operations_that_are_not_listed_still_use_their_types() {
    let shared = json!({"$ref": "#/components/schemas/Shared"});
    let ok = json!({"responses": {"200": {"description": "ok"}}});
    let uses = json!({"responses": ok_body("Shared")});
    let mut marked = uses.clone();
    marked["x-internal"] = json!(true);
    let cases = [
        ("query", json!({"get": ok, "query": uses}), true),
        (
            "additional",
            json!({"additionalOperations": {"COPY": uses}}),
            true,
        ),
        (
            "shared parameter",
            json!({"query": ok, "parameters": [{"name": "q", "in": "query", "schema": shared}]}),
            true,
        ),
        (
            "behind a reference",
            json!({"$ref": "#/components/pathItems/P"}),
            true,
        ),
        ("marked query", json!({"get": ok, "query": marked}), false),
    ];
    for (name, item, stays) in cases {
        let mut document = spec(
            json!([]),
            json!({"/p": item, "/admin": internal_op("Shared")}),
            json!({"Shared": {"type": "object"}}),
        );
        document["openapi"] = json!("3.2.0");
        document["components"]["pathItems"] = json!({"P": {"query": uses}});
        assert_eq!(surface_names(&document).contains("Shared"), stays, "{name}");
    }
}

/// An anchor or `$id` can be declared by a schema that has no name.
#[test]
fn an_anchor_outside_the_named_schemas_is_followed() {
    let shared = json!({"$ref": "#/components/schemas/Shared"});
    for (reference, keyword, value) in [
        ("#here", "$anchor", "here"),
        ("https://x.test/z", "$id", "https://x.test/z"),
    ] {
        let mut document = spec(
            json!([]),
            json!({"/admin": internal_op("Shared"), "/p": {"get": {"responses": {"200": {
                "description": "ok",
                "content": {"application/json": {"schema": {"$ref": reference}}}}}}}}),
            json!({"Shared": {"type": "object"}}),
        );
        document["openapi"] = json!("3.1.0");
        document["components"]["responses"] = json!({"Z": {"description": "z",
            "content": {"application/json": {"schema": {
                keyword: value, "properties": {"z": shared}}}}}});
        assert!(surface_names(&document).contains("Shared"), "{keyword}");
    }
}

#[test]
fn a_numeric_mapping_names_no_schema() {
    // Not a valid mapping, so the schema that happens to be called `404` is
    // used by nothing, and a type nothing uses stays.
    let spec = spec(
        json!([]),
        json!({"/pets": public_op(), "/admin": {"get": {"x-internal": true, "responses": {
            "200": {"description": "ok", "content": {"application/json": {"schema": {
                "type": "object", "discriminator": {"propertyName": "k", "mapping": 404}
            }}}}
        }}}}),
        json!({"Pet": {"type": "object"}, "404": {"type": "object"}}),
    );
    assert!(surface_names(&spec).contains("404"));
}

#[test]
fn a_use_only_one_step_finds_keeps_the_type() {
    let document = |schemas: Value| {
        let paths = json!({"/pets": public_op(), "/admin": internal_op("Hidden")});
        spec(json!([]), paths, schemas)
    };
    let keeps_hidden = |document: &Value| surface_names(document).contains("Hidden");
    let to_hidden = json!({"$ref": "#/components/schemas/Hidden"});
    // Named only by a mapping, as a reference.
    let schemas = json!({
        "Pet": {"type": "object", "discriminator": {
            "propertyName": "k", "mapping": {"c": "#/components/schemas/Hidden"}}},
        "Hidden": {"type": "object"}
    });
    assert!(keeps_hidden(&document(schemas)), "mapping");
    // Used by a kind of `Pet` that stands outside the named schemas.
    let schemas = json!({
        "Pet": {"type": "object", "discriminator": {"propertyName": "k"}},
        "Hidden": {"type": "object"}
    });
    let mut found = document(schemas);
    found["x-lib"] = json!({"Cat": {
        "allOf": [{"$ref": "#/components/schemas/Pet"}], "properties": {"t": to_hidden}}});
    found["paths"]["/admin"]["get"]["responses"]["200"]["content"]["application/json"]["schema"] =
        json!({"properties": {"c": {"$ref": "#/x-lib/Cat"}, "h": to_hidden}});
    assert!(keeps_hidden(&found), "pointer target");
    // Used by a schema that no operation uses.
    let schemas = json!({
        "Pet": {"type": "object"},
        "Legacy": {"properties": {"a": to_hidden}},
        "Hidden": {"type": "object"}
    });
    assert!(keeps_hidden(&document(schemas)), "unused user");
    // Used by a definition that does not deserialise.
    let old = json!({
        "swagger": "2.0",
        "info": {"title": "t", "version": "1"},
        "paths": {
            "/p": {"get": {"responses": {"200": {"description": "d",
                "schema": {"$ref": "#/definitions/X"}}}}},
            "/i": {"get": {"x-internal": true, "responses": {"200": {"description": "d",
                "schema": {"$ref": "#/definitions/Hidden"}}}}}
        },
        "definitions": {
            "X": {"required": true, "properties": {"y": {"$ref": "#/definitions/Hidden"}}},
            "Hidden": {"type": "object"}
        }
    });
    assert!(keeps_hidden(&old), "unparsed definition");
}

#[test]
fn a_deprecation_notice_is_judged_on_the_unfiltered_documents() {
    // `/p` was deprecated and becomes internal. Filtered, it is simply gone;
    // only the documents as written show how much notice it had.
    let doc = |internal: bool| {
        let mut gone = json!({"deprecated": true, "responses": {"200": {"description": "d"}}});
        if internal {
            gone["x-internal"] = json!(true);
        }
        json!({
            "openapi": "3.1.0",
            "info": {"title": "t", "version": "1"},
            "paths": {
                "/p": {"get": gone},
                "/q": {"get": {"responses": {"200": {"description": "d"}}}}
            }
        })
    };
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", &doc(false));
    let new = write_spec(&dir, "new.json", &doc(true));
    let (code, stdout, stderr) = run(&[
        "diff",
        &old,
        &new,
        EXCLUDE[0],
        EXCLUDE[1],
        "--format",
        "json",
        "--omit-surfaces",
        "--deprecation-notice-days",
        "30",
        "--old-snapshot-date",
        "2026-01-01",
        "--evaluation-date",
        "2026-12-01",
        "--fail-on-breaking",
    ]);
    assert_eq!(code, 3, "{stdout}{stderr}");
}
