use crate::common::vimanam;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

fn write_specs(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let old = json!({
        "openapi": "3.0.3",
        "info": {"title": "Visibility API", "version": "1.0.0"},
        "paths": {
            "/internal-removed": {
                "delete": {
                    "operationId": "internalRemoved",
                    "x-internal": true,
                    "x-tier": "private",
                    "responses": {"204": {"description": "deleted"}}
                }
            },
            "/promoted": {
                "get": {
                    "operationId": "promotedOp",
                    "x-internal": true,
                    "x-tier": "public",
                    "responses": {"200": {"description": "ok"}}
                }
            },
            "/demoted": {
                "get": {
                    "operationId": "demotedOp",
                    "x-internal": false,
                    "x-tier": "legacy",
                    "responses": {"200": {"description": "ok"}}
                }
            },
            "/v1/orders": {
                "post": {
                    "operationId": "createOrder",
                    "x-internal": false,
                    "x-tier": "gold",
                    "responses": {"201": {"description": "created"}}
                }
            }
        }
    });
    let new = json!({
        "openapi": "3.0.3",
        "info": {"title": "Visibility API", "version": "2.0.0"},
        "paths": {
            "/promoted": {
                "get": {
                    "operationId": "promotedOp",
                    "x-internal": false,
                    "x-tier": "public",
                    "responses": {"200": {"description": "ok"}}
                }
            },
            "/demoted": {
                "get": {
                    "operationId": "demotedOp",
                    "x-internal": true,
                    "x-tier": "legacy",
                    "responses": {"200": {"description": "ok"}}
                }
            },
            "/v2/orders": {
                "post": {
                    "operationId": "createOrder",
                    "x-internal": false,
                    "x-tier": "platinum",
                    "responses": {"201": {"description": "created"}}
                }
            },
            "/alpha-only": {
                "get": {
                    "operationId": "alphaOnly",
                    "x-stage": "alpha",
                    "responses": {"200": {"description": "ok"}}
                }
            }
        }
    });
    let old_path = dir.join("old.json");
    let new_path = dir.join("new.json");
    fs::write(&old_path, serde_json::to_vec_pretty(&old).unwrap()).unwrap();
    fs::write(&new_path, serde_json::to_vec_pretty(&new).unwrap()).unwrap();
    (old_path, new_path)
}

