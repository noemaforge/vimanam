use crate::common::{OAS3, vimanam, write_spec};
use serde_json::{Value, json};
use std::fs;

fn surface_output(args: &[&str]) -> std::process::Output {
    vimanam().arg("surface").args(args).output().unwrap()
}

fn sha256_hex(bytes: &[u8]) -> String {
    vimanam::diff::json::sha256_hex(bytes)
}

fn keys(value: &Value) -> Vec<String> {
    value
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>()
}

fn assert_contract_matches_self_diff(
    file: &str,
    extra_flags: &[&str],
    surface_args: &[&str],
) -> Value {
    let standalone = vimanam()
        .arg("surface")
        .arg(file)
        .args(extra_flags)
        .args(surface_args)
        .output()
        .unwrap();
    assert!(
        standalone.status.success(),
        "surface failed for {file}: {}",
        String::from_utf8_lossy(&standalone.stderr)
    );
    let diff = vimanam()
        .arg("diff")
        .arg(file)
        .arg(file)
        .args(extra_flags)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(
        diff.status.success(),
        "self-diff failed for {file}: {}",
        String::from_utf8_lossy(&diff.stderr)
    );
    let standalone: Value =
        serde_json::from_slice(&standalone.stdout).expect("standalone output is JSON");
    let diff: Value = serde_json::from_slice(&diff.stdout).expect("diff output is JSON");
    assert_eq!(
        standalone["contract"], diff["new"]["contract"],
        "{file}: contract value differs from self-diff .new.contract"
    );
    assert_eq!(
        serde_json::to_vec(&standalone["contract"]).unwrap(),
        serde_json::to_vec(&diff["new"]["contract"]).unwrap(),
        "{file}: compact contract bytes differ"
    );
    assert_eq!(
        serde_json::to_vec_pretty(&standalone["contract"]).unwrap(),
        serde_json::to_vec_pretty(&diff["new"]["contract"]).unwrap(),
        "{file}: pretty contract bytes differ"
    );
    assert_eq!(standalone["file_sha256"], diff["new"]["file_sha256"]);
    assert_eq!(standalone["schema_version"], 2);
    assert_eq!(diff["schema_version"], 2);
    assert_eq!(standalone["generator"], diff["generator"]);
    standalone
}

#[test]
fn openapi_json_yaml_and_31_surface_is_deterministic_and_matches_self_diff() {
    for fixture in [
        "tests/fixtures/petstore_oas2.json",
        "tests/fixtures/petstore_oas2.yaml",
        "tests/fixtures/petstore_oas3.json",
        "tests/fixtures/petstore_oas3.yaml",
        "tests/fixtures/openapi31_webhooks_shared.json",
    ] {
        let first = surface_output(&[fixture]);
        assert_eq!(
            first.status.code(),
            Some(0),
            "{fixture}: {}",
            String::from_utf8_lossy(&first.stderr)
        );
        assert!(
            first.stderr.is_empty(),
            "{fixture}: {}",
            String::from_utf8_lossy(&first.stderr)
        );
        let second = surface_output(&[fixture]);
        assert_eq!(first.stdout, second.stdout, "{fixture}: not deterministic");
        let value: Value = serde_json::from_slice(&first.stdout).unwrap();
        assert_eq!(
            keys(&value),
            ["schema_version", "generator", "file_sha256", "contract"]
        );
        assert_eq!(
            value["file_sha256"],
            sha256_hex(&fs::read(fixture).unwrap()),
            "{fixture}: hash must be raw file bytes"
        );
        assert_eq!(value["contract"]["format"], "openapi");
        assert_contract_matches_self_diff(fixture, &[], &[]);
    }
}

