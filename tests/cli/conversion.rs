use crate::common::MULTI_TAG;
use crate::common::OAS2;
use crate::common::OAS3;
use crate::common::OAS3_SCHEMA_REFS;
use crate::common::{vimanam, write_spec};
use predicates::prelude::*;
use std::io::Write;

const OAS3_MULTI_AUTH: &str = "tests/fixtures/multi_auth_oas3.json";
const OAS2_MULTI_AUTH: &str = "tests/fixtures/multi_auth_oas2.json";
const OAS3_EXAMPLES: &str = "tests/fixtures/examples_oas3.json";
const OAS3_REF_BODY: &str = "tests/fixtures/ref_request_body_oas3.json";

// Parse-layer correctness cluster (issues #48, #50, #51, #54, #56, #60).
const OAS2_HTTP_SCHEME: &str = "tests/fixtures/http_scheme_oas2.json";
const REF_PARAMETER: &str = "tests/fixtures/ref_parameter.json";
const REF_PATH_ITEM: &str = "tests/fixtures/ref_path_item.json";
const TYPE_ARRAY: &str = "tests/fixtures/type_array_nullable.json";
const MISSING_RESPONSES: &str = "tests/fixtures/missing_responses.json";
const OVERRIDE_PARAM: &str = "tests/fixtures/override_param.json";
const UNKNOWN_TAG: &str = "tests/fixtures/unknown_tag.json";

#[test]
fn paths_object_vendor_extensions_are_ignored_for_both_openapi_versions() {
    let dir = tempfile::tempdir().unwrap();
    for (version, version_field) in [("2.0", "swagger"), ("3.0.3", "openapi")] {
        let spec = serde_json::json!({
            version_field: version,
            "info": {"title": "Demo API", "version": "1.0.0"},
            "paths": {
                "/health": {"$ref": "#/paths/x-health"},
                "x-owner": "team",
                "x-tags": ["demo", {"anything": true}],
                "x-config": {"enabled": true},
                "x-health": {"get": {"responses": {"200": {"description": "OK"}}}},
                "x-fake-route": {"get": {"responses": {"200": {"description": "Not a route"}}}}
            }
        });
        let path = crate::common::write_spec(&dir, &format!("{version}.json"), &spec);
        vimanam()
            .arg(path)
            .assert()
            .success()
            .stdout(predicate::str::contains("GET /health"))
            .stdout(predicate::str::contains("x-owner").not())
            .stdout(predicate::str::contains("Not a route").not());
    }
}

#[test]
fn version_flag_reports_crate_version() {
    vimanam()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn summary_lists_services_and_operations() {
    vimanam()
        .arg(OAS3)
        .assert()
        .success()
        .stdout(predicate::str::contains("# Petstore API"))
        .stdout(predicate::str::contains("- Pets"))
        .stdout(predicate::str::contains("- Store"))
        // Service prefix is stripped from operation IDs in the summary view
        .stdout(predicate::str::contains("* ListPets"));
}

#[test]
fn basic_detail_writes_endpoint_sections() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "basic"])
        .assert()
        .success()
        .stdout(predicate::str::contains("### Pets_ListPets"))
        .stdout(predicate::str::contains("**Operation:** GET /pets"))
        .stdout(predicate::str::contains("**Operation:** POST /pets"));
}

// Regression test: optional request bodies (no `required: true`) used to be
// dropped from the parameter table entirely.
#[test]
fn optional_request_body_is_documented() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "standard"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "| `requestBody` | body | No | Pet to add |",
        ));
}

// `--required-only` drops parameters that are not required (explicit
// `required: false` or unspecified), keeping required ones.
#[test]
fn required_only_excludes_non_required_parameters() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "standard", "--required-only"])
        .assert()
        .success()
        // Required path parameter is kept.
        .stdout(predicate::str::contains("| `petId` | path | Yes |"))
        // Optional query parameter is dropped.
        .stdout(predicate::str::contains("| `limit` |").not());
}

#[test]
fn required_path_param_is_documented() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "standard"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "| `petId` | path | Yes | ID of the pet |",
        ));
}

#[test]
fn exclude_deprecated_hides_endpoint() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "basic"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Store_ListOrders"));

    vimanam()
        .arg(OAS3)
        .args(["--detail", "basic", "--exclude-deprecated"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Store_ListOrders").not());
}

#[test]
fn method_filter_excludes_other_methods() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "basic", "--method-filter", "GET"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Pets_ListPets"))
        .stdout(predicate::str::contains("Pets_CreatePet").not());
}

// Regression test for #13: methods are stored uppercase, so a lowercase
// `--method-filter` value used to match nothing and silently empty the output.
#[test]
fn method_filter_is_case_insensitive() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "basic", "--method-filter", "get"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Pets_ListPets"))
        .stdout(predicate::str::contains("Pets_CreatePet").not());
}

// Regression test for #19: a case-mismatched `--service-filter` used to
// silently omit all endpoints.
#[test]
fn service_filter_is_case_insensitive() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "basic", "--service-filter", "pets"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Pets_ListPets"))
        .stdout(predicate::str::contains("Store_ListOrders").not());
}

#[test]
fn path_filter_excludes_other_paths() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "basic", "--path-filter", "/store"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Store_ListOrders"))
        .stdout(predicate::str::contains("Pets_ListPets").not());
}

#[test]
fn include_auth_shows_servers_and_schemes() {
    vimanam()
        .arg(OAS3)
        .arg("--include-auth")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "https://api.petstore.example.com/v1",
        ))
        .stdout(predicate::str::contains("apiKeyAuth"));
}