#[test]
fn exclude_extension_filters_markdown_v1_and_v2_json_and_surfaces_visibility_flips() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = write_specs(dir.path());

    // Markdown with repeatable --exclude-extension
    let md = vimanam()
        .args(["diff"])
        .arg(&old)
        .arg(&new)
        .args([
            "--exclude-extension",
            "x-internal=true",
            "--exclude-extension",
            "x-stage=alpha",
            "--fail-on-breaking",
        ])
        .output()
        .unwrap();
    assert_eq!(md.status.code(), Some(3));
    let md_text = String::from_utf8(md.stdout).unwrap();
    assert!(!md_text.contains("/internal-removed"), "{md_text}");
    assert!(!md_text.contains("/alpha-only"), "{md_text}");
    assert!(md_text.contains("`GET /promoted`"), "{md_text}");
    assert!(md_text.contains("`GET /demoted`"), "{md_text}");
    assert!(md_text.contains("`POST /v2/orders`"), "{md_text}");

    // v1 JSON
    let v1 = vimanam()
        .args(["diff"])
        .arg(&old)
        .arg(&new)
        .args([
            "--format",
            "json",
            "--contract",
            "1",
            "--exclude-extension",
            "x-internal=true",
            "--exclude-extension",
            "x-stage=alpha",
        ])
        .output()
        .unwrap();
    assert!(v1.status.success());
    let v1_json: Value = serde_json::from_slice(&v1.stdout).unwrap();
    let v1_paths: Vec<_> = v1_json["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["kind"].as_str().unwrap().to_owned(),
                c["endpoint"]["path"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert!(
        v1_paths
            .iter()
            .any(|(k, p)| k == "endpoint_added" && p == "/promoted")
    );
    assert!(
        v1_paths
            .iter()
            .any(|(k, p)| k == "endpoint_removed" && p == "/demoted")
    );
    assert!(
        !v1_paths
            .iter()
            .any(|(_, p)| p == "/internal-removed" || p == "/alpha-only")
    );

    // v2 JSON combined with --include-extensions and --omit-surfaces
    let run_v2 = |omit: bool| -> Value {
        let mut cmd = vimanam();
        cmd.args(["diff"]).arg(&old).arg(&new).args([
            "--format",
            "json",
            "--exclude-extension",
            "x-internal=true",
            "--exclude-extension",
            "x-stage=alpha",
            "--include-extensions",
            "x-internal,x-tier",
        ]);
        if omit {
            cmd.arg("--omit-surfaces");
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let full = run_v2(false);
    let omitted = run_v2(true);
    assert_eq!(full["changes"], omitted["changes"]);
    assert_eq!(full["summary"], omitted["summary"]);

    // Operation entities in full surface carry selected extensions
    let new_ops: Vec<_> = full["new"]["contract"]["entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "operation")
        .collect();
    let orders_op = new_ops
        .iter()
        .find(|e| e["native"]["path"] == "/v2/orders")
        .unwrap();
    assert_eq!(
        orders_op["extensions"],
        json!({"x-internal": false, "x-tier": "platinum"})
    );

    // Promoted (true -> false) is operation_added with after extensions only
    let changes = omitted["changes"].as_array().unwrap();
    let promoted = changes
        .iter()
        .find(|c| c["native"]["path"] == "/promoted")
        .unwrap();
    assert_eq!(promoted["kind"], "operation_added");
    assert_eq!(promoted["severity"], "non_breaking");
    assert_eq!(
        promoted["extensions"],
        json!({"after": {"x-internal": false, "x-tier": "public"}})
    );

    // Demoted (false -> true) is operation_removed with before extensions only
    let demoted = changes
        .iter()
        .find(|c| c["native"]["path"] == "/demoted")
        .unwrap();
    assert_eq!(demoted["kind"], "operation_removed");
    assert_eq!(demoted["severity"], "breaking");
    assert_eq!(
        demoted["extensions"],
        json!({"before": {"x-internal": false, "x-tier": "legacy"}})
    );

    // Moved operation carries both before and after extensions
    let moved = changes
        .iter()
        .find(|c| c["kind"] == "operation_moved")
        .unwrap();
    assert_eq!(
        moved["extensions"],
        json!({
            "before": {"x-internal": false, "x-tier": "gold"},
            "after": {"x-internal": false, "x-tier": "platinum"}
        })
    );
}

#[test]
fn include_extensions_preserves_exact_ids_and_default_output_is_byte_identical() {
    let baseline = vimanam()
        .args([
            "diff",
            "tests/fixtures/diff_old_oas3.json",
            "tests/fixtures/diff_new_oas3.json",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(baseline.status.success());

    let with_ext = vimanam()
        .args([
            "diff",
            "tests/fixtures/diff_old_oas3.json",
            "tests/fixtures/diff_new_oas3.json",
            "--format",
            "json",
            "--include-extensions",
            "x-nonexistent",
        ])
        .output()
        .unwrap();
    assert!(with_ext.status.success());
    // When no operation declares x-nonexistent, skipped fields keep JSON 100% byte-identical!
    assert_eq!(baseline.stdout, with_ext.stdout);
}

#[test]
fn invalid_extension_flags_and_unsupported_formats_fail_before_creating_output() {
    let dir = tempfile::tempdir().unwrap();
    let out_file = dir.path().join("must_not_exist.out");
    let out_str = out_file.to_str().unwrap();

    let cases: &[&[&str]] = &[
        // Missing '=' or empty key on --exclude-extension
        &[
            "diff",
            "tests/fixtures/diff_old_oas3.json",
            "tests/fixtures/diff_new_oas3.json",
            "--exclude-extension",
            "x-internal",
            "-o",
            out_str,
        ],
        &[
            "diff",
            "tests/fixtures/diff_old_oas3.json",
            "tests/fixtures/diff_new_oas3.json",
            "--exclude-extension",
            "=true",
            "-o",
            out_str,
        ],
        // Non-x-* keys rejected on --exclude-extension (same rule as --include-extensions)
        &[
            "diff",
            "tests/fixtures/diff_old_oas3.json",
            "tests/fixtures/diff_new_oas3.json",
            "--exclude-extension",
            "internal=true",
            "-o",
            out_str,
        ],
        &[
            "diff",
            "tests/fixtures/diff_old_oas3.json",
            "tests/fixtures/diff_new_oas3.json",
            "--exclude-extension",
            "x-=true",
            "-o",
            out_str,
        ],
        &[
            "diff",
            "tests/fixtures/diff_old_oas3.json",
            "tests/fixtures/diff_new_oas3.json",
            "--exclude-extension",
            "deprecated=true",
            "-o",
            out_str,
        ],
        // --include-extensions on Markdown or --contract 1
        &[
            "diff",
            "tests/fixtures/diff_old_oas3.json",
            "tests/fixtures/diff_new_oas3.json",
            "--include-extensions",
            "x-internal",
            "-o",
            out_str,
        ],
        &[
            "diff",
            "tests/fixtures/diff_old_oas3.json",
            "tests/fixtures/diff_new_oas3.json",
            "--format",
            "json",
            "--contract",
            "1",
            "--include-extensions",
            "x-internal",
            "-o",
            out_str,
        ],
        // Invalid extension names on --include-extensions
        &[
            "diff",
            "tests/fixtures/diff_old_oas3.json",
            "tests/fixtures/diff_new_oas3.json",
            "--format",
            "json",
            "--include-extensions",
            "internal",
            "-o",
            out_str,
        ],
        &[
            "diff",
            "tests/fixtures/diff_old_oas3.json",
            "tests/fixtures/diff_new_oas3.json",
            "--format",
            "json",
            "--include-extensions",
            "",
            "-o",
            out_str,
        ],
        // Rejected on GraphQL
        &[
            "diff",
            "tests/fixtures/graphql/spacex-land-64a7fa9.graphql",
            "tests/fixtures/graphql/spacex-land-0a482d1.graphql",
            "--exclude-extension",
            "x-internal=true",
            "-o",
            out_str,
        ],
        &[
            "diff",
            "tests/fixtures/graphql/spacex-land-64a7fa9.graphql",
            "tests/fixtures/graphql/spacex-land-0a482d1.graphql",
            "--format",
            "json",
            "--include-extensions",
            "x-internal",
            "-o",
            out_str,
        ],
        // Rejected on Protobuf
        &[
            "diff",
            "tests/fixtures/protobuf/health-v1.0.0.pb",
            "tests/fixtures/protobuf/health-v1.20.0.pb",
            "--exclude-extension",
            "x-internal=true",
            "-o",
            out_str,
        ],
        &[
            "diff",
            "tests/fixtures/protobuf/health-v1.0.0.pb",
            "tests/fixtures/protobuf/health-v1.20.0.pb",
            "--format",
            "json",
            "--include-extensions",
            "x-internal",
            "-o",
            out_str,
        ],
    ];

    for args in cases {
        let out = vimanam().args(*args).output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(1),
            "expected exit 1 for {args:?}, stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !out_file.exists(),
            "output file must not be created on validation failure for {args:?}"
        );
    }
}

#[test]
fn exclude_extension_cli_does_not_leak_excluded_undeclared_tags_or_shift_untagged_ops() {
    let dir = tempfile::tempdir().unwrap();

    // Case 1: sole-bearer undeclared tag `"InternalAdmin"` on excluded op
    let old1 = dir.path().join("sole_old.json");
    let new1 = dir.path().join("sole_new.json");
    fs::write(
        &old1,
        serde_json::to_vec_pretty(&json!({
            "openapi": "3.0.3",
            "info": {"title": "LeakCheck", "version": "1.0.0"},
            "paths": {
                "/admin": {"get": {
                    "tags": ["InternalAdmin"],
                    "x-internal": true,
                    "responses": {"200": {"description": "ok"}}
                }},
                "/public": {"get": {
                    "tags": ["Public"],
                    "responses": {"200": {"description": "ok"}}
                }}
            }
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        &new1,
        serde_json::to_vec_pretty(&json!({
            "openapi": "3.0.3",
            "info": {"title": "LeakCheck", "version": "1.0.0"},
            "paths": {
                "/public": {"get": {
                    "tags": ["Public"],
                    "responses": {"200": {"description": "ok"}}
                }}
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let out1 = vimanam()
        .args(["diff"])
        .arg(&old1)
        .arg(&new1)
        .args([
            "--format",
            "json",
            "--exclude-extension",
            "x-internal=true",
            "--report",
        ])
        .output()
        .unwrap();
    assert!(out1.status.success());
    let json1: Value = serde_json::from_slice(&out1.stdout).unwrap();
    assert_eq!(json1["changes"], json!([]));
    let text1 = String::from_utf8(out1.stdout).unwrap();
    assert!(
        !text1.contains("InternalAdmin"),
        "InternalAdmin leaked into v2 JSON: {text1}"
    );

    // Case 2: untagged public op surviving after excluded op's undeclared tag disappears
    let old2 = dir.path().join("untagged_old.json");
    let new2 = dir.path().join("untagged_new.json");
    fs::write(
        &old2,
        serde_json::to_vec_pretty(&json!({
            "openapi": "3.0.3",
            "info": {"title": "UntaggedCheck", "version": "1.0.0"},
            "paths": {
                "/admin": {"get": {
                    "tags": ["InternalOnly"],
                    "x-internal": true,
                    "responses": {"200": {"description": "ok"}}
                }},
                "/health": {"get": {
                    "operationId": "getHealth",
                    "responses": {"200": {"description": "ok"}}
                }}
            }
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        &new2,
        serde_json::to_vec_pretty(&json!({
            "openapi": "3.0.3",
            "info": {"title": "UntaggedCheck", "version": "1.0.0"},
            "paths": {
                "/health": {"get": {
                    "operationId": "getHealth",
                    "responses": {"200": {"description": "ok"}}
                }}
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let out2 = vimanam()
        .args(["diff"])
        .arg(&old2)
        .arg(&new2)
        .args([
            "--format",
            "json",
            "--exclude-extension",
            "x-internal=true",
            "--report",
            "--fail-on-breaking",
        ])
        .output()
        .unwrap();
    assert!(out2.status.success());
    let json2: Value = serde_json::from_slice(&out2.stdout).unwrap();
    assert_eq!(json2["changes"], json!([]));
    for row in json2["deltas"]["hygiene"].as_array().unwrap() {
        assert_eq!(row["old"], row["new"], "hygiene drift on {row}");
    }
    assert_eq!(
        json2["deltas"]["tokens"]["old"],
        json2["deltas"]["tokens"]["new"]
    );

    // Case 3: excluded op appears before `"Users"` and shares undeclared tag `"Billing"`
    // with a later public op, while untagged `GET /health` survives. Deleting the excluded
    // op must rebuild post-filter service order `["Users", "Billing"]`, producing zero
    // diff changes and a 0 token delta under `--exclude-extension x-internal=true --report`.
    let old3 = dir.path().join("order_old.json");
    let new3 = dir.path().join("order_new.json");
    fs::write(
        &old3,
        serde_json::to_vec_pretty(&json!({
            "openapi": "3.0.3",
            "info": {"title": "OrderCheck", "version": "1.0.0"},
            "paths": {
                "/admin/billing": {"get": {
                    "tags": ["Billing"],
                    "x-internal": true,
                    "responses": {"200": {"description": "ok"}}
                }},
                "/users": {"get": {
                    "tags": ["Users"],
                    "responses": {"200": {"description": "ok"}}
                }},
                "/billing": {"get": {
                    "tags": ["Billing"],
                    "responses": {"200": {"description": "ok"}}
                }},
                "/health": {"get": {
                    "operationId": "getHealth",
                    "responses": {"200": {"description": "ok"}}
                }}
            }
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        &new3,
        serde_json::to_vec_pretty(&json!({
            "openapi": "3.0.3",
            "info": {"title": "OrderCheck", "version": "1.0.0"},
            "paths": {
                "/users": {"get": {
                    "tags": ["Users"],
                    "responses": {"200": {"description": "ok"}}
                }},
                "/billing": {"get": {
                    "tags": ["Billing"],
                    "responses": {"200": {"description": "ok"}}
                }},
                "/health": {"get": {
                    "operationId": "getHealth",
                    "responses": {"200": {"description": "ok"}}
                }}
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let out3 = vimanam()
        .args(["diff"])
        .arg(&old3)
        .arg(&new3)
        .args([
            "--format",
            "json",
            "--exclude-extension",
            "x-internal=true",
            "--report",
            "--fail-on-breaking",
        ])
        .output()
        .unwrap();
    assert!(
        out3.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out3.stderr)
    );
    let json3: Value = serde_json::from_slice(&out3.stdout).unwrap();
    assert_eq!(json3["changes"], json!([]));
    for row in json3["deltas"]["hygiene"].as_array().unwrap() {
        assert_eq!(row["old"], row["new"], "hygiene drift on {row}");
    }
    let tokens_old = json3["deltas"]["tokens"]["old"].as_u64().unwrap();
    let tokens_new = json3["deltas"]["tokens"]["new"].as_u64().unwrap();
    assert_eq!(tokens_new as i64 - tokens_old as i64, 0);

    let md3 = vimanam()
        .args(["diff"])
        .arg(&old3)
        .arg(&new3)
        .args([
            "--exclude-extension",
            "x-internal=true",
            "--report",
            "--fail-on-breaking",
        ])
        .output()
        .unwrap();
    assert!(
        md3.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&md3.stderr)
    );
    let md3_text = String::from_utf8(md3.stdout).unwrap();
    assert!(
        md3_text.contains(&format!("{tokens_old} → {tokens_new} (0)")),
        "expected zero token delta in Markdown report, got:\n{md3_text}"
    );
}