#[test]
fn protobuf_proto_and_descriptor_match_self_diff_and_run_without_protoc() {
    let proto = "tests/fixtures/protobuf/health-v1.20.0.proto";
    let pb = "tests/fixtures/protobuf/health-v1.20.0.pb";
    let value = assert_contract_matches_self_diff(proto, &["-I", "tests/fixtures/protobuf"], &[]);
    assert_eq!(value["contract"]["format"], "protobuf");
    assert_eq!(value["file_sha256"], sha256_hex(&fs::read(proto).unwrap()));

    let value = assert_contract_matches_self_diff(pb, &[], &[]);
    assert_eq!(value["contract"]["format"], "protobuf");
    assert_eq!(value["file_sha256"], sha256_hex(&fs::read(pb).unwrap()));
    let with_i = assert_contract_matches_self_diff(pb, &["-I", "tests/fixtures/protobuf"], &[]);
    assert_eq!(with_i, value, "-I must be ignored for descriptor sets");

    // Higher-root fixture: import only resolves from an explicit -I root.
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("src")).unwrap();
    fs::create_dir_all(dir.path().join("common")).unwrap();
    fs::write(
        dir.path().join("common/dep.proto"),
        "syntax = \"proto3\";\nmessage Dep { string value = 1; }\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("src/main.proto"),
        "syntax = \"proto3\";\nimport \"common/dep.proto\";\nservice S { rpc Call(Dep) returns (Dep); }\n",
    )
    .unwrap();
    let main = dir.path().join("src/main.proto");
    let main = main.to_str().unwrap();
    let root = dir.path().to_str().unwrap();
    let out = dir.path().join("out.json");
    let failed = vimanam()
        .arg("surface")
        .arg(main)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(failed.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(stderr.contains("Error:"), "{stderr}");
    assert!(
        stderr.contains("common/dep.proto") && stderr.contains("not found"),
        "{stderr}"
    );
    assert!(!out.exists(), "failed surface must not create -o");
    let value = assert_contract_matches_self_diff(main, &["-I", root], &[]);
    assert_eq!(value["contract"]["format"], "protobuf");
    assert_eq!(value["contract"]["entities"].as_array().unwrap().len(), 7);

    // Sibling import resolves without -I via the entry parent fallback.
    let sibling_dir = tempfile::tempdir().unwrap();
    fs::write(
        sibling_dir.path().join("dep.proto"),
        "syntax = \"proto3\";\nmessage Dep { string value = 1; }\n",
    )
    .unwrap();
    fs::write(
        sibling_dir.path().join("main.proto"),
        "syntax = \"proto3\";\nimport \"dep.proto\";\nservice S { rpc Call(Dep) returns (Dep); }\n",
    )
    .unwrap();
    let sibling = sibling_dir.path().join("main.proto");
    let value = assert_contract_matches_self_diff(sibling.to_str().unwrap(), &[], &[]);
    assert_eq!(value["contract"]["format"], "protobuf");

    // Pure-Rust compilation needs no external protoc on PATH.
    let empty_path = tempfile::tempdir().unwrap();
    let output = vimanam()
        .arg("surface")
        .arg(proto)
        .args(["-I", "tests/fixtures/protobuf"])
        .env("PATH", empty_path.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "surface .proto without protoc failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["contract"]["format"], "protobuf");
}

#[test]
fn graphql_sdl_introspection_and_directory_match_self_diff() {
    for fixture in [
        "tests/fixtures/graphql/spacex-land-64a7fa9.graphql",
        "tests/fixtures/graphql/spacex-land-64a7fa9.introspection.json",
    ] {
        let first = surface_output(&[fixture]);
        assert_eq!(
            first.status.code(),
            Some(0),
            "{fixture}: {}",
            String::from_utf8_lossy(&first.stderr)
        );
        let second = surface_output(&[fixture]);
        assert_eq!(first.stdout, second.stdout, "{fixture}: not deterministic");
        let value: Value = serde_json::from_slice(&first.stdout).unwrap();
        assert_eq!(value["contract"]["format"], "graphql");
        assert_eq!(
            value["file_sha256"],
            sha256_hex(&fs::read(fixture).unwrap())
        );
        assert_contract_matches_self_diff(fixture, &[], &[]);
    }

    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("sub")).unwrap();
    let a = "type Query { a: String }\n";
    let b = "type B { id: ID }\n";
    fs::write(dir.path().join("a.graphql"), a).unwrap();
    fs::write(dir.path().join("sub/b.graphql"), b).unwrap();
    let expected = format!("a.graphql\0{a}\0sub/b.graphql\0{b}\0");
    let value = assert_contract_matches_self_diff(dir.path().to_str().unwrap(), &[], &[]);
    assert_eq!(value["contract"]["format"], "graphql");
    assert_eq!(value["file_sha256"], sha256_hex(expected.as_bytes()));

    let intro_dir = tempfile::tempdir().unwrap();
    let intro_txt = intro_dir.path().join("intro.txt");
    fs::copy(
        "tests/fixtures/graphql/spacex-land-64a7fa9.introspection.json",
        &intro_txt,
    )
    .unwrap();
    let value = assert_contract_matches_self_diff(intro_txt.to_str().unwrap(), &[], &[]);
    assert_eq!(value["contract"]["format"], "graphql");
    assert_eq!(
        value["file_sha256"],
        sha256_hex(&fs::read(&intro_txt).unwrap())
    );

    let empty_dir = tempfile::tempdir().unwrap();
    let out = empty_dir.path().join("out.json");
    let output = vimanam()
        .arg("surface")
        .arg(empty_dir.path())
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("No .graphql or .graphqls files"),
        "{stderr}"
    );
    assert!(!out.exists());
}