#[test]
fn flat_grouping_lists_all_endpoints() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "basic", "--flat"])
        .assert()
        .success()
        .stdout(predicate::str::contains("## Endpoints"))
        .stdout(predicate::str::contains("### Pets_ListPets"))
        .stdout(predicate::str::contains("### Store_ListOrders"));
}

#[test]
fn oas2_spec_is_supported() {
    vimanam()
        .arg(OAS2)
        .args(["--detail", "standard", "--include-auth"])
        .assert()
        .success()
        .stdout(predicate::str::contains("# Petstore Legacy API"))
        // host + basePath are combined into a server URL
        .stdout(predicate::str::contains(
            "https://legacy.petstore.example.com/v2",
        ))
        .stdout(predicate::str::contains("Pets_CreatePet"))
        // OpenAPI 2.0 body responses infer application/json
        .stdout(predicate::str::contains(
            "| 200 | application/json | Created |",
        ));
}

// The OAS2 `schemes` field names the transfer protocol; a plain-HTTP spec must
// not be rendered with an assumed `https://` prefix. (Specs without `schemes`
// still default to https — covered by `oas2_spec_is_supported` above.)
#[test]
fn oas2_http_scheme_is_respected() {
    vimanam()
        .arg(OAS2_HTTP_SCHEME)
        .arg("--include-auth")
        .assert()
        .success()
        .stdout(predicate::str::contains("http://internal.example.com/v1"))
        .stdout(predicate::str::contains("https://internal.example.com").not());
}

#[test]
fn output_flag_writes_file() {
    let dir = tempfile::tempdir().unwrap();
    let out_path = dir.path().join("out.md");

    vimanam()
        .arg(OAS3)
        .args(["-o", out_path.to_str().unwrap()])
        .assert()
        .success();

    let content = std::fs::read_to_string(&out_path).unwrap();
    assert!(content.contains("# Petstore API"));
}

#[test]
fn invalid_json_fails() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    write!(file, "this is not json").unwrap();

    vimanam()
        .arg(file.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("Error:"));
}

#[test]
fn json_without_openapi_fields_fails() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    write!(file, "{{\"hello\": \"world\"}}").unwrap();

    vimanam()
        .arg(file.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("Error:"));
}

// Output must be byte-identical across runs, even with sorting disabled.
// Guards the IndexMap-based ordering of paths, responses, and content types.
#[test]
fn output_is_deterministic() {
    // The existing 3.0 fixture plus 3.1 documents with webhooks, `$defs` and
    // schema-level `examples` (#167).
    for spec in [
        OAS3,
        "tests/fixtures/openapi31_webhooks_only.json",
        "tests/fixtures/openapi31_defs.json",
        "tests/fixtures/openapi31_keywords.json",
    ] {
        let run = || {
            vimanam()
                .arg(spec)
                .args([
                    "--detail",
                    "full",
                    "--include-schemas",
                    "--include-auth",
                    "--sort",
                    "none",
                ])
                .output()
                .unwrap()
                .stdout
        };

        let first = run();
        assert!(!first.is_empty(), "empty output for {spec}");
        for _ in 0..4 {
            assert_eq!(
                first,
                run(),
                "output differed between identical runs for {spec}"
            );
        }
    }
}

// By default (#58) component schemas are linked from their use site and expanded
// once in a trailing "Schema Definitions" section, rather than re-inlined.
#[test]
fn full_detail_links_schema_refs_to_definitions() {
    vimanam()
        .arg(OAS3_SCHEMA_REFS)
        .args(["--detail", "full", "--include-schemas"])
        .assert()
        .success()
        // The use site is a single linked row, not a re-inlined subtree.
        .stdout(predicate::str::contains(
            "| `(request body)` | [CreatePetRequest](#schema-createpetrequest) | - | - |",
        ))
        .stdout(predicate::str::contains(
            "| `(response body)` | [Pet](#schema-pet) | - | - |",
        ))
        // The shared schemas are expanded once in the definitions section.
        .stdout(predicate::str::contains("## Schema Definitions"))
        .stdout(predicate::str::contains(
            "### CreatePetRequest {#schema-createpetrequest}",
        ))
        .stdout(predicate::str::contains(
            "| `CreatePetRequest.name` | string | Yes | Pet name |",
        ))
        .stdout(predicate::str::contains(
            "| `CreatePetRequest.category` | [Category](#schema-category) | Yes |",
        ))
        .stdout(predicate::str::contains(
            "| `Category.id` | string | Yes | Category identifier |",
        ))
        .stdout(predicate::str::contains(
            "| `Pet.allOf[1].id` | string | Yes | Pet identifier |",
        ));
}

// CreatePetRequest is referenced from the /pets request body and again from
// Pet's `allOf`; it must be expanded exactly once (the #58 win).
#[test]
fn shared_schema_is_expanded_once() {
    let output = String::from_utf8(
        vimanam()
            .arg(OAS3_SCHEMA_REFS)
            .args(["--detail", "full", "--include-schemas"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();

    let definitions = output
        .matches("### CreatePetRequest {#schema-createpetrequest}")
        .count();
    assert_eq!(
        definitions, 1,
        "CreatePetRequest expanded {definitions} times"
    );
}

// A self-referential schema (Node.next -> Node) renders once and links back to
// itself instead of looping or printing a "cycle detected" row.
#[test]
fn linked_mode_handles_self_reference_with_a_link() {
    vimanam()
        .arg(OAS3_SCHEMA_REFS)
        .args(["--detail", "full", "--include-schemas"])
        .assert()
        .success()
        .stdout(predicate::str::contains("### Node {#schema-node}"))
        .stdout(predicate::str::contains(
            "| `Node.next` | [Node](#schema-node) | No |",
        ))
        .stdout(predicate::str::contains("Cycle detected").not());
}

// `--inline-schemas` restores the fully self-contained output: every `$ref` is
// expanded inline at each use site, with no shared definitions section.
#[test]
fn inline_schemas_expands_refs_at_each_use_site() {
    vimanam()
        .arg(OAS3_SCHEMA_REFS)
        .args(["--detail", "full", "--include-schemas", "--inline-schemas"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "| `name` | string | Yes | Pet name |",
        ))
        .stdout(predicate::str::contains(
            "| `category.id` | string | Yes | Category identifier |",
        ))
        .stdout(predicate::str::contains(
            "| `allOf[1].id` | string | Yes | Pet identifier |",
        ))
        .stdout(predicate::str::contains("| `variant.oneOf[0]` |"))
        .stdout(predicate::str::contains("## Schema Definitions").not());
}

// #69 follow-up: the "no effect" warning reports the current detail level in the
// same lowercase spelling the user types (`standard`), not the Debug-derived
// `Standard`.
#[test]
fn include_schemas_warning_uses_lowercase_detail_name() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "standard", "--include-schemas"])
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "--include-schemas has no effect at --detail standard; use --detail full.",
        ));
}

