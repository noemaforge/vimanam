use crate::common::{vimanam, write_spec};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const SCHEMA_SELECTION: &str = "tests/fixtures/schema_selection_oas3.json";
const SCHEMA_REFS: &str = "tests/fixtures/schema_refs_oas3.json";
const OAS3: &str = "tests/fixtures/petstore_oas3.json";
const PROTO: &str = "tests/fixtures/protobuf/health-v1.20.0.proto";
const PROTO_INCLUDE: &str = "tests/fixtures/protobuf";
const GRAPHQL: &str = "tests/fixtures/graphql/spacex-land-64a7fa9.graphql";
const FIXTURES: &str = "tests/fixtures/retrieval_hints";

fn run(args: &[&str]) -> (i32, String, String) {
    run_in(None, args)
}

fn run_in(cwd: Option<&Path>, args: &[&str]) -> (i32, String, String) {
    let mut command = vimanam();
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let output = command.args(args).env_remove("RUST_LOG").output().unwrap();
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn tree(directory: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, current: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(current).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, files);
            } else {
                files.insert(
                    path.strip_prefix(root).unwrap().to_path_buf(),
                    fs::read(&path).unwrap(),
                );
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(directory, directory, &mut files);
    files
}

fn text_tree(directory: &Path) -> BTreeMap<PathBuf, String> {
    tree(directory)
        .into_iter()
        .map(|(path, bytes)| (path, String::from_utf8(bytes).unwrap()))
        .collect()
}

fn assert_no_hints(text: &str, context: &str) {
    assert!(!text.contains("vimanam "), "{context}: {text}");
    assert!(!text.contains("```sh"), "{context}: {text}");
}

fn quote_shell(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn copy_fixture(root: &Path, fixture: &str, name: &str) -> PathBuf {
    fs::create_dir_all(root).unwrap();
    let path = root.join(name);
    fs::write(&path, fs::read(fixture).unwrap()).unwrap();
    path
}

fn proto_checkout(root: &Path) -> PathBuf {
    fs::create_dir_all(root.join("vendor/protos")).unwrap();
    fs::write(
        root.join("vendor/protos/keep.proto"),
        "syntax = \"proto3\"; package demo; message Keep { string id = 1; }\n",
    )
    .unwrap();
    copy_fixture(root, PROTO, "api.proto")
}

fn graphql_file_checkout(root: &Path) -> PathBuf {
    fs::create_dir_all(root).unwrap();
    let path = root.join("dup.graphql");
    fs::write(&path, "type Query { x: Int x: Int }\n").unwrap();
    path
}

fn graphql_dir_checkout(root: &Path) -> PathBuf {
    let dir = root.join("gql");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(
        dir.join("sub/dup.graphql"),
        "type Query { x: Int x: Int }\n",
    )
    .unwrap();
    dir
}

fn large_cyclic_spec() -> Value {
    const NODES: usize = 210;
    let mut schemas = Map::new();
    for i in 0..NODES {
        schemas.insert(
            format!("Node{i}"),
            json!({
                "type": "object",
                "description": format!("Node {i}"),
                "required": ["name"],
                "properties": {
                    "name": {"type": "string"},
                    "next": {"$ref": format!("#/components/schemas/Node{}", (i + 1) % NODES)},
                    "first": {"$ref": "#/components/schemas/Node0"}
                }
            }),
        );
    }
    json!({
        "openapi": "3.0.3",
        "info": {"title": "Graph", "version": "1.0.0"},
        "paths": {
            "/nodes": {"post": {
                "operationId": "CreateNode",
                "tags": ["Nodes"],
                "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/Node1"}}}},
                "responses": {"201": {"description": "Created", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Node0"}}}}}
            }}
        },
        "components": {"schemas": schemas}
    })
}