fn extension_spec() -> Value {
    json!({
        "openapi": "3.0.3",
        "info": {"title": "Extension API", "version": "1.0.0"},
        "tags": [{"name": "Alpha"}, {"name": "Beta"}],
        "paths": {
            "/a": {"get": {
                "operationId": "a", "tags": ["Alpha"],
                "x-owner": "team-a", "x-tier": 1, "x-internal": false,
                "responses": {"200": {"description": "ok"}}
            }},
            "/b": {"get": {
                "operationId": "b", "tags": ["Beta"],
                "x-owner": "team-b", "x-tier": 2, "x-internal": true,
                "responses": {"200": {"description": "ok"}}
            }},
            "/c": {"post": {
                "operationId": "c", "tags": ["Alpha"],
                "x-owner": "team-a", "x-tier": 2, "x-internal": false,
                "responses": {"200": {"description": "ok"}}
            }}
        }
    })
}

fn operation_entities(contract: &Value) -> Vec<&Value> {
    contract["entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entity| entity["kind"] == "operation")
        .collect()
}

fn operation_ids(contract: &Value) -> Vec<String> {
    let mut ids: Vec<String> = operation_entities(contract)
        .into_iter()
        .map(|entity| entity["id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

#[test]
fn extension_flags_match_self_diff_and_are_rejected_off_openapi() {
    let dir = tempfile::tempdir().unwrap();
    let spec = write_spec(&dir, "ext.json", &extension_spec());
    let baseline: Value = serde_json::from_slice(&surface_output(&[&spec]).stdout).unwrap();
    let baseline_ids = operation_ids(&baseline["contract"]);
    assert_eq!(baseline_ids.len(), 3);

    for flags in [
        vec!["--include-extensions", "x-owner,x-tier"],
        vec![
            "--include-extensions",
            "x-owner",
            "--include-extensions",
            "x-tier",
        ],
    ] {
        let value = assert_contract_matches_self_diff(&spec, &flags, &[]);
        let operations = operation_entities(&value["contract"]);
        assert_eq!(operations.len(), 3);
        for entity in operations {
            let extensions = entity["extensions"].as_object().unwrap();
            let names: Vec<_> = extensions.keys().cloned().collect();
            assert_eq!(names, ["x-owner", "x-tier"]);
        }
        assert_eq!(operation_ids(&value["contract"]), baseline_ids);
    }

    let excluded =
        assert_contract_matches_self_diff(&spec, &["--exclude-extension", "x-owner=team-a"], &[]);
    let operations = operation_entities(&excluded["contract"]);
    assert_eq!(operations.len(), 1);
    assert_eq!(operations[0]["native"]["path"], "/b");

    let combined = assert_contract_matches_self_diff(
        &spec,
        &[
            "--include-extensions",
            "x-owner,x-tier",
            "--exclude-extension",
            "x-owner=team-a",
        ],
        &[],
    );
    let operations = operation_entities(&combined["contract"]);
    assert_eq!(operations.len(), 1);
    assert_eq!(operations[0]["native"]["path"], "/b");
    let extensions = operations[0]["extensions"].as_object().unwrap();
    assert_eq!(
        extensions.keys().map(String::as_str).collect::<Vec<_>>(),
        ["x-owner", "x-tier"]
    );

    // OpenAPI-only rejection on GraphQL and protobuf inputs, before output.
    let gql = "tests/fixtures/graphql/spacex-land-64a7fa9.graphql";
    let proto = "tests/fixtures/protobuf/health-v1.20.0.proto";
    let pb = "tests/fixtures/protobuf/health-v1.20.0.pb";
    for (file, base_flags) in [
        (gql, Vec::<&str>::new()),
        (proto, vec!["-I", "tests/fixtures/protobuf"]),
        (pb, Vec::<&str>::new()),
    ] {
        for flag in [
            vec!["--include-extensions", "x-owner"],
            vec!["--exclude-extension", "x-owner=team-a"],
        ] {
            let out = dir.path().join("must_not_exist.json");
            let output = vimanam()
                .arg("surface")
                .arg(file)
                .args(&base_flags)
                .args(&flag)
                .arg("-o")
                .arg(&out)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1), "{file} {flag:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("OpenAPI-only"), "{stderr}");
            assert!(!out.exists());
        }
    }

    for bad in [
        vec!["--exclude-extension", "x-internal"],
        vec!["--exclude-extension", "=true"],
        vec!["--exclude-extension", "internal=true"],
        vec!["--include-extensions", "internal"],
        vec!["--include-extensions", ""],
    ] {
        let out = dir.path().join("must_not_exist.json");
        let output = vimanam()
            .arg("surface")
            .arg(&spec)
            .args(&bad)
            .arg("-o")
            .arg(&out)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{bad:?}");
        assert!(!out.exists(), "{bad:?} created output");
    }
}

#[test]
fn markdown_only_flags_fail_with_exit_1_before_creating_output() {
    let dir = tempfile::tempdir().unwrap();
    let cases: Vec<Vec<&str>> = vec![
        vec!["--split", "service"],
        vec!["--output-mode", "skill"],
        vec!["--overview-max-tokens", "100"],
        vec!["--group-by", "service"],
        vec!["--service-filter", "Pets"],
        vec!["--path-filter", "/pets"],
        vec!["--method-filter", "GET"],
        vec!["--operation", "GET /pets"],
        vec!["--operation-id", "listPets"],
        vec!["--include-operation", "POST /pets"],
        vec!["--include-operation-id", "createPet"],
        vec!["--detail", "summary"],
        vec!["--schema-depth", "1"],
        vec!["--schema", "Pet"],
        vec!["--schema-field", "Pet#/properties/id"],
        vec!["--sort", "alpha"],
        vec!["--max-tokens", "100"],
        vec!["--token-estimator", "default"],
        vec!["--chars-per-token", "4"],
        vec!["--method"],
        vec!["--flat"],
        vec!["--exclude-deprecated"],
        vec!["--required-only"],
        vec!["--include-schemas"],
        vec!["--inline-schemas"],
        vec!["--include-examples"],
        vec!["--include-auth"],
        vec!["--toc"],
        vec!["--no-toc"],
        vec!["--stats"],
        vec!["--costs"],
        vec!["--no-retrieval-hints"],
        vec!["--source-label", "api"],
        // Combinations parse before runtime rejection.
        vec!["--detail", "full", "--max-tokens", "10"],
        vec!["--operation", "GET /x"],
    ];
    for (index, flags) in cases.iter().enumerate() {
        let out = dir.path().join(format!("must_not_exist_{index}.out"));
        let output = vimanam()
            .arg("surface")
            .arg(OAS3)
            .args(flags)
            .arg("-o")
            .arg(&out)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(1),
            "{flags:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty(), "{flags:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("Markdown-only"), "{flags:?}: {stderr}");
        assert!(stderr.contains(flags[0]), "{flags:?}: {stderr}");
        assert!(!out.exists(), "{flags:?} created output file");
    }

    // AC3 scope: flags before the subcommand keep clap's conflict exit 2.
    let out = dir.path().join("pre_subcommand.out");
    let output = vimanam()
        .args(["--detail", "summary", "surface", OAS3, "-o"])
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("cannot be used with"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!out.exists());

    let output = vimanam().args([OAS3, "surface"]).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("cannot be used with"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    // Unquoted extra token after --operation is a clap usage error (exit 2).
    let output = vimanam()
        .args(["surface", OAS3, "--operation", "GET", "/x"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));

    let baseline = surface_output(&[OAS3]);
    let no_report = surface_output(&[OAS3, "--no-report"]);
    assert_eq!(no_report.status.code(), Some(0));
    assert_eq!(no_report.stdout, baseline.stdout);
    let contract2 = surface_output(&[OAS3, "--contract", "2"]);
    assert_eq!(contract2.status.code(), Some(0));
    assert_eq!(contract2.stdout, baseline.stdout);

    let out = dir.path().join("contract1.out");
    let output = vimanam()
        .arg("surface")
        .arg(OAS3)
        .args(["--contract", "1", "-o"])
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--contract 1 is not supported"));
    assert!(!out.exists());

    let output = surface_output(&[OAS3, "--contract", "3"]);
    assert_eq!(output.status.code(), Some(2));
    let output = surface_output(&[OAS3, "--format", "json"]);
    assert_eq!(output.status.code(), Some(2));
    let output = surface_output(&[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("<FILE>"));
}

#[test]
fn warnings_envelope_and_stderr_for_openapi_and_graphql() {
    let dir = tempfile::tempdir().unwrap();

    let spec = write_spec(
        &dir,
        "warn.json",
        &json!({
            "swagger": "2.0",
            "info": {"title": "Warning API", "version": "1"},
            "paths": {},
            "definitions": {"Bad": 42, "Worse": "x"}
        }),
    );
    let output = surface_output(&[&spec]);
    assert_eq!(output.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&output.stderr);
    let warning_lines: Vec<_> = stderr
        .lines()
        .filter(|line| line.starts_with("vimanam: warning:"))
        .collect();
    assert_eq!(warning_lines.len(), 2, "{stderr}");
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        keys(&value),
        [
            "schema_version",
            "generator",
            "file_sha256",
            "contract",
            "warnings"
        ]
    );
    let warnings = value["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 2);
    for (warning, pointer) in warnings
        .iter()
        .zip(["/definitions/Bad", "/definitions/Worse"])
    {
        assert_eq!(keys(warning), ["code", "spec", "pointer", "message"]);
        assert_eq!(warning["code"], "unparsed_definition");
        assert_eq!(warning["spec"], "input");
        assert_eq!(warning["pointer"], pointer);
        let message = warning["message"].as_str().unwrap();
        assert!(message.contains("input spec"), "{message}");
        assert!(message.contains("invalid type"), "{message}");
    }
    for entity in value["contract"]["entities"].as_array().unwrap() {
        let name = entity["name"].as_str().unwrap_or_default();
        assert!(name != "Bad" && name != "Worse", "{entity}");
    }
    assert_contract_matches_self_diff(&spec, &[], &[]);

    let dup = dir.path().join("dup.graphql");
    fs::write(&dup, "type Query { x: Int x: Int }\n").unwrap();
    let output = surface_output(&[dup.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("vimanam: ignoring identical duplicate GraphQL field Query.x"),
        "{stderr}"
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let warnings = value["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0]["code"], "duplicate_graphql_member");
    assert_eq!(warnings[0]["spec"], "input");
    assert_eq!(warnings[0]["pointer"], "Query.x");
    let message = warnings[0]["message"].as_str().unwrap();
    assert!(!message.starts_with("vimanam: "), "{message}");
    assert!(
        message.contains("ignoring identical duplicate GraphQL field Query.x"),
        "{message}"
    );
    assert_contract_matches_self_diff(dup.to_str().unwrap(), &[], &[]);

    let field = json!({
        "name": "x", "description": null, "args": [], "isDeprecated": false,
        "deprecationReason": null,
        "type": {"kind": "SCALAR", "name": "Int", "ofType": null}
    });
    let introspection = json!({"__schema": {
        "queryType": {"name": "Query"}, "mutationType": null, "subscriptionType": null,
        "types": [{
            "kind": "OBJECT", "name": "Query", "description": null,
            "fields": [field.clone(), field], "inputFields": null,
            "interfaces": [], "enumValues": null, "possibleTypes": null
        }]
    }});
    let intro_path = dir.path().join("dup-introspection.json");
    fs::write(&intro_path, serde_json::to_vec(&introspection).unwrap()).unwrap();
    let output = surface_output(&[intro_path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let warnings = value["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0]["code"], "duplicate_graphql_member");
    assert_eq!(warnings[0]["spec"], "input");
    assert_eq!(warnings[0]["pointer"], "Query.x");
    assert!(
        warnings[0]["message"]
            .as_str()
            .unwrap()
            .contains("in introspection result")
    );

    let conflicting = dir.path().join("conflicting.graphql");
    fs::write(&conflicting, "type Query { x: Int x: String }\n").unwrap();
    let out = dir.path().join("conflict.out");
    let output = vimanam()
        .arg("surface")
        .arg(&conflicting)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Error:"));
    assert!(!out.exists());

    let normal: Value = serde_json::from_slice(&surface_output(&[OAS3]).stdout).unwrap();
    assert!(normal.get("warnings").is_none());
}

#[test]
fn output_file_errors_and_exit_codes() {
    let dir = tempfile::tempdir().unwrap();

    for (file, flags) in [
        (OAS3, Vec::<&str>::new()),
        (
            "tests/fixtures/graphql/spacex-land-64a7fa9.graphql",
            Vec::new(),
        ),
        (
            "tests/fixtures/protobuf/health-v1.20.0.proto",
            vec!["-I", "tests/fixtures/protobuf"],
        ),
    ] {
        let out = dir.path().join("surface.json");
        let stdout_run = vimanam()
            .arg("surface")
            .arg(file)
            .args(&flags)
            .output()
            .unwrap();
        assert_eq!(stdout_run.status.code(), Some(0));
        let file_run = vimanam()
            .arg("surface")
            .arg(file)
            .args(&flags)
            .arg("-o")
            .arg(&out)
            .output()
            .unwrap();
        assert_eq!(file_run.status.code(), Some(0));
        assert!(file_run.stdout.is_empty());
        assert_eq!(fs::read(&out).unwrap(), stdout_run.stdout);
        fs::remove_file(&out).unwrap();
    }

    // Existing directory as -o fails before writing anything into it.
    let output_dir = tempfile::tempdir().unwrap();
    let output = vimanam()
        .arg("surface")
        .arg(OAS3)
        .arg("-o")
        .arg(output_dir.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Error: Failed to create output file:"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read_dir(output_dir.path()).unwrap().count(), 0);

    // `-o -` is a literal file named `-`, not stdout.
    let cwd = tempfile::tempdir().unwrap();
    let fixture = format!(
        "{}/tests/fixtures/petstore_oas3.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let expected = surface_output(&[&fixture]).stdout;
    let output = vimanam()
        .current_dir(cwd.path())
        .arg("surface")
        .arg(&fixture)
        .args(["-o", "-"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
    let literal = cwd.path().join("-");
    assert!(literal.is_file());
    assert_eq!(fs::read(&literal).unwrap(), expected);

    let missing = dir.path().join("missing.json");
    let bad_pb = dir.path().join("bad.pb");
    fs::write(&bad_pb, b"not a descriptor").unwrap();
    let malformed = dir.path().join("malformed.json");
    fs::write(&malformed, b"{ not json").unwrap();
    let unknown = dir.path().join("garbage.unknown");
    fs::write(&unknown, b"not openapi").unwrap();
    for (index, path) in [&missing, &bad_pb, &malformed, &unknown]
        .into_iter()
        .enumerate()
    {
        let out = dir.path().join(format!("failed_{index}.json"));
        let output = vimanam()
            .arg("surface")
            .arg(path)
            .arg("-o")
            .arg(&out)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{path:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("Error:"),
            "{path:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!out.exists(), "{path:?} created output");
    }
}

#[test]
fn duplicate_entity_ids_fail_with_exit_1_and_no_output() {
    let dir = tempfile::tempdir().unwrap();
    let spec = write_spec(
        &dir,
        "duplicate-enum.json",
        &json!({
            "openapi": "3.0.3",
            "info": {"title": "Duplicate enum", "version": "1"},
            "paths": {"/x": {"get": {"responses": {"200": {
                "description": "ok",
                "content": {"application/json": {"schema": {
                    "type": "string",
                    "enum": ["A", "A"]
                }}}
            }}}}}
        }),
    );
    let out = dir.path().join("out.json");
    let output = vimanam()
        .arg("surface")
        .arg(&spec)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Error: Duplicate contract entity ID: ve2_"),
        "{stderr}"
    );
    assert!(!out.exists());
}