// At `--detail full` the flag takes effect, so no warning is emitted.
#[test]
fn include_schemas_at_full_detail_emits_no_warning() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "full", "--include-schemas"])
        .assert()
        .success()
        .stderr(predicate::str::contains("no effect").not());
}

// `--inline-schemas` only changes how schemas render, so it warns when used
// without `--include-schemas`.
#[test]
fn inline_schemas_without_include_schemas_warns() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "full", "--inline-schemas"])
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "--inline-schemas has no effect without --include-schemas.",
        ));
}

// `--required-only` only filters the parameters table, which basic/summary
// detail never renders — so it warns there like the other no-effect flags.
#[test]
fn required_only_at_basic_detail_warns() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "basic", "--required-only"])
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "--required-only has no effect at --detail basic; use --detail standard or full.",
        ));
}

// At `--detail standard` the flag takes effect, so no warning is emitted.
#[test]
fn required_only_at_standard_detail_emits_no_warning() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "standard", "--required-only"])
        .assert()
        .success()
        .stderr(predicate::str::contains("no effect").not());
}

// `--toc` is the explicit opposite of `--no-toc`; the TOC is on by default, and
// when both flags are given the later one wins.
#[test]
fn toc_flag_is_accepted_and_last_one_wins() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "basic", "--toc"])
        .assert()
        .success()
        .stdout(predicate::str::contains("## Services"));

    vimanam()
        .arg(OAS3)
        .args(["--detail", "basic", "--no-toc", "--toc"])
        .assert()
        .success()
        .stdout(predicate::str::contains("## Services"));

    vimanam()
        .arg(OAS3)
        .args(["--detail", "basic", "--toc", "--no-toc"])
        .assert()
        .success()
        .stdout(predicate::str::contains("## Services").not());
}