fn cyclic_spec(n: usize, k: usize) -> Value {
    let mut schemas = Map::new();
    for i in 0..n {
        let mut properties = Map::new();
        properties.insert("id".into(), json!({"type": "string"}));
        for j in 1..=k {
            properties.insert(
                format!("r{j}"),
                json!({"$ref": format!("#/components/schemas/C{}", (i + j) % n)}),
            );
        }
        schemas.insert(
            format!("C{i}"),
            json!({"type": "object", "properties": properties}),
        );
    }
    json!({
        "openapi": "3.0.0",
        "info": {"title": "Cyclic", "version": "1"},
        "paths": {"/c": {"get": {
            "tags": ["c"],
            "responses": {"200": {"description": "ok", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/C0"}}}}}
        }}},
        "components": {"schemas": schemas}
    })
}

#[test]
fn default_output_matches_checked_in_snapshot() {
    let snapshot = |name: &str| fs::read_to_string(format!("{FIXTURES}/{name}")).unwrap();
    let (code, out, err) = run(&[
        SCHEMA_SELECTION,
        "--operation-id",
        "GetRoot",
        "--detail",
        "full",
        "--include-schemas",
        "--schema-depth",
        "3",
        "--no-report",
    ]);
    assert_eq!(code, 0);
    assert_eq!(out, snapshot("default_single_file_depth_bounded.md"));
    assert_eq!(err, snapshot("default_single_file_depth_bounded.stderr"));

    let (code, out, err) = run(&[SCHEMA_SELECTION, "--schema", "Root", "--no-report"]);
    assert_eq!(code, 0);
    assert_eq!(out, snapshot("default_schema.md"));
    assert_eq!(err, snapshot("default_schema.stderr"));

    let (code, out, err) = run(&[
        SCHEMA_SELECTION,
        "--schema-field",
        "Root#/properties/selected",
        "--schema-depth",
        "1",
        "--no-report",
    ]);
    assert_eq!(code, 0);
    assert_eq!(out, snapshot("default_schema_field.md"));
    assert_eq!(err, snapshot("default_schema_field.stderr"));

    for (name, mode) in [
        ("default_split_service", vec!["--split", "service"]),
        ("default_skill", vec!["--output-mode", "skill"]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("out");
        let mut args = vec![SCHEMA_REFS];
        args.extend(mode);
        args.extend(["--detail", "full", "--include-schemas", "--no-report", "-o"]);
        let out = output.to_str().unwrap();
        args.push(out);
        let (code, stdout, stderr) = run(&args);
        assert_eq!(code, 0, "{name}: {stderr}");
        assert!(stdout.is_empty());
        assert!(stderr.is_empty());
        let actual = tree(&output);
        let expected = tree(&Path::new(FIXTURES).join(name));
        assert_eq!(
            actual.keys().collect::<Vec<_>>(),
            expected.keys().collect::<Vec<_>>(),
            "{name}"
        );
        assert_eq!(actual, expected, "{name}");
    }

    let (code, out, err) = run(&[
        "tests/fixtures/retrieval_hints/duplicate.graphql",
        "--no-report",
    ]);
    assert_eq!(code, 0);
    assert_eq!(out, snapshot("default_graphql_duplicate.md"));
    assert_eq!(err, snapshot("default_graphql_duplicate.stderr"));

    let (code, out, err) = run(&[
        PROTO,
        "-I",
        PROTO_INCLUDE,
        "--detail",
        "full",
        "--include-schemas",
        "--schema-depth",
        "0",
        "--no-report",
    ]);
    assert_eq!(code, 0);
    assert_eq!(out, snapshot("default_protobuf.md"));
    assert_eq!(err, snapshot("default_protobuf.stderr"));
}

#[test]
fn no_hints_single_file_depth_bounded() {
    let base = [
        SCHEMA_SELECTION,
        "--operation-id",
        "GetRoot",
        "--detail",
        "full",
        "--include-schemas",
        "--schema-depth",
        "3",
        "--no-report",
    ];
    let (code, with_hints, _) = run(&base);
    assert_eq!(code, 0);
    assert!(with_hints.contains("vimanam 'tests/fixtures/schema_selection_oas3.json'"));
    let mut args = base.to_vec();
    args.push("--no-retrieval-hints");
    let (code, without_hints, stderr) = run(&args);
    assert_eq!(code, 0);
    assert_no_hints(&without_hints, "single-file no-hints");
    assert_no_hints(&stderr, "single-file stderr");
    assert!(
        without_hints.contains(
            "| `Root.selected[]` | ref Tag | - | Tag metadata; Omitted nested expansion at schema depth 3. |"
        ),
        "{without_hints}"
    );
    assert!(
        without_hints.contains(
            "| `Root.deep.hop` | [Shared](#schema-shared) | No | -; Omitted nested expansion at schema depth 3. |"
        ),
        "{without_hints}"
    );
    assert!(without_hints.contains("| `Root.a/b~c` | string | No | Escaped name |"));
    // Table rows (fields/types/requiredness/links) match the hint render.
    let rows = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|line| line.starts_with('|'))
            .map(|line| {
                line.split(" Retrieve full detail:")
                    .next()
                    .unwrap()
                    .trim_end_matches(" |")
                    .trim_end()
                    .to_string()
            })
            .collect()
    };
    assert_eq!(rows(&without_hints), rows(&with_hints));
}

#[test]
fn no_hints_auto_bound_blockquote_reworded() {
    let dir = tempfile::tempdir().unwrap();
    let spec = write_spec(&dir, "graph.json", &large_cyclic_spec());
    let (code, with_hints, _) = run(&[&spec, "--schema", "Node0", "--no-report"]);
    assert_eq!(code, 0);
    assert!(
        with_hints.contains(
            "> Schema expansion is bounded at --schema-depth 2: this selection reaches more than 200 component schemas. Follow the per-row retrieval commands, or pass --schema-depth N (0..=24) to choose another bound.\n"
        ),
        "{with_hints}"
    );
    let (code, without_hints, stderr) = run(&[
        &spec,
        "--schema",
        "Node0",
        "--no-retrieval-hints",
        "--no-report",
    ]);
    assert_eq!(code, 0);
    assert_no_hints(&without_hints, "auto-bound no-hints");
    assert_no_hints(&stderr, "auto-bound stderr");
    assert!(
        without_hints.contains(
            "> Schema expansion is bounded at --schema-depth 2: this selection reaches more than 200 component schemas. Pass --schema-depth N (0..=24) to choose another bound.\n"
        ),
        "{without_hints}"
    );
    assert!(!without_hints.contains("Follow the per-row retrieval commands"));
    assert!(!without_hints.contains("replaced by retrieval commands"));
    assert!(without_hints.contains("Omitted nested expansion at schema depth 2."));
    assert!(stderr.contains("bounding schema expansion at --schema-depth 2"));
    assert!(!stderr.contains(&spec));
}

#[test]
fn no_hints_inline_schemas_bound() {
    let dir = tempfile::tempdir().unwrap();
    let spec = write_spec(&dir, "cyclic.json", &cyclic_spec(40, 4));
    let base = [
        spec.as_str(),
        "--detail",
        "full",
        "--include-schemas",
        "--inline-schemas",
        "--no-report",
    ];
    let (code, with_hints, _) = run(&base);
    assert_eq!(code, 0);
    assert!(with_hints.contains("Follow the per-row retrieval commands, pass --schema-depth N"));
    let mut args = base.to_vec();
    args.push("--no-retrieval-hints");
    let (code, without_hints, stderr) = run(&args);
    assert_eq!(code, 0);
    assert_no_hints(&without_hints, "inline-bound no-hints");
    assert_no_hints(&stderr, "inline-bound stderr");
    assert!(
        without_hints.contains(
            "> Schema expansion is bounded at --schema-depth 2: --inline-schemas would expand more than 2000000 schema rows. Pass --schema-depth N (0..=24) to choose another bound, or drop --inline-schemas to render each component schema once.\n"
        ),
        "{without_hints}"
    );
    assert!(!without_hints.contains("Follow the per-row retrieval commands"));
    assert!(without_hints.contains("Omitted nested expansion at schema depth 2."));
    assert!(stderr.contains("bounding schema expansion at --schema-depth 2"));
}

#[test]
fn no_hints_max_tokens_budget_uses_suppressed_bytes() {
    let base = [
        SCHEMA_SELECTION,
        "--operation-id",
        "GetRoot",
        "--detail",
        "full",
        "--include-schemas",
        "--schema-depth",
        "2",
        "--max-tokens",
        "10000",
        "--no-report",
    ];
    let (code, with_hints, with_err) = run(&base);
    assert_eq!(code, 0);
    assert!(
        with_hints
            .contains("Retrieve full detail: vimanam 'tests/fixtures/schema_selection_oas3.json'")
    );
    assert!(
        with_err
            .contains("retrieve full detail: vimanam 'tests/fixtures/schema_selection_oas3.json'")
    );

    let mut args = base.to_vec();
    args.push("--no-retrieval-hints");
    let (code, without_hints, stderr) = run(&args);
    assert_eq!(code, 0);
    assert_no_hints(&without_hints, "max-tokens no-hints");
    assert_no_hints(&stderr, "max-tokens stderr");
    assert!(!without_hints.contains(SCHEMA_SELECTION));
    assert!(!stderr.contains(SCHEMA_SELECTION));
    assert!(without_hints.contains("Omitted nested expansion at schema depth 2."));
    assert!(without_hints.len() < with_hints.len());

    // A tight budget still reports path-free notices under no-hints.
    let (code, tight_out, tight_err) = run(&[
        SCHEMA_SELECTION,
        "--detail",
        "full",
        "--max-tokens",
        "200",
        "--no-retrieval-hints",
        "--no-report",
    ]);
    assert_eq!(code, 0);
    assert_no_hints(&tight_out, "tight no-hints stdout");
    assert_no_hints(&tight_err, "tight no-hints stderr");
    assert!(!tight_out.contains(SCHEMA_SELECTION));
    assert!(!tight_err.contains(SCHEMA_SELECTION));
}

#[test]
fn no_hints_selection_omits_read_blocks() {
    let (code, with_hints, _) = run(&[SCHEMA_SELECTION, "--schema", "Root", "--no-report"]);
    assert_eq!(code, 0);
    assert!(
        with_hints.contains("Retrieve the complete named schema without selection/depth limits:")
    );
    assert!(with_hints.contains("```sh\nvimanam 'tests/fixtures/schema_selection_oas3.json' --schema 'Root' --no-report\n```"));

    let (code, without_hints, stderr) = run(&[
        SCHEMA_SELECTION,
        "--schema",
        "Root",
        "--no-retrieval-hints",
        "--no-report",
    ]);
    assert_eq!(code, 0);
    assert_no_hints(&without_hints, "selection no-hints");
    assert!(stderr.is_empty());
    assert!(!without_hints.contains("Retrieve the complete named schema"));
    assert!(!without_hints.contains("Read this schema directly"));
    assert!(without_hints.contains("## Root"));
    assert!(without_hints.contains("| `Root.selected` | array<ref Tag> | Yes | Chosen tags |"));
    assert!(
        without_hints
            .contains("| `Root.a/b~c` | string | No | Escaped name; Enum: \"alpha\", \"beta\" |")
    );
    assert!(without_hints.contains("[Tag](#schema-tag)"));
}

#[test]
fn no_hints_schema_field_selection() {
    let base = [
        SCHEMA_SELECTION,
        "--schema-field",
        "Root#/properties/selected",
        "--schema-depth",
        "1",
        "--no-report",
    ];
    let (code, with_hints, _) = run(&base);
    assert_eq!(code, 0);
    assert!(with_hints.contains("with deeper branches replaced by retrieval commands"));
    assert!(
        with_hints.contains("Retrieve the complete named schema without selection/depth limits:")
    );
    assert!(with_hints.contains("```sh"));

    let mut args = base.to_vec();
    args.push("--no-retrieval-hints");
    let (code, without_hints, stderr) = run(&args);
    assert_eq!(code, 0);
    assert_no_hints(&without_hints, "schema-field no-hints");
    assert_no_hints(&stderr, "schema-field stderr");
    assert!(
        stderr.contains("vimanam: omitted nested schema expansion at depth 1"),
        "{stderr}"
    );
    assert!(without_hints.contains(
        "named-schema selectors retain complete schemas up to --schema-depth 1, with deeper branches omitted"
    ));
    assert!(!without_hints.contains("replaced by retrieval commands"));
    assert!(!without_hints.contains("Retrieve the complete named schema"));
    assert!(!without_hints.contains("Read this schema directly"));
    assert!(without_hints.contains("## Root\\#/properties/selected"));
    assert!(without_hints.contains(
        "| `Root.selected` | array<ref Tag> | Yes | Chosen tags; Omitted nested expansion at schema depth 1. |"
    ));
    assert!(without_hints.contains("Root metadata"));
}

#[test]
fn no_hints_stderr_omission_summary_drops_command() {
    let base = [
        SCHEMA_SELECTION,
        "--operation-id",
        "GetRoot",
        "--detail",
        "full",
        "--include-schemas",
        "--schema-depth",
        "3",
        "--no-report",
    ];
    let (code, _, with_err) = run(&base);
    assert_eq!(code, 0);
    let mut args = base.to_vec();
    args.push("--no-retrieval-hints");
    let (code, _, without_err) = run(&args);
    assert_eq!(code, 0);
    assert!(!with_err.is_empty());
    assert!(!without_err.is_empty());
    assert!(
        with_err.contains(
            "; retrieve full detail: vimanam 'tests/fixtures/schema_selection_oas3.json'"
        )
    );
    assert!(!without_err.contains("; retrieve full detail:"));
    assert!(!without_err.contains("vimanam '"));
    let stripped: String = with_err
        .lines()
        .map(|line| {
            line.split_once("; retrieve full detail:")
                .map(|(head, _)| head)
                .unwrap_or(line)
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    assert_eq!(without_err, stripped);
}

fn assert_read_costs(directory: &Path, files: &BTreeMap<PathBuf, String>) {
    let mut checked = 0;
    for (path, text) in files
        .iter()
        .filter(|(path, _)| path.extension().is_some_and(|ext| ext == "md"))
    {
        for line in text
            .lines()
            .filter(|line| line.starts_with("- [") && line.ends_with(" tokens"))
        {
            let target = line.split("](").nth(1).unwrap().split(')').next().unwrap();
            let expected: usize = line
                .rsplit('~')
                .next()
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
                .parse()
                .unwrap();
            let contents =
                fs::read_to_string(directory.join(path.parent().unwrap()).join(target)).unwrap();
            assert_eq!(
                expected,
                contents.chars().count().div_ceil(4),
                "cost in {} for {target}",
                path.display()
            );
            checked += 1;
        }
    }
    assert!(checked > 5);
}

#[test]
fn no_hints_split_modes_and_skill() {
    for (mode, value) in [
        ("--split", "service"),
        ("--split", "tag"),
        ("--split", "endpoint"),
        ("--output-mode", "skill"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("out");
        let mut args = vec![SCHEMA_SELECTION];
        args.extend([mode, value]);
        args.extend([
            "--operation-id",
            "GetRoot",
            "--detail",
            "full",
            "--include-schemas",
            "--schema-depth",
            "3",
            "--no-retrieval-hints",
            "--no-report",
            "-o",
        ]);
        let out = output.to_str().unwrap();
        args.push(out);
        let (code, stdout, stderr) = run(&args);
        assert_eq!(code, 0, "{mode} {value}: {stderr}");
        assert!(stdout.is_empty());
        assert_no_hints(&stderr, "split/skill stderr");
        let files = text_tree(&output);
        assert!(files.contains_key(Path::new(".vimanam-manifest.json")));
        assert!(files.contains_key(Path::new("index.md")));
        let all = files.values().cloned().collect::<Vec<_>>().join("\n");
        assert_no_hints(&all, &format!("{mode} {value} tree"));
        let detail_pages: Vec<&String> = files
            .iter()
            .filter(|(path, _)| {
                let detail_prefix = match mode {
                    "--output-mode" => "endpoints",
                    _ if value == "service" => "services",
                    _ if value == "tag" => "tags",
                    _ => "endpoints",
                };
                path.starts_with(detail_prefix)
                    && path.file_name().is_some_and(|name| name != "index.md")
            })
            .map(|(_, text)| text)
            .collect();
        assert!(!detail_pages.is_empty(), "{mode} {value}");
        for page in detail_pages {
            assert!(
                page.contains("> This page omits "),
                "{mode} {value}: missing structural page notice: {page}"
            );
        }
        let schema_pages: Vec<&String> = files
            .iter()
            .filter(|(path, _)| {
                path.starts_with("schemas")
                    && path.file_name().is_some_and(|name| name != "index.md")
            })
            .map(|(_, text)| text)
            .collect();
        assert!(!schema_pages.is_empty(), "{mode} {value}: schema pages");
        for page in &schema_pages {
            assert!(
                page.contains(
                    "> Referenced schema details are in the linked schema files; they are omitted from this page.\n"
                ),
                "{mode} {value}: site-L footer missing"
            );
            assert!(!page.contains("Read this schema directly"));
        }
        if mode == "--output-mode" {
            assert!(files.contains_key(Path::new("SKILL.md")));
            assert!(files.contains_key(Path::new("endpoints/index.md")));
            assert!(files.contains_key(Path::new("schemas/index.md")));
            assert!(files.contains_key(Path::new("services/index.md")));
            let skill = &files[Path::new("SKILL.md")];
            assert!(skill.contains("Reduced-detail pages explain omissions."));
            assert!(!skill.contains("give a command to retrieve"));
            assert_read_costs(&output, &files);
        }
    }

    // Filtered skill: site-I absence notice and site-J filter notice keep their
    // first sentences only; no hints anywhere.
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("filtered");
    let (code, _, stderr) = run(&[
        SCHEMA_REFS,
        "--output-mode",
        "skill",
        "--operation-id",
        "Pets_CreatePet",
        "--detail",
        "summary",
        "--no-retrieval-hints",
        "--no-report",
        "-o",
        output.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{stderr}");
    assert_no_hints(&stderr, "filtered skill stderr");
    let files = text_tree(&output);
    let skill = &files[Path::new("SKILL.md")];
    assert!(skill.contains(
        "> Filters/selectors omitted 1 operations from this tree; they remain in the spec.\n"
    ));
    assert!(!skill.contains("Retrieve all operations without filters"));
    let schemas = &files[Path::new("schemas/index.md")];
    assert!(schemas.contains(
        "Schema tables are absent under these options or no component schemas were reached. Absence here does not mean the spec has no schemas.\n"
    ));
    assert!(!schemas.contains("Retrieve full schema documentation"));
    let all = files.values().cloned().collect::<Vec<_>>().join("\n");
    assert_no_hints(&all, "filtered skill tree");
    assert_read_costs(&output, &files);
}

#[test]
fn no_hints_graphql_and_protobuf_render() {
    let (code, out, err) = run(&[
        GRAPHQL,
        "--operation",
        "QUERY Query.launchesPastResult",
        "--detail",
        "full",
        "--include-schemas",
        "--schema-depth",
        "1",
        "--no-retrieval-hints",
        "--no-report",
    ]);
    assert_eq!(code, 0, "{err}");
    assert_no_hints(&out, "graphql no-hints");
    assert_no_hints(&err, "graphql stderr");
    assert!(out.contains("Omitted nested expansion at schema depth 1."));
    assert!(out.contains("#### Request Schema"));

    // Directory SDL input.
    let dir = tempfile::tempdir().unwrap();
    let gql = dir.path().join("gql");
    fs::create_dir_all(gql.join("sub")).unwrap();
    fs::write(
        gql.join("sub/types.graphql"),
        "type Query { q(t: T): T }\ninput T { v: Int }\n",
    )
    .unwrap();
    let (code, out, err) = run(&[
        gql.to_str().unwrap(),
        "--operation-id",
        "Query.q",
        "--detail",
        "full",
        "--include-schemas",
        "--schema-depth",
        "1",
        "--no-retrieval-hints",
        "--no-report",
    ]);
    assert_eq!(code, 0, "{err}");
    assert_no_hints(&out, "graphql dir no-hints");
    assert_no_hints(&err, "graphql dir stderr");
    assert!(out.contains("Omitted nested expansion at schema depth 1."));

    // Protobuf with import root.
    let (code, out, err) = run(&[
        PROTO,
        "-I",
        PROTO_INCLUDE,
        "--detail",
        "full",
        "--include-schemas",
        "--schema-depth",
        "0",
        "--no-retrieval-hints",
        "--no-report",
    ]);
    assert_eq!(code, 0, "{err}");
    assert_no_hints(&out, "protobuf no-hints");
    assert_no_hints(&err, "protobuf stderr");
    assert!(out.contains("Omitted nested expansion at schema depth 0."));
    assert!(out.contains("grpc.health.v1.HealthCheckRequest"));
    assert!(!out.contains("-I "));
}

#[test]
fn no_path_leak_under_no_hints() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let spec = copy_fixture(&root, SCHEMA_SELECTION, "spec.json");
    let dup = graphql_file_checkout(&root.join("gqlfile"));
    let gql_dir = graphql_dir_checkout(&root.join("gqldir"));
    let abs = |path: &Path| path.to_string_lossy().into_owned();

    let check_abs = |stdout: &str, stderr: &str, path: &Path, context: &str| {
        let path = abs(path);
        assert!(
            !stdout.contains(&path),
            "{context} stdout leaked {path}: {stdout}"
        );
        assert!(
            !stderr.contains(&path),
            "{context} stderr leaked {path}: {stderr}"
        );
    };

    // Single-file, split, skill (OpenAPI).
    let spec_arg = abs(&spec);
    let (code, out, err) = run(&[
        &spec_arg,
        "--operation-id",
        "GetRoot",
        "--detail",
        "full",
        "--include-schemas",
        "--schema-depth",
        "3",
        "--no-retrieval-hints",
        "--no-report",
    ]);
    assert_eq!(code, 0, "{err}");
    check_abs(&out, &err, &spec, "single-file");
    assert!(!out.contains("spec.json"));
    assert!(!err.contains("spec.json"));

    let split = root.join("split_out");
    let (code, out, err) = run(&[
        &spec_arg,
        "--split",
        "service",
        "--detail",
        "full",
        "--include-schemas",
        "--schema-depth",
        "3",
        "--no-retrieval-hints",
        "--no-report",
        "-o",
        split.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{err}");
    check_abs(&out, &err, &spec, "split");
    for text in text_tree(&split).values() {
        assert!(!text.contains(&spec_arg), "split file leaked path");
        assert!(!text.contains("spec.json"), "split file leaked name");
    }

    let skill = root.join("skill_out");
    let (code, out, err) = run(&[
        &spec_arg,
        "--output-mode",
        "skill",
        "--operation-id",
        "GetRoot",
        "--detail",
        "full",
        "--include-schemas",
        "--schema-depth",
        "3",
        "--no-retrieval-hints",
        "--no-report",
        "-o",
        skill.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{err}");
    check_abs(&out, &err, &spec, "skill");
    for text in text_tree(&skill).values() {
        assert!(!text.contains(&spec_arg), "skill file leaked path");
        assert!(!text.contains("spec.json"), "skill file leaked name");
    }

    // GraphQL single file and directory: relative labels are path-free; the
    // checkout path must not appear anywhere.
    let dup_arg = abs(&dup);
    let (code, out, err) = run(&[&dup_arg, "--no-retrieval-hints", "--no-report"]);
    assert_eq!(code, 0, "{err}");
    check_abs(&out, &err, &dup, "graphql file");
    assert!(err.contains("in dup.graphql"), "{err}");

    let gql_dir_arg = abs(&gql_dir);
    let (code, out, err) = run(&[&gql_dir_arg, "--no-retrieval-hints", "--no-report"]);
    assert_eq!(code, 0, "{err}");
    check_abs(&out, &err, &gql_dir, "graphql dir");
    assert!(err.contains("in sub/dup.graphql"), "{err}");
}

fn run_owned(args: &[String]) -> (i32, String, String) {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run(&refs)
}

fn run_owned_in(cwd: &Path, args: &[String]) -> (i32, String, String) {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_in(Some(cwd), &refs)
}

fn assert_tree_identical(a: &Path, b: &Path) {
    let left = tree(a);
    let right = tree(b);
    assert_eq!(
        left.keys().collect::<Vec<_>>(),
        right.keys().collect::<Vec<_>>()
    );
    assert_eq!(left, right);
}

#[test]
fn source_label_identical_across_checkouts_single_file() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("checkoutA");
    let b = t.path().join("checkoutB");
    let pa = copy_fixture(&a, SCHEMA_SELECTION, "api.json");
    let pb = copy_fixture(&b, SCHEMA_SELECTION, "api.json");
    let args = |p: &Path| {
        vec![
            p.to_str().unwrap().to_string(),
            "--operation-id".into(),
            "GetRoot".into(),
            "--detail".into(),
            "full".into(),
            "--include-schemas".into(),
            "--schema-depth".into(),
            "3".into(),
            "--source-label".into(),
            "api".into(),
            "--no-report".into(),
        ]
    };
    let (ca, out_a, err_a) = run_owned(&args(&pa));
    let (cb, out_b, err_b) = run_owned(&args(&pb));
    assert_eq!((ca, cb), (0, 0));
    assert_eq!(out_a, out_b);
    assert_eq!(err_a, err_b);
    assert!(out_a.contains("vimanam 'api' --schema 'Tag' --schema-depth 3 --no-report"));
    assert!(err_a.contains("vimanam 'api' --schema"));
    assert!(!out_a.contains("checkoutA") && !err_a.contains("checkoutA"));
}

#[test]
fn source_label_identical_across_checkouts_selection() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("checkoutA");
    let b = t.path().join("checkoutB");
    let pa = copy_fixture(&a, SCHEMA_SELECTION, "api.json");
    let pb = copy_fixture(&b, SCHEMA_SELECTION, "api.json");
    let args = |p: &Path| {
        vec![
            p.to_str().unwrap().to_string(),
            "--schema-field".into(),
            "Root#/properties/selected".into(),
            "--schema-depth".into(),
            "1".into(),
            "--source-label".into(),
            "api".into(),
            "--no-report".into(),
        ]
    };
    let (ca, out_a, err_a) = run_owned(&args(&pa));
    let (cb, out_b, err_b) = run_owned(&args(&pb));
    assert_eq!((ca, cb), (0, 0));
    assert_eq!(out_a, out_b);
    assert_eq!(err_a, err_b);
    assert!(out_a.contains("vimanam 'api' --schema 'Root' --no-report"));
    assert!(!out_a.contains("checkoutA") && !err_a.contains("checkoutA"));
}

#[test]
fn source_label_identical_across_checkouts_split() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("checkoutA");
    let b = t.path().join("checkoutB");
    let pa = copy_fixture(&a, SCHEMA_SELECTION, "api.json");
    let pb = copy_fixture(&b, SCHEMA_SELECTION, "api.json");
    let out_a_dir = a.join("out");
    let out_b_dir = b.join("out");
    let args = |p: &Path, out: &Path| {
        vec![
            p.to_str().unwrap().to_string(),
            "--split".into(),
            "service".into(),
            "--detail".into(),
            "full".into(),
            "--include-schemas".into(),
            "--schema-depth".into(),
            "3".into(),
            "--source-label".into(),
            "api".into(),
            "--no-report".into(),
            "-o".into(),
            out.to_str().unwrap().to_string(),
        ]
    };
    let (ca, out_a, err_a) = run_owned(&args(&pa, &out_a_dir));
    let (cb, out_b, err_b) = run_owned(&args(&pb, &out_b_dir));
    assert_eq!((ca, cb), (0, 0));
    assert_eq!(out_a, out_b);
    assert_eq!(err_a, err_b);
    assert_tree_identical(&out_a_dir, &out_b_dir);
    let files = text_tree(&out_a_dir);
    let all = files.values().cloned().collect::<Vec<_>>().join("\n");
    assert!(all.contains("vimanam 'api' --split service"));
    assert!(!all.contains("checkoutA") && !all.contains("checkoutB"));
    let manifest = &files[Path::new(".vimanam-manifest.json")];
    assert!(!manifest.contains("checkoutA") && !manifest.contains("checkoutB"));
}

#[test]
fn source_label_identical_across_checkouts_skill() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("checkoutA");
    let b = t.path().join("checkoutB");
    let pa = copy_fixture(&a, SCHEMA_SELECTION, "api.json");
    let pb = copy_fixture(&b, SCHEMA_SELECTION, "api.json");
    let out_a_dir = a.join("skill");
    let out_b_dir = b.join("skill");
    let args = |p: &Path, out: &Path| {
        vec![
            p.to_str().unwrap().to_string(),
            "--output-mode".into(),
            "skill".into(),
            "--operation-id".into(),
            "GetRoot".into(),
            "--detail".into(),
            "full".into(),
            "--include-schemas".into(),
            "--schema-depth".into(),
            "3".into(),
            "--source-label".into(),
            "api".into(),
            "--no-report".into(),
            "-o".into(),
            out.to_str().unwrap().to_string(),
        ]
    };
    let (ca, out_a, err_a) = run_owned(&args(&pa, &out_a_dir));
    let (cb, out_b, err_b) = run_owned(&args(&pb, &out_b_dir));
    assert_eq!((ca, cb), (0, 0));
    assert_eq!(out_a, out_b);
    assert_eq!(err_a, err_b);
    assert_tree_identical(&out_a_dir, &out_b_dir);
    let files = text_tree(&out_a_dir);
    let all = files.values().cloned().collect::<Vec<_>>().join("\n");
    assert!(all.contains("vimanam 'api' --split endpoint"));
    assert!(!all.contains("checkoutA") && !all.contains("checkoutB"));
    assert!(files.contains_key(Path::new(".vimanam-manifest.json")));
}

#[test]
fn source_label_identical_across_checkouts_protobuf() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("checkoutA");
    let b = t.path().join("checkoutB");
    let pa = proto_checkout(&a);
    let pb = proto_checkout(&b);
    let args = |p: &Path| {
        vec![
            p.to_str().unwrap().to_string(),
            "-I".into(),
            "vendor/protos".into(),
            "--detail".into(),
            "full".into(),
            "--include-schemas".into(),
            "--schema-depth".into(),
            "0".into(),
            "--source-label".into(),
            "api".into(),
            "--no-report".into(),
        ]
    };
    let (ca, out_a, err_a) = run_owned_in(&a, &args(&pa));
    let (cb, out_b, err_b) = run_owned_in(&b, &args(&pb));
    assert_eq!((ca, cb), (0, 0));
    assert_eq!(out_a, out_b);
    assert_eq!(err_a, err_b);
    assert!(out_a.contains("vimanam 'api' -I 'vendor/protos'"));
    assert!(err_a.contains("vimanam 'api' -I 'vendor/protos'"));
    assert!(!out_a.contains("checkoutA") && !err_a.contains("checkoutA"));
}

#[test]
fn source_label_identical_across_checkouts_graphql_file() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("checkoutA");
    let b = t.path().join("checkoutB");
    let pa = graphql_file_checkout(&a);
    let pb = graphql_file_checkout(&b);
    let args = |p: &Path| {
        vec![
            p.to_str().unwrap().to_string(),
            "--source-label".into(),
            "api".into(),
            "--no-report".into(),
        ]
    };
    let (ca, out_a, err_a) = run_owned(&args(&pa));
    let (cb, out_b, err_b) = run_owned(&args(&pb));
    assert_eq!((ca, cb), (0, 0));
    assert_eq!(out_a, out_b);
    assert_eq!(err_a, err_b);
    assert!(
        err_a.contains("in api (2 identical definitions)"),
        "{err_a}"
    );
    assert!(!out_a.contains("checkoutA") && !err_a.contains("checkoutA"));
}

#[test]
fn source_label_identical_across_checkouts_graphql_dir() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("checkoutA");
    let b = t.path().join("checkoutB");
    let pa = graphql_dir_checkout(&a);
    let pb = graphql_dir_checkout(&b);
    let args = |p: &Path| {
        vec![
            p.to_str().unwrap().to_string(),
            "--source-label".into(),
            "api".into(),
            "--no-report".into(),
        ]
    };
    let (ca, out_a, err_a) = run_owned(&args(&pa));
    let (cb, out_b, err_b) = run_owned(&args(&pb));
    assert_eq!((ca, cb), (0, 0));
    assert_eq!(out_a, out_b);
    assert_eq!(err_a, err_b);
    assert!(
        err_a.contains("in api/sub/dup.graphql (2 identical definitions)"),
        "{err_a}"
    );
    assert!(!out_a.contains("checkoutA") && !err_a.contains("checkoutA"));
}

#[test]
fn source_label_stats_and_costs_checkout_independent() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("checkoutA");
    let b = t.path().join("checkoutB");
    let pa = copy_fixture(&a, SCHEMA_SELECTION, "api.json");
    let pb = copy_fixture(&b, SCHEMA_SELECTION, "api.json");
    for mode in ["--stats", "--costs"] {
        let args = |p: &Path| {
            vec![
                p.to_str().unwrap().to_string(),
                mode.into(),
                "--operation-id".into(),
                "GetRoot".into(),
                "--detail".into(),
                "full".into(),
                "--include-schemas".into(),
                "--schema-depth".into(),
                "2".into(),
                "--source-label".into(),
                "api".into(),
            ]
        };
        let (ca, out_a, err_a) = run_owned(&args(&pa));
        let (cb, out_b, err_b) = run_owned(&args(&pb));
        assert_eq!((ca, cb), (0, 0), "{mode}: {err_a} / {err_b}");
        assert_eq!(out_a, out_b, "{mode}");
        assert_eq!(err_a, err_b, "{mode}");
        assert!(
            !out_a.contains("checkoutA") && !err_a.contains("checkoutA"),
            "{mode}"
        );
    }
}

#[test]
fn source_label_proto_extension_decoupled_from_label() {
    // `.proto` input with a label lacking `.proto`: -I at all three call sites.
    let (code, out, err) = run(&[
        PROTO,
        "-I",
        PROTO_INCLUDE,
        "--detail",
        "full",
        "--include-schemas",
        "--schema-depth",
        "0",
        "--source-label",
        "api",
        "--no-report",
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("vimanam 'api' -I 'tests/fixtures/protobuf' --schema 'grpc.health.v1.HealthCheckRequest'"),
        "{out}"
    );
    assert!(
        err.contains("vimanam 'api' -I 'tests/fixtures/protobuf'"),
        "{err}"
    );

    let (code, out, err) = run(&[
        PROTO,
        "-I",
        PROTO_INCLUDE,
        "--schema",
        "grpc.health.v1.HealthCheckRequest",
        "--source-label",
        "api",
        "--no-report",
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains(
            "vimanam 'api' -I 'tests/fixtures/protobuf' --schema 'grpc.health.v1.HealthCheckRequest' --no-report"
        ),
        "{out}"
    );

    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("split");
    let (code, _, err) = run(&[
        PROTO,
        "-I",
        PROTO_INCLUDE,
        "--split",
        "endpoint",
        "--detail",
        "summary",
        "--source-label",
        "api",
        "--no-report",
        "-o",
        output.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{err}");
    let files = text_tree(&output);
    let all = files.values().cloned().collect::<Vec<_>>().join("\n");
    assert!(
        all.contains("vimanam 'api' -I 'tests/fixtures/protobuf' --split endpoint"),
        "{all}"
    );

    // Non-proto input with a `.proto`-suffixed label: no -I flags.
    let (code, out, err) = run(&[
        SCHEMA_SELECTION,
        "-I",
        PROTO_INCLUDE,
        "--operation-id",
        "GetRoot",
        "--detail",
        "full",
        "--include-schemas",
        "--schema-depth",
        "2",
        "--source-label",
        "api.proto",
        "--no-report",
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("vimanam 'api.proto' --schema 'Root'"), "{out}");
    assert!(!out.contains("-I "), "{out}");
    assert!(err.contains("vimanam 'api.proto' --schema"), "{err}");
    assert!(!err.contains("-I "), "{err}");
}

#[test]
fn proto_site_g_schema_pages_omit_import_roots() {
    let dir = tempfile::tempdir().unwrap();
    let run_split = |name: &str, extra: &[&str]| -> BTreeMap<PathBuf, String> {
        let output = dir.path().join(name);
        let mut args = vec![
            PROTO,
            "-I",
            PROTO_INCLUDE,
            "--split",
            "endpoint",
            "--detail",
            "full",
            "--include-schemas",
            "--no-report",
            "-o",
        ];
        let out = output.to_str().unwrap();
        args.push(out);
        args.extend(extra);
        let (code, _, err) = run(&args);
        assert_eq!(code, 0, "{name}: {err}");
        text_tree(&output)
    };

    let default = run_split("default", &[]);
    let endpoint_pages: Vec<&String> = default
        .iter()
        .filter(|(p, _)| p.starts_with("endpoints"))
        .map(|(_, t)| t)
        .collect();
    assert!(!endpoint_pages.is_empty());
    for page in endpoint_pages {
        assert!(page.contains("-I 'tests/fixtures/protobuf'"), "{page}");
    }
    let schema_pages: Vec<&String> = default
        .iter()
        .filter(|(p, _)| p.starts_with("schemas"))
        .map(|(_, t)| t)
        .collect();
    assert!(!schema_pages.is_empty());
    for page in schema_pages {
        assert!(
            page.contains("vimanam 'tests/fixtures/protobuf/health-v1.20.0.proto' --schema"),
            "{page}"
        );
        assert!(!page.contains("-I "), "site G must omit -I: {page}");
    }

    let labeled = run_split("labeled", &["--source-label", "api"]);
    for (path, page) in &labeled {
        if path.starts_with("endpoints") {
            assert!(
                page.contains("vimanam 'api' -I 'tests/fixtures/protobuf'"),
                "{page}"
            );
        }
        if path.starts_with("schemas") {
            assert!(page.contains("vimanam 'api' --schema"), "{page}");
            assert!(!page.contains("-I "), "site G must omit -I: {page}");
        }
    }

    let no_hints = run_split("no-hints", &["--no-retrieval-hints"]);
    for (path, page) in &no_hints {
        assert_no_hints(page, path.to_str().unwrap());
        assert!(
            !page.contains("Read this schema directly"),
            "{}",
            path.display()
        );
    }
}

#[test]
fn source_label_rejects_absolute_proto_path_two_checkouts() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("checkoutA");
    let b = t.path().join("checkoutB");
    let pa = proto_checkout(&a);
    let pb = proto_checkout(&b);
    let out_a = a.join("out.md");
    let out_b = b.join("out.md");
    let args = |p: &Path, include: &Path, out: &Path| {
        vec![
            p.to_str().unwrap().to_string(),
            "--source-label".into(),
            "api".into(),
            "-I".into(),
            include.to_str().unwrap().to_string(),
            "-o".into(),
            out.to_str().unwrap().to_string(),
        ]
    };
    let (ca, out_a_stdout, err_a) = run_owned(&args(&pa, &a.join("vendor/protos"), &out_a));
    let (cb, out_b_stdout, err_b) = run_owned(&args(&pb, &b.join("vendor/protos"), &out_b));
    assert_eq!((ca, cb), (1, 1));
    assert!(out_a_stdout.is_empty() && out_b_stdout.is_empty());
    assert!(!out_a.exists() && !out_b.exists());
    assert_eq!(err_a, err_b);
    assert!(
        err_a.contains(
            "--source-label cannot be combined with an absolute --proto-path value; pass a repository-relative -I path or drop --source-label"
        ),
        "{err_a}"
    );
    assert!(!err_a.contains("checkoutA") && !err_a.contains("checkoutB"));
    assert!(!err_a.contains("vendor/protos"));
}

#[test]
fn source_label_used_in_stderr_summaries() {
    let (code, out, err) = run(&[
        SCHEMA_SELECTION,
        "--operation-id",
        "GetRoot",
        "--detail",
        "full",
        "--include-schemas",
        "--schema-depth",
        "3",
        "--source-label",
        "api",
        "--no-report",
    ]);
    assert_eq!(code, 0);
    assert!(
        out.contains("vimanam 'api' --schema 'Tag' --schema-depth 3 --no-report"),
        "{out}"
    );
    assert!(
        err.contains(
            "retrieve full detail: vimanam 'api' --schema 'Tag' --schema-depth 3 --no-report"
        ),
        "{err}"
    );
    assert!(!out.contains(SCHEMA_SELECTION));
    assert!(!err.contains(SCHEMA_SELECTION));
}

#[test]
fn source_label_escaping_matrix_and_clap_round_trip() {
    use clap::Parser;
    let accepted = [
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
    ];
    for label in accepted {
        let quoted = quote_shell(label);
        let (code, out, err) = run(&[
            SCHEMA_SELECTION,
            "--schema",
            "Root",
            "--source-label",
            label,
            "--no-report",
        ]);
        assert_eq!(code, 0, "{label:?}: {err}");
        let expected = format!("```sh\nvimanam {quoted} --schema 'Root' --no-report\n```\n");
        assert!(out.contains(&expected), "{label:?}: {out}");
        let cli = vimanam::cli::Cli::try_parse_from(["vimanam", label, "--no-report"])
            .unwrap_or_else(|e| panic!("{label:?}: {e}"));
        assert_eq!(cli.input, Some(PathBuf::from(label)), "{label:?}");
    }

    // Table cells escape `|`; fenced blocks and stderr keep quote_shell.
    let (code, out, err) = run(&[
        SCHEMA_SELECTION,
        "--operation-id",
        "GetRoot",
        "--detail",
        "full",
        "--include-schemas",
        "--schema-depth",
        "3",
        "--source-label",
        "a|b",
        "--no-report",
    ]);
    assert_eq!(code, 0);
    assert!(
        out.contains("vimanam 'a\\|b' --schema 'Tag' --schema-depth 3 --no-report"),
        "{out}"
    );
    assert!(
        err.contains("retrieve full detail: vimanam 'a|b' --schema 'Tag'"),
        "{err}"
    );
    assert!(!err.contains("a\\|b"));

    // A split tree keeps fenced blocks well-formed with quotes/metacharacters.
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("split");
    let (code, _, err) = run(&[
        SCHEMA_SELECTION,
        "--split",
        "service",
        "--detail",
        "summary",
        "--source-label",
        "my docs/'v1'",
        "--no-report",
        "-o",
        output.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{err}");
    let files = text_tree(&output);
    let all = files.values().cloned().collect::<Vec<_>>().join("\n");
    assert!(
        all.contains("```sh\nvimanam 'my docs/'\\''v1'\\''' --split service -o ./vimanam-full"),
        "{all}"
    );
    assert!(all.contains("\n```\n"), "{all}");
}

#[test]
fn source_label_rejects_empty_whitespace_control_and_leading_dash() {
    let dir = tempfile::tempdir().unwrap();
    let bad = [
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
    ];
    for (index, label) in bad.iter().enumerate() {
        let out = dir.path().join(format!("out_{index}.md"));
        let attached = format!("--source-label={label}");
        let (code, stdout, stderr) =
            run(&[SCHEMA_SELECTION, &attached, "-o", out.to_str().unwrap()]);
        assert_eq!(code, 2, "{label:?}: {stderr}");
        assert!(stdout.is_empty(), "{label:?}");
        assert!(stderr.contains("--source-label"), "{label:?}: {stderr}");
        assert!(!out.exists(), "{label:?} created output");
    }
    // Space form with a leading-dash value is a clap usage error too.
    let out = dir.path().join("space_form.md");
    let (code, stdout, stderr) = run(&[
        SCHEMA_SELECTION,
        "--source-label",
        "-x",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stdout.is_empty());
    assert!(!out.exists());
}

#[test]
fn no_hints_conflicts_with_source_label() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.md");
    let (code, stdout, stderr) = run(&[
        SCHEMA_SELECTION,
        "--no-retrieval-hints",
        "--source-label",
        "api",
        "--no-report",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stdout.is_empty());
    assert!(stderr.contains("cannot be used with"), "{stderr}");
    assert!(!out.exists());
}

#[test]
fn surface_rejects_retrieval_hint_flags() {
    let dir = tempfile::tempdir().unwrap();
    for flags in [vec!["--no-retrieval-hints"], vec!["--source-label", "api"]] {
        let out = dir.path().join("surface.json");
        let mut args = vec!["surface", OAS3];
        args.extend(flags.iter().copied());
        args.extend(["-o", out.to_str().unwrap()]);
        let (code, stdout, stderr) = run(&args);
        assert_eq!(code, 1, "{flags:?}: {stderr}");
        assert!(stdout_empty(&stdout), "{flags:?}");
        assert!(stderr.contains("Markdown-only"), "{flags:?}: {stderr}");
        assert!(stderr.contains(flags[0]), "{flags:?}: {stderr}");
        assert!(!out.exists(), "{flags:?} created output");

        // Flags before `surface` remain clap conflicts (exit 2).
        let mut pre = flags.clone();
        pre.push("surface");
        pre.push(OAS3);
        let (code, _, stderr) = run(&pre);
        assert_eq!(code, 2, "{flags:?} before surface: {stderr}");
        assert!(
            stderr.contains("cannot be used with"),
            "{flags:?}: {stderr}"
        );
    }
}

fn stdout_empty(stdout: &str) -> bool {
    stdout.is_empty()
}

#[test]
fn manifest_allows_regeneration_when_hints_or_label_change() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().canonicalize().unwrap();
    let skill_args = |label: Option<&str>, no_hints: bool, out: &Path| {
        let mut args = vec![
            SCHEMA_SELECTION.to_string(),
            "--output-mode".into(),
            "skill".into(),
            "--operation-id".into(),
            "GetRoot".into(),
            "--detail".into(),
            "full".into(),
            "--include-schemas".into(),
            "--schema-depth".into(),
            "3".into(),
            "--no-report".into(),
            "-o".into(),
            out.to_str().unwrap().to_string(),
        ];
        if let Some(label) = label {
            args.extend(["--source-label".into(), label.into()]);
        }
        if no_hints {
            args.push("--no-retrieval-hints".into());
        }
        args
    };

    // Toggle hints over an unedited tree.
    let dir_a = root.join("a");
    let (code, _, err) = run_owned(&skill_args(None, false, &dir_a));
    assert_eq!(code, 0, "{err}");
    let before = tree(&dir_a);
    let api_md = dir_a.join("api.md");
    let marker = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    fs::File::options()
        .write(true)
        .open(&api_md)
        .unwrap()
        .set_modified(marker)
        .unwrap();
    let (code, _, err) = run_owned(&skill_args(None, true, &dir_a));
    assert_eq!(code, 0, "{err}");
    let after = tree(&dir_a);
    assert_ne!(before, after);
    let fresh_no_hints = root.join("fresh_no_hints");
    let (code, _, err) = run_owned(&skill_args(None, true, &fresh_no_hints));
    assert_eq!(code, 0, "{err}");
    assert_eq!(after, tree(&fresh_no_hints));
    assert_eq!(
        fs::metadata(&api_md).unwrap().modified().unwrap(),
        marker,
        "unchanged api.md mtime must be preserved"
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&after[Path::new(".vimanam-manifest.json")]).unwrap();
    assert!(manifest["files"]["index.md"].is_string());

    // Change the source label over an unedited tree.
    let dir_b = root.join("b");
    let (code, _, err) = run_owned(&skill_args(Some("api"), false, &dir_b));
    assert_eq!(code, 0, "{err}");
    let before_b = tree(&dir_b);
    let api_md_b = dir_b.join("api.md");
    fs::File::options()
        .write(true)
        .open(&api_md_b)
        .unwrap()
        .set_modified(marker)
        .unwrap();
    let (code, _, err) = run_owned(&skill_args(Some("other"), false, &dir_b));
    assert_eq!(code, 0, "{err}");
    let after_b = tree(&dir_b);
    assert_ne!(before_b, after_b);
    let fresh_other = root.join("fresh_other");
    let (code, _, err) = run_owned(&skill_args(Some("other"), false, &fresh_other));
    assert_eq!(code, 0, "{err}");
    assert_eq!(after_b, tree(&fresh_other));
    assert_eq!(fs::metadata(&api_md_b).unwrap().modified().unwrap(), marker);
}

#[test]
fn manifest_refuses_edited_file_when_hints_change() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().canonicalize().unwrap();
    let skill_args = |label: Option<&str>, no_hints: bool, out: &Path| {
        let mut args = vec![
            SCHEMA_SELECTION.to_string(),
            "--output-mode".into(),
            "skill".into(),
            "--operation-id".into(),
            "GetRoot".into(),
            "--detail".into(),
            "full".into(),
            "--include-schemas".into(),
            "--schema-depth".into(),
            "3".into(),
            "--no-report".into(),
            "-o".into(),
            out.to_str().unwrap().to_string(),
        ];
        if let Some(label) = label {
            args.extend(["--source-label".into(), label.into()]);
        }
        if no_hints {
            args.push("--no-retrieval-hints".into());
        }
        args
    };

    // Edit then toggle hints.
    let dir_a = root.join("a");
    let (code, _, err) = run_owned(&skill_args(None, false, &dir_a));
    assert_eq!(code, 0, "{err}");
    let edited_a = dir_a.join("endpoints/index.md");
    fs::write(
        &edited_a,
        format!("{}\nEDITED\n", fs::read_to_string(&edited_a).unwrap()),
    )
    .unwrap();
    let (code, _, err) = run_owned(&skill_args(None, true, &dir_a));
    assert_eq!(code, 1);
    assert!(
        err.contains("Refusing to overwrite edited generated file"),
        "{err}"
    );
    assert!(fs::read_to_string(&edited_a).unwrap().contains("EDITED"));

    // Edit then change the source label.
    let dir_b = root.join("b");
    let (code, _, err) = run_owned(&skill_args(Some("api"), false, &dir_b));
    assert_eq!(code, 0, "{err}");
    let edited_b = dir_b.join("endpoints/index.md");
    fs::write(
        &edited_b,
        format!("{}\nEDITED\n", fs::read_to_string(&edited_b).unwrap()),
    )
    .unwrap();
    let (code, _, err) = run_owned(&skill_args(Some("other"), false, &dir_b));
    assert_eq!(code, 1);
    assert!(
        err.contains("Refusing to overwrite edited generated file"),
        "{err}"
    );
    assert!(fs::read_to_string(&edited_b).unwrap().contains("EDITED"));
}

#[test]
fn plain_default_conversion_flags_are_noops() {
    let (code, baseline, err) = run(&[OAS3, "--no-report"]);
    assert_eq!(code, 0);
    assert!(err.is_empty());
    for extra in [vec!["--no-retrieval-hints"], vec!["--source-label", "api"]] {
        let mut args = vec![OAS3, "--no-report"];
        args.extend(extra.iter().copied());
        let (code, out, err) = run(&args);
        assert_eq!(code, 0);
        assert!(err.is_empty());
        assert_eq!(out, baseline, "{extra:?}");
    }
}