// #70 follow-up: an operation carrying multiple tags is rendered under each
// service section, so its heading anchor must be scoped per service to stay
// unique — and each TOC link must point at the matching copy.
#[test]
fn multi_tag_endpoint_gets_unique_anchors_per_service() {
    let output = String::from_utf8(
        vimanam()
            .arg(MULTI_TAG)
            .args(["--detail", "basic"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();

    // Distinct, service-scoped heading anchors (no duplicate `#delete-pets-petid`).
    assert!(
        output.contains("### DeletePet {#pets-delete-pets-petid}"),
        "missing Pets-scoped anchor:\n{output}"
    );
    assert!(
        output.contains("### DeletePet {#admin-delete-pets-petid}"),
        "missing Admin-scoped anchor:\n{output}"
    );

    // Each TOC entry links to the copy under its own service.
    assert!(
        output.contains("* [DeletePet](#pets-delete-pets-petid)")
            && output.contains("* [DeletePet](#admin-delete-pets-petid)"),
        "TOC links do not match per-service anchors:\n{output}"
    );
}

// Regression test for #16: the Authentication section is emitted in spec
// (file) order, not the random order of a HashMap, and is stable across runs.
#[test]
fn multiple_security_schemes_preserve_spec_order() {
    let run = || {
        String::from_utf8(
            vimanam()
                .arg(OAS3_MULTI_AUTH)
                .arg("--include-auth")
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
    };

    let output = run();

    let zebra = output.find("zebraAuth").expect("zebraAuth missing");
    let api_key = output.find("apiKeyAuth").expect("apiKeyAuth missing");
    let middle = output.find("middleAuth").expect("middleAuth missing");

    // Schemes appear in the order they are declared in the spec file.
    assert!(
        zebra < api_key && api_key < middle,
        "security schemes not in spec order: {output}"
    );

    // And that order is deterministic across runs.
    for _ in 0..4 {
        assert_eq!(output, run(), "authentication order differed between runs");
    }
}

// Companion to #16 for OpenAPI 2.0: `securityDefinitions` are read through the
// extensions map, so they only preserve spec order with serde_json's
// `preserve_order` feature (otherwise they sort alphabetically). The schemes
// are declared zebra/apiKey/middle, which is not alphabetical.
#[test]
fn oas2_security_schemes_preserve_spec_order() {
    let output = String::from_utf8(
        vimanam()
            .arg(OAS2_MULTI_AUTH)
            .arg("--include-auth")
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();

    let zebra = output.find("zebraAuth").expect("zebraAuth missing");
    let api_key = output.find("apiKey").expect("apiKey missing");
    let middle = output.find("middleAuth").expect("middleAuth missing");

    assert!(
        zebra < api_key && api_key < middle,
        "OAS2 security schemes not in spec order: {output}"
    );
}

// Regression test for #20: `--group-by method` must behave like `--method`,
// producing HTTP-method sections rather than service sections.
#[test]
fn group_by_method_groups_by_http_method() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "basic", "--group-by", "method"])
        .assert()
        .success()
        .stdout(predicate::str::contains("## GET"))
        .stdout(predicate::str::contains("## POST"));
}

// Regression test for #18: under alphabetical sort the TOC operation links must
// appear in the same order as the endpoint sections in the body.
#[test]
fn toc_order_matches_body_order() {
    let output = String::from_utf8(
        vimanam()
            .arg(OAS3)
            .args(["--detail", "basic", "--sort", "alpha"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();

    // The Pets service has CreatePet (POST /pets) and ListPets (GET /pets);
    // sorted by path then method, GET sorts before POST, so ListPets precedes
    // CreatePet in both the TOC and the body.
    let toc_list = output
        .find("[Pets_ListPets]")
        .expect("ListPets TOC link missing");
    let toc_create = output
        .find("[Pets_CreatePet]")
        .expect("CreatePet TOC link missing");
    let body_list = output
        .find("### Pets_ListPets")
        .expect("ListPets section missing");
    let body_create = output
        .find("### Pets_CreatePet")
        .expect("CreatePet section missing");

    assert!(toc_list < toc_create, "TOC order unexpected: {output}");
    assert!(body_list < body_create, "body order unexpected: {output}");
}

// #6: `--include-examples` at `--detail full` renders the request body's inline
// example and the response example resolved from a `$ref` into
// `components/examples`.
#[test]
fn include_examples_renders_request_and_response() {
    vimanam()
        .arg(OAS3_EXAMPLES)
        .args(["--detail", "full", "--include-examples"])
        .assert()
        .success()
        .stdout(predicate::str::contains("#### Examples"))
        // Inline request body example.
        .stdout(predicate::str::contains("**Request**"))
        .stdout(predicate::str::contains("\"name\": \"Fluffy\""))
        // Response example resolved through #/components/examples/CreatedPet.
        .stdout(predicate::str::contains("Response `201`"))
        .stdout(predicate::str::contains("\"id\": 7"));
}

// Examples only render at `--detail full`, matching `--include-schemas`.
#[test]
fn include_examples_only_at_full_detail() {
    vimanam()
        .arg(OAS3_EXAMPLES)
        .args(["--detail", "standard", "--include-examples"])
        .assert()
        .success()
        .stdout(predicate::str::contains("#### Examples").not());
}

// A `requestBody` given as a `$ref` into `components/requestBodies` is resolved
// during parsing: its description/required surface in the parameter table, and
// at `--detail full` its referenced schema expands. Before resolution such a
// spec failed to parse at all.
#[test]
fn ref_request_body_is_resolved() {
    vimanam()
        .arg(OAS3_REF_BODY)
        .args(["--detail", "standard"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "| `requestBody` | body | Yes | Pet to add |",
        ));

    vimanam()
        .arg(OAS3_REF_BODY)
        .args(["--detail", "full", "--include-schemas"])
        .assert()
        .success()
        // The resolved body schema is linked and expanded in the definitions
        // section.
        .stdout(predicate::str::contains("## Schema Definitions"))
        .stdout(predicate::str::contains(
            "| `Pet.name` | string | Yes | Pet name |",
        ));
}

// #8: `--group-by path` produces one section per path with its operations
// underneath.
#[test]
fn group_by_path_groups_by_path() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "basic", "--group-by", "path"])
        .assert()
        .success()
        .stdout(predicate::str::contains("## Paths"))
        .stdout(predicate::str::contains("## /pets/{petId}"))
        .stdout(predicate::str::contains("## /store/orders"))
        .stdout(predicate::str::contains("### Pets_ListPets"))
        .stdout(predicate::str::contains("### Pets_CreatePet"));
}

// #7: a tiny `--max-tokens` budget forces a full-detail request down to a lower
// detail level and reports the reduction on stderr.
#[test]
fn max_tokens_steps_down_detail_level() {
    vimanam()
        .arg(OAS3)
        .args([
            "--detail",
            "full",
            "--include-schemas",
            "--max-tokens",
            "40",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("token budget"))
        .stderr(predicate::str::contains("--detail summary"));
}

// A generous `--max-tokens` budget leaves the requested detail untouched and
// emits no stderr note.
#[test]
fn max_tokens_keeps_detail_when_it_fits() {
    vimanam()
        .arg(OAS3)
        .args(["--detail", "basic", "--max-tokens", "100000"])
        .assert()
        .success()
        .stdout(predicate::str::contains("### Pets_ListPets"))
        .stderr(predicate::str::is_empty());
}

// Under `--inline-schemas` the recursive expansion still guards against `$ref`
// cycles, breaking the chain with a "cycle detected" row.
#[test]
fn inline_schema_expansion_detects_ref_cycles() {
    vimanam()
        .arg(OAS3_SCHEMA_REFS)
        .args(["--detail", "full", "--include-schemas", "--inline-schemas"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Cycle detected while expanding schema reference",
        ));
}

// #48: a parameter declared as a component `$ref` is resolved instead of
// failing the whole parse (a bare `$ref` param used to crash on `missing field name`).
#[test]
fn ref_parameter_is_resolved() {
    vimanam()
        .arg(REF_PARAMETER)
        .args(["--detail", "standard"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "| `limit` | query | No | Max results |",
        ));
}

// #50: a path item declared as a `$ref` yields its operation instead of being
// silently dropped.
#[test]
fn path_item_ref_yields_operation() {
    vimanam()
        .arg(REF_PATH_ITEM)
        .args(["--detail", "basic"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Things_ListThings"))
        .stdout(predicate::str::contains("**Operation:** GET /things"));
}

// #51: OpenAPI 3.1 `type` arrays (e.g. ["string","null"]) parse instead of
// failing on "invalid type: sequence".
#[test]
fn type_array_parameter_parses() {
    vimanam()
        .arg(TYPE_ARRAY)
        .args(["--detail", "standard"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "| `q` | query | No | Search term |",
        ));
}

// #166: OpenAPI 3.1 type arrays keep their `"null"` member (as `| null`),
// a lone `["null"]` stays `null`, unions keep spec order, and duplicate
// members collapse.
#[test]
fn type_array_renders_null_and_union_members() {
    vimanam()
        .arg(TYPE_ARRAY)
        .args(["--detail", "full", "--include-schemas", "--no-report"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "| `Item.label` | string \\| null | No | - |",
        ))
        .stdout(predicate::str::contains(
            "| `Item.nothing` | null | No | - |",
        ))
        .stdout(predicate::str::contains(
            "| `Item.key` | string \\| integer | No | - |",
        ))
        .stdout(predicate::str::contains(
            "| `Item.count` | integer \\| null | No | - |",
        ));
}

// #56: an operation missing its `responses` block no longer fails the whole
// document; both operations are still rendered.
#[test]
fn operation_missing_responses_still_parses() {
    vimanam()
        .arg(MISSING_RESPONSES)
        .args(["--detail", "basic"])
        .assert()
        .success()
        .stdout(predicate::str::contains("A_NoResponses"))
        .stdout(predicate::str::contains("B_HasResponses"));
}

// #54: an operation-level parameter overrides a path-level one of the same
// (name, in) — it should appear exactly once.
#[test]
fn duplicate_parameter_is_deduplicated() {
    let output = vimanam()
        .arg(OVERRIDE_PARAM)
        .args(["--detail", "standard"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(output).unwrap();
    let id_rows = text.matches("| `id` | path |").count();
    assert_eq!(id_rows, 1, "expected a single `id` row, got {id_rows}");
    // The operation-level definition wins.
    assert!(text.contains("Operation-level id wins"));
}

// #60: an operation tagged with a value not in the declared `tags` list gets its
// own service section instead of being silently reassigned to the first service.
#[test]
fn unknown_operation_tag_keeps_its_own_service() {
    vimanam()
        .arg(UNKNOWN_TAG)
        .args(["--detail", "basic"])
        .assert()
        .success()
        // The undeclared tag Gamma becomes its own service section (under the
        // bug it would not exist — the endpoint was dumped under Alpha)...
        .stdout(predicate::str::contains("## Gamma"))
        .stdout(predicate::str::contains("W_Get"))
        // ...and the first declared service ends up with no endpoints.
        .stdout(predicate::str::contains(
            "## Alpha {#alpha}\n\nNo endpoints found for this service.",
        ));
}

// Shell completions (#41): `vimanam completions <SHELL>` prints a completion
// script for every supported shell, without needing a spec file.
#[test]
fn completions_are_generated_for_each_supported_shell() {
    // Each shell is paired with a marker unique to its script format, so the
    // test fails if every shell were to emit the same (e.g. bash) script.
    let shells = [
        ("bash", "complete -F _vimanam"),
        ("zsh", "#compdef vimanam"),
        ("fish", "complete -c vimanam"),
        ("nushell", "export extern vimanam"),
        ("powershell", "Register-ArgumentCompleter"),
        ("elvish", "edit:completion:arg-completer[vimanam]"),
    ];
    for (shell, marker) in shells {
        vimanam()
            .args(["completions", shell])
            .assert()
            .success()
            .stdout(predicate::str::contains(marker))
            .stderr(predicate::str::is_empty());
    }

    // The script must actually cover the CLI's options and path value hints.
    vimanam()
        .args(["completions", "bash"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--group-by"));
    vimanam()
        .args(["completions", "zsh"])
        .assert()
        .success()
        .stdout(predicate::str::contains(":DIR:_files -/"));
}

#[test]
fn completions_rejects_unsupported_shell() {
    vimanam()
        .args(["completions", "tcsh"])
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("invalid value 'tcsh'"));
}

#[test]
fn man_generates_stdout_and_subcommand_pages() {
    let stdout = vimanam()
        .arg("man")
        .assert()
        .success()
        .stdout(predicate::str::contains(".TH vimanam 1"))
        .stdout(predicate::str::contains("diff"))
        .stdout(predicate::str::contains("surface"))
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let stdout_text = String::from_utf8(stdout.clone()).unwrap();
    assert!(
        !stdout_text.contains(r"vimanam\-help"),
        "man page must not reference nonexistent vimanam-help(1)"
    );

    let dir = tempfile::tempdir().unwrap();
    let out_dir = dir.path().join("man1");
    vimanam()
        .args(["man", "--out-dir"])
        .arg(&out_dir)
        .assert()
        .success()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::is_empty());

    assert_eq!(
        stdout,
        std::fs::read(out_dir.join("vimanam.1")).unwrap(),
        "`vimanam man` stdout must match `vimanam man --out-dir DIR` vimanam.1 byte-for-byte"
    );

    for file in [
        "vimanam.1",
        "vimanam-diff.1",
        "vimanam-completions.1",
        "vimanam-man.1",
        "vimanam-surface.1",
        "vimanam-history.1",
    ] {
        let content = std::fs::read_to_string(out_dir.join(file))
            .unwrap_or_else(|e| panic!("missing {file}: {e}"));
        assert!(content.contains(".TH "), "{file} should be roff output");
    }

    let surface_page = std::fs::read_to_string(out_dir.join("vimanam-surface.1")).unwrap();
    assert!(
        surface_page.contains(".TH vimanam-surface 1"),
        "surface man page header"
    );
    let unescaped = surface_page.replace("\\-", "-");
    for flag in [
        "--include-extensions",
        "--exclude-extension",
        "--proto-path",
        "--output",
    ] {
        let escaped = format!(r"\-\-{}", flag.trim_start_matches("--").replace('-', r"\-"));
        assert!(
            surface_page.contains(&escaped),
            "surface man page missing {escaped}"
        );
        assert!(unescaped.contains(flag), "surface man page missing {flag}");
    }
    for name in HIDDEN_SURFACE_FLAGS {
        let escaped = format!(r"\-\-{}", name.replace('-', r"\-"));
        assert!(
            !surface_page.contains(&escaped),
            "hidden surface flag {name} leaked into man page"
        );
        assert!(
            !unescaped.contains(&format!("--{name}")),
            "hidden surface flag --{name} leaked into man page"
        );
    }
}

#[test]
fn completions_requires_a_shell() {
    vimanam()
        .arg("completions")
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("<SHELL>"));
}

// The subcommand must not loosen the normal path: with no subcommand the spec
// file is still required.
#[test]
fn no_arguments_still_requires_input_file() {
    vimanam()
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("<FILE>"));
}

// Conversion flags and the spec file are meaningless alongside a subcommand,
// so mixing them is an error rather than being silently ignored.
#[test]
fn completions_conflicts_with_conversion_arguments() {
    vimanam()
        .args([OAS3, "completions", "bash"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
}

/// The 33 Markdown-only conversion flags plus `--contract` and `--no-report`
/// hidden on the `surface` subcommand.
const HIDDEN_SURFACE_FLAGS: &[&str] = &[
    "split",
    "output-mode",
    "overview-max-tokens",
    "group-by",
    "service-filter",
    "path-filter",
    "method-filter",
    "operation",
    "operation-id",
    "include-operation",
    "include-operation-id",
    "detail",
    "schema-depth",
    "schema",
    "schema-field",
    "sort",
    "max-tokens",
    "token-estimator",
    "chars-per-token",
    "method",
    "flat",
    "exclude-deprecated",
    "required-only",
    "include-schemas",
    "inline-schemas",
    "include-examples",
    "include-auth",
    "toc",
    "no-toc",
    "stats",
    "costs",
    "no-retrieval-hints",
    "source-label",
    "contract",
    "no-report",
];

fn surface_completion_section(shell: &str, script: &str) -> String {
    match shell {
        "bash" => {
            let marker = "\n        vimanam__subcmd__surface)\n";
            let start = script.find(marker).expect("bash surface case block") + 1;
            let rest = &script[start..];
            let end = rest
                .find("\n        vimanam__subcmd__")
                .or_else(|| rest.find("\n    esac"))
                .unwrap_or(rest.len());
            rest[..end].to_owned()
        }
        "zsh" => {
            let marker = "(surface)\n_arguments";
            let start = script.find(marker).expect("zsh surface case block");
            let rest = &script[start..];
            let end = rest.find("\n;;").unwrap_or(rest.len());
            rest[..end].to_owned()
        }
        "fish" => script
            .lines()
            .filter(|line| line.contains("-n \"__fish_vimanam_using_subcommand surface\""))
            .collect::<Vec<_>>()
            .join("\n"),
        "nushell" => {
            let marker = "export extern \"vimanam surface\" [";
            let start = script.find(marker).expect("nushell surface extern");
            let rest = &script[start..];
            let end = rest.find("\n  ]").unwrap_or(rest.len());
            rest[..end].to_owned()
        }
        "elvish" => {
            let marker = "&'vimanam;surface'= {";
            let start = script.find(marker).expect("elvish surface block");
            let rest = &script[start..];
            let end = rest.find("\n        }").unwrap_or(rest.len());
            rest[..end].to_owned()
        }
        "powershell" => {
            let marker = "'vimanam;surface' {";
            let start = script.find(marker).expect("powershell surface block");
            let rest = &script[start..];
            let end = rest.find("\n        }").unwrap_or(rest.len());
            rest[..end].to_owned()
        }
        other => panic!("unexpected shell {other}"),
    }
}

#[test]
fn surface_help_and_all_six_shell_completions_omit_hidden_flags() {
    let help = vimanam()
        .args(["surface", "--help"])
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let help = String::from_utf8(help).unwrap();
    for flag in [
        "--include-extensions",
        "--exclude-extension",
        "--proto-path",
        "--output",
    ] {
        assert!(help.contains(flag), "surface --help missing {flag}");
    }
    for name in HIDDEN_SURFACE_FLAGS {
        assert!(
            !help.contains(&format!("--{name}")),
            "hidden surface flag --{name} leaked into surface --help"
        );
    }

    for shell in ["bash", "zsh", "fish", "nushell", "elvish", "powershell"] {
        let script = vimanam()
            .args(["completions", shell])
            .assert()
            .success()
            .stderr(predicate::str::is_empty())
            .get_output()
            .stdout
            .clone();
        let script = String::from_utf8(script).unwrap();
        assert!(script.contains("surface"), "{shell}: missing surface");
        let section = surface_completion_section(shell, &script);
        assert!(!section.is_empty(), "{shell}: empty surface section");
        let visible: &[&str] = if shell == "fish" {
            &[
                "-l proto-path",
                "-l output",
                "-l exclude-extension",
                "-l include-extensions",
            ]
        } else {
            &[
                "--proto-path",
                "--output",
                "--exclude-extension",
                "--include-extensions",
            ]
        };
        for token in visible {
            assert!(
                section.contains(token),
                "{shell}: surface section missing {token}"
            );
        }
        for name in HIDDEN_SURFACE_FLAGS {
            let token = if shell == "fish" {
                format!("-l {name}")
            } else {
                format!("--{name}")
            };
            assert!(
                !section.contains(&token),
                "{shell}: hidden {token} leaked into surface completion section"
            );
        }
    }
}

#[test]
fn retrieval_hint_flags_appear_in_top_level_help_man_and_completions() {
    let help = vimanam()
        .arg("--help")
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let help = String::from_utf8(help).unwrap();
    for flag in ["--no-retrieval-hints", "--source-label"] {
        assert!(help.contains(flag), "top-level --help missing {flag}");
    }

    let man = vimanam()
        .arg("man")
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let man = String::from_utf8(man).unwrap();
    for flag in ["no-retrieval-hints", "source-label"] {
        let escaped = format!(r"\-\-{}", flag.replace('-', r"\-"));
        assert!(
            man.contains(&escaped),
            "top-level man page missing {escaped}"
        );
        assert!(
            man.replace("\\-", "-").contains(&format!("--{flag}")),
            "top-level man page missing --{flag}"
        );
    }
    assert!(!man.contains("vimanam\\-help"));

    for shell in ["bash", "zsh", "fish", "nushell", "elvish", "powershell"] {
        let script = vimanam()
            .args(["completions", shell])
            .assert()
            .success()
            .stderr(predicate::str::is_empty())
            .get_output()
            .stdout
            .clone();
        let script = String::from_utf8(script).unwrap();
        for name in ["no-retrieval-hints", "source-label"] {
            let token = if shell == "fish" {
                format!("-l {name}")
            } else {
                format!("--{name}")
            };
            assert!(
                script.contains(&token),
                "{shell}: top-level completion missing {token}"
            );
        }
        // Hidden declarations on `surface` must stay out of its scoped section.
        let section = surface_completion_section(shell, &script);
        for name in ["no-retrieval-hints", "source-label"] {
            let token = if shell == "fish" {
                format!("-l {name}")
            } else {
                format!("--{name}")
            };
            assert!(
                !section.contains(&token),
                "{shell}: hidden {token} leaked into surface completion section"
            );
        }
    }
}

/// A component may itself be a `$ref` to another one. The operation gets what
/// the chain ends at, with the description nearest the use; a chain that loops
/// or dangles does not fail the conversion.
#[test]
fn components_that_reference_other_components_are_followed_to_the_end() {
    let to = |section: &str, name: &str| serde_json::json!({"$ref": format!("#/components/{section}/{name}")});
    let mut described = to("responses", "B");
    described["description"] = "nearest".into();
    let spec = serde_json::json!({
        "openapi": "3.1.0",
        "info": {"title": "T", "version": "1"},
        "paths": {
            "/p": {"post": {
                "parameters": [to("parameters", "A")],
                "requestBody": to("requestBodies", "A"),
                "responses": {"200": to("responses", "A"), "400": to("responses", "Loop")}
            }},
            "/q": to("pathItems", "A")
        },
        "components": {
            "parameters": {
                "A": to("parameters", "B"),
                "B": {"name": "limit", "in": "query", "schema": {"type": "integer"}}
            },
            "requestBodies": {
                "A": to("requestBodies", "B"),
                "B": to("requestBodies", "C"),
                "C": {"required": true, "content": {"application/json": {
                    "schema": {"$ref": "#/components/schemas/Pet"}}}}
            },
            "responses": {
                "A": described,
                "B": {"description": "farthest", "content": {"text/plain": {}}},
                "Loop": to("responses", "Pool"),
                "Pool": to("responses", "Loop")
            },
            "pathItems": {
                "A": to("pathItems", "B"),
                "B": {"get": {"responses": {"200": {"description": "ok"}}}}
            },
            "schemas": {"Pet": {"type": "object"}}
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let path = write_spec(&dir, "chain.json", &spec);
    vimanam()
        .args([&path, "--detail", "full", "--include-schemas"])
        .assert()
        .success()
        .stdout(predicate::str::contains("| `limit` | query |"))
        .stdout(predicate::str::contains("| `requestBody` | body | Yes |"))
        .stdout(predicate::str::contains("| 200 | text/plain | nearest |"))
        .stdout(predicate::str::contains("### GET /q"))
        .stdout(predicate::str::contains("farthest").not());
}

/// OpenAPI allows fields beside a path item's `$ref`. The operations and
/// parameters each step of the chain declares all belong to the path, and
/// taking one away is a removal.
#[test]
fn path_items_keep_what_is_declared_beside_their_reference() {
    let operation = |id: &str| serde_json::json!({"operationId": id, "responses": {}});
    let parameter = |name: &str, text: &str| {
        serde_json::json!({"name": name, "in": "query", "description": text,
            "schema": {"type": "string"}})
    };
    let mut spec = serde_json::json!({
        "openapi": "3.1.0",
        "info": {"title": "T", "version": "1"},
        "paths": {"/p": {
            "$ref": "#/components/pathItems/A%20B",
            "get": operation("besideUse"),
            "parameters": [parameter("page", "nearest")]
        }},
        "components": {"pathItems": {
            "A B": {"$ref": "#/components/pathItems/C", "post": operation("besideComponent")},
            "C": {
                "put": operation("atTheEnd"),
                "post": operation("shadowed"),
                "parameters": [parameter("page", "farthest"), parameter("shared", "kept")]
            }
        }}
    });
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", &spec);
    let output = vimanam().args([&old, "--detail", "full"]).output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    for heading in [
        "**Operation:** GET /p",
        "**Operation:** POST /p",
        "**Operation:** PUT /p",
    ] {
        assert!(text.contains(heading), "{heading}\n{text}");
    }
    assert_eq!(text.matches("| `page` | query | No | nearest |").count(), 3);
    assert_eq!(text.matches("| `shared` | query | No | kept |").count(), 3);
    assert!(!text.contains("farthest"), "{text}");

    spec["components"]["pathItems"]["A B"]
        .as_object_mut()
        .unwrap()
        .remove("post");
    spec["components"]["pathItems"]["C"]
        .as_object_mut()
        .unwrap()
        .remove("post");
    let new = write_spec(&dir, "new.json", &spec);
    vimanam()
        .args(["diff", &old, &new, "--fail-on-breaking"])
        .assert()
        .code(3)
        .stdout(predicate::str::contains("POST /p"));

    // A reference that does not resolve leaves what is beside it.
    spec["paths"]["/p"]["$ref"] = "other.yaml#/p".into();
    let partial = write_spec(&dir, "partial.json", &spec);
    vimanam()
        .args([&partial, "--detail", "full"])
        .assert()
        .success()
        .stdout(predicate::str::contains("**Operation:** GET /p"))
        .stdout(predicate::str::contains("**Operation:** PUT /p").not());
}

/// A shared component's name is percent-encoded in a `$ref` where a URI needs
/// it to be, and a chain that ends at something else keeps its first target.
#[test]
fn component_references_are_percent_decoded_and_keep_the_first_target() {
    let spec = serde_json::json!({
        "swagger": "2.0",
        "info": {"title": "T", "version": "1"},
        "paths": {"/p": {"get": {
            "parameters": [{"$ref": "#/parameters/filter%5Bname%5D"}, {"$ref": "#/parameters/a%20b"}],
            "responses": {"200": {"$ref": "#/responses/A"}}
        }}},
        "parameters": {
            "filter[name]": {"name": "decoded", "in": "query", "type": "string"},
            "a%20b": {"name": "literal", "in": "query", "type": "string"},
            "a b": {"name": "shadowed", "in": "query", "type": "string"}
        },
        "responses": {"A": {"$ref": "#/x-list", "description": "first target"}},
        "x-list": [1]
    });
    let dir = tempfile::tempdir().unwrap();
    let path = write_spec(&dir, "encoded.json", &spec);
    vimanam()
        .args([&path, "--detail", "full"])
        .assert()
        .success()
        .stdout(predicate::str::contains("| `decoded` | query |"))
        .stdout(predicate::str::contains("| `literal` | query |"))
        .stdout(predicate::str::contains("shadowed").not())
        .stdout(predicate::str::contains("first target"));
}

/// A shared component that puts `$ref` to a schema beside its own fields is
/// malformed, but still says what it is: the schema must not replace it.
#[test]
fn a_component_that_references_a_schema_keeps_its_own_fields() {
    let mut spec = serde_json::json!({
        "swagger": "2.0",
        "info": {"title": "T", "version": "1"},
        "paths": {"/p": {"get": {
            "parameters": [{"$ref": "#/parameters/Sort"}, {"$ref": "#/parameters/State"}],
            "responses": {"200": {"$ref": "#/responses/R"}}
        }}},
        "parameters": {
            "Sort": {"name": "sort", "in": "query", "$ref": "#/definitions/Names"},
            "State": {"name": "state", "in": "query", "required": true, "$ref": "#/definitions/Names"}
        },
        "responses": {"R": {"description": "own description", "$ref": "#/definitions/Names"}},
        "definitions": {"Names": {"type": "string", "enum": ["a"], "description": "the schema"}}
    });
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", &spec);
    vimanam()
        .args([&old, "--detail", "full"])
        .assert()
        .success()
        .stdout(predicate::str::contains("| `sort` | query |"))
        .stdout(predicate::str::contains("| `state` | query |"))
        .stdout(predicate::str::contains("own description"));

    spec["paths"]["/p"]["get"]["parameters"]
        .as_array_mut()
        .unwrap()
        .remove(0);
    let new = write_spec(&dir, "new.json", &spec);
    vimanam()
        .args(["diff", &old, &new, "--fail-on-breaking"])
        .assert()
        .code(3)
        .stdout(predicate::str::contains("sort"));

    let body = serde_json::json!({
        "openapi": "3.0.0",
        "info": {"title": "T", "version": "1"},
        "paths": {"/p": {"post": {
            "requestBody": {"$ref": "#/components/requestBodies/B"},
            "responses": {"200": {"description": "ok"}}
        }}},
        "components": {
            "requestBodies": {"B": {
                "$ref": "#/components/schemas/Names",
                "content": {"application/json": {"schema": {
                    "type": "object", "properties": {"from_the_body": {"type": "string"}}}}}
            }},
            "schemas": {"Names": {"type": "string"}}
        }
    });
    let path = write_spec(&dir, "body.json", &body);
    vimanam()
        .args([&path, "--detail", "full", "--include-schemas"])
        .assert()
        .success()
        .stdout(predicate::str::contains("from_the_body"));

    // However the reference spells the schema.
    for reference in [
        "#/$defs/Foo",
        "#/components/schemas%2FFoo",
        "#/components/schemas",
        "#/components/parameters/Z/schema",
    ] {
        let spec = serde_json::json!({
            "openapi": "3.1.0",
            "info": {"title": "T", "version": "1"},
            "paths": {"/p": {"get": {
                "parameters": [{"$ref": "#/components/parameters/A"}],
                "responses": {"200": {"description": "ok"}}
            }}},
            "components": {
                "parameters": {
                    "A": {"name": "q", "in": "query", "schema": {"type": "string"}, "$ref": reference},
                    "Z": {"name": "z", "in": "query", "schema": {"type": "string"}}
                },
                "schemas": {"Foo": {"type": "object"}}
            },
            "$defs": {"Foo": {"type": "object"}}
        });
        let path = write_spec(&dir, "spelled.json", &spec);
        vimanam()
            .args([&path, "--detail", "full"])
            .assert()
            .success()
            .stdout(predicate::str::contains("| `q` | query |"));
    }
}
