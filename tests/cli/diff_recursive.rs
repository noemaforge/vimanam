//! Found by the Lean `$ref` reference model (`formal/`): a one-sided expansion
//! of a recursive component cut by component name (#187), and a `definitions`
//! entry that does not deserialise dropped from the comparison (#188). The
//! inputs are the pinned cases in `formal/refdiff/cases/r8-*`, whose model
//! output is pinned in `formal/refdiff/expected/`.
use crate::common::{vimanam, write_spec};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const CASES: &str = "formal/refdiff/cases";

/// `vimanam diff --fail-on-breaking --format json --contract 1` on a pinned
/// case: the records as sorted `(pointer, severity)` and the exit code.
fn case(name: &str) -> (Vec<(String, String)>, i32) {
    let output = vimanam()
        .arg("diff")
        .arg(format!("{CASES}/{name}.old.json"))
        .arg(format!("{CASES}/{name}.new.json"))
        .args(["--fail-on-breaking", "--format", "json", "--contract", "1"])
        .output()
        .unwrap();
    let doc: Value = serde_json::from_slice(&output.stdout).unwrap();
    let mut records: Vec<(String, String)> = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| {
            (
                change["details"]["schema_change"]["pointer"]
                    .as_str()
                    .unwrap()
                    .to_string(),
                change["severity"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    records.sort();
    (records, output.status.code().unwrap())
}

fn records(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = expected
        .iter()
        .map(|(pointer, severity)| (pointer.to_string(), severity.to_string()))
        .collect();
    out.sort();
    out
}

/// Asserts a case in every direction and position: `req`/`resp`, each also
/// reversed (`-rev`).
fn assert_case(
    stem: &str,
    expect: impl Fn(bool, bool) -> (Vec<(&'static str, &'static str)>, i32),
) {
    for request in [true, false] {
        for reversed in [false, true] {
            let name = format!(
                "{stem}-{}{}",
                if request { "req" } else { "resp" },
                if reversed { "-rev" } else { "" }
            );
            let (expected, code) = expect(request, reversed);
            assert_eq!(case(&name), (records(&expected), code), "{name}");
        }
    }
}

// ── #187: one-sided expansion is cut on a recurring pair, not a name ──────

#[test]
fn a_recursive_component_unrolled_inline_is_no_change() {
    // `B` is recursive through `data`; one side writes it as `$ref B`, the
    // other unrolls it inline once. The name cut reported `/type` added
    // (Breaking, exit 3) and a literal `$ref` removed.
    assert_case("r8-unroll", |_, _| (vec![], 0));
}

#[test]
fn a_change_beneath_the_old_name_cut_is_reported() {
    // As above, with `data.data.x` changed in the unrolled copy: the one
    // real change, where the name cut reported the cut site instead.
    assert_case("r8-unroll-deep", |_, _| {
        (
            vec![(
                "/properties/data/properties/data/properties/x/type",
                "breaking",
            )],
            3,
        )
    });
}

#[test]
fn a_break_beneath_the_old_name_cut_fails_the_gate() {
    // `B` has no `type`, so the cut site gave only Review and Non-breaking
    // records and `--fail-on-breaking` exited 0 in one direction.
    assert_case("r8-hidden", |_, _| {
        (vec![("/properties/data/properties/x/type", "breaking")], 3)
    });
}

#[test]
fn the_issue_repro_reports_the_changes_beneath_the_alias() {
    // #187's repro: `$ref Page` (an alias for the recursive `B`) to `$ref C`,
    // whose `data.data` is a string.
    assert_case("r8-cut", |_, reversed| {
        // Properties dropped from a request or a response are Breaking;
        // added ones (the reversed pairs) are not.
        let gone = if reversed { "non_breaking" } else { "breaking" };
        (
            vec![
                ("/$ref", "review"),
                ("/properties/data/properties/data/type", "breaking"),
                ("/properties/data/properties/data/properties/data", gone),
                ("/properties/data/properties/data/properties/x", gone),
                ("/properties/data/properties/x", gone),
            ],
            3,
        )
    });
}

// ── #188: an unparseable `definitions` entry is compared as written ──────

#[test]
fn a_change_inside_an_unparseable_definition_is_reported() {
    // `Bad.required` is a string, so `Bad` is not a valid schema; its
    // property `a` changes type. Before: "No changes.", exit 0.
    assert_case("r8-bad-def", |_, _| {
        (vec![("/properties/a/type", "breaking")], 3)
    });
}

#[test]
fn a_definition_unparseable_on_one_side_is_compared_as_written() {
    // Valid on one side, `nullable: "yes"` on the other. The `nullable`
    // change is one the table leaves to review; inside an invalid entry it
    // fails closed.
    assert_case("r8-bad-def-oneside", |_, _| {
        (
            vec![
                ("/properties/a/nullable", "breaking"),
                ("/properties/a/type", "breaking"),
            ],
            3,
        )
    });
}

#[test]
fn the_diff_report_and_stderr_name_an_unparseable_definition() {
    let output = vimanam()
        .arg("diff")
        .arg(format!("{CASES}/r8-bad-def-oneside-resp.old.json"))
        .arg(format!("{CASES}/r8-bad-def-oneside-resp.new.json"))
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    let warning = "`/definitions/Bad` in the new spec is not a valid schema \
                   (invalid type: string \"yes\", expected a boolean); \
                   it was compared as written";
    assert!(
        stdout.starts_with(&format!(
            "# API Diff: t 1 → 1\n\n> **Warning:** {warning}.\n\n"
        )),
        "{stdout}"
    );
    assert!(!stdout.contains("in the old spec"), "{stdout}");
    assert!(
        stderr.ends_with(&format!("vimanam: warning: {warning}\n")),
        "{stderr}"
    );
}

#[test]
fn rendering_still_leaves_an_unparseable_definition_out() {
    let output = vimanam()
        .arg(format!("{CASES}/r8-bad-def-resp.old.json"))
        .args(["--detail", "full", "--include-schemas", "--no-report"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(!stdout.contains("## Schema Definitions"), "{stdout}");
}

#[test]
fn a_change_the_table_cannot_classify_inside_an_unparseable_definition_fails_closed() {
    // `properties` turned into an array (only on one side), and an entry
    // that is a number (5 -> 6): Review for a valid schema, Breaking here.
    assert_case("r9-bad-def-props-array", |_, _| {
        (vec![("/properties", "breaking")], 3)
    });
    assert_case("r9-bad-def-nonobj", |_, _| (vec![("", "breaking")], 3));
}

/// What is beside a reference to an entry that is no schema (`"s"`, `5`, a list)
/// does not hide that it is none: replaced by `{}` it fails closed, described or
/// not (second review of #287). What is only described anew is no change.
#[test]
fn siblings_do_not_hide_an_entry_that_is_no_schema() {
    let places = [
        "alias",
        "bare",
        "described",
        "length",
        "list",
        "nullable",
        "number",
    ];
    let mut expected: Vec<(String, String)> = places
        .iter()
        .flat_map(|place| vec![(format!("/properties/{place}"), "breaking".to_owned()); 2])
        .collect();
    expected.sort();
    for name in ["r20-bad-def-siblings", "r20-bad-def-siblings-rev"] {
        let (mut found, code) = case(name);
        found.sort();
        assert_eq!((found, code), (expected.clone(), 3), "{name}");
    }
}

/// Any other keyword beside the reference does not hide it either: what is compared
/// with such an entry fails closed, though the two may read alike.
#[test]
fn a_keyword_beside_an_entry_that_is_no_schema_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let string = json!({"type": "string"});
    let beside = json!({"$ref": "#/definitions/B", "type": "string"});
    let [old, new] = [("old.json", &beside), ("new.json", &string)].map(|(name, schema)| {
        let document = json!({
            "swagger": "2.0", "info": {"title": "t", "version": "1"},
            "paths": {"/a": {"get": {"responses": {"200": {
                "description": "ok", "schema": schema
            }}}}},
            "definitions": {"B": "s"},
        });
        write_spec(&dir, name, &document)
    });
    for (old, new) in [(&old, &new), (&new, &old)] {
        vimanam()
            .args(["diff", old, new, "--fail-on-breaking"])
            .assert()
            .code(3);
    }
}

#[test]
fn the_v2_report_lists_unparseable_definitions_only_when_there_are_any() {
    let run = |name: &str| -> Value {
        let output = vimanam()
            .arg("diff")
            .arg(format!("{CASES}/{name}.old.json"))
            .arg(format!("{CASES}/{name}.new.json"))
            .args(["--format", "json"])
            .output()
            .unwrap();
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let doc = run("r8-bad-def-oneside-resp");
    assert_eq!(doc["warnings"][0]["code"], "unparsed_definition");
    assert_eq!(doc["warnings"][0]["spec"], "new");
    assert_eq!(doc["warnings"][0]["pointer"], "/definitions/Bad");
    assert_eq!(doc["warnings"].as_array().unwrap().len(), 1);
    let kinds: Vec<&str> = doc["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| change["native_kind"].as_str().unwrap())
        // The named-type surface lists valid schemas only, so it also sees
        // `Bad` leave it (`surface_changed`, `type_removed`).
        .filter(|kind| *kind != "surface_changed")
        .collect();
    assert_eq!(kinds, ["unparsed_definition_changed"; 2]);
    assert!(run("r8-unroll-resp").get("warnings").is_none());
    // `--omit-surfaces` keeps them.
    let output = vimanam()
        .arg("diff")
        .arg(format!("{CASES}/r8-bad-def-oneside-resp.old.json"))
        .arg(format!("{CASES}/r8-bad-def-oneside-resp.new.json"))
        .args(["--format", "json", "--omit-surfaces"])
        .output()
        .unwrap();
    let omitted: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(omitted["warnings"], doc["warnings"]);
}

#[test]
fn an_unparseable_definition_name_is_encoded_and_fenced() {
    let dir = tempfile::tempdir().unwrap();
    let spec = json!({
        "openapi": "3.0.0", "info": {"title": "t", "version": "1"},
        "paths": {"/a": {"post": {"responses": {"200": {"description": "ok",
            "content": {"application/json": {"schema": {"$ref": "#/definitions/a~1b`c"}}}}}}}},
        "definitions": {"a/b`c\nd": {"required": "x"}, "a/b`c": {"required": "x"}}
    });
    let path = write_spec(&dir, "s.json", &spec);
    let output = vimanam().args(["diff", &path, &path]).output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("> **Warning:** ``/definitions/a~1b`c`` in the old spec"),
        "{stdout}"
    );
    assert!(
        stdout.contains("``/definitions/a~1b`c\\nd`` in the new spec"),
        "{stdout}"
    );
    // Every warning stays on one line.
    assert_eq!(
        stdout.lines().filter(|line| line.starts_with("> ")).count(),
        4,
        "{stdout}"
    );
}

/// `gen_blow` from the #195 review: the old body is `$ref A0`, each `Ai` a
/// two-level object whose `p0..p{width}` lead to `A(i+1 mod old)`; the new
/// body is a one-level inline object leading to `B0`, each `Bj` the same
/// shape leading to `B(j+1 mod new)`. The two expansions branch until the
/// compared pair recurs, `old * new` levels down.
fn blow(old: usize, new: usize, width: usize) -> (Value, Value) {
    let two = |next: usize, prefix: &str| {
        let props = |inner: Value| -> Value {
            (0..width)
                .map(|i| (format!("p{i}"), inner.clone()))
                .collect()
        };
        let reference = json!({"$ref": format!("#/components/schemas/{prefix}{next}")});
        let inner = json!({"type": "object", "properties": props(reference)});
        json!({"type": "object", "properties": props(inner)})
    };
    let spec = |schemas: Value, body: Value| {
        json!({"openapi": "3.0.0", "info": {"title": "t", "version": "1"},
            "paths": {"/x": {"post": {
                "requestBody": {"content": {"application/json": {"schema": body}}},
                "responses": {"200": {"description": "ok"}}}}},
            "components": {"schemas": schemas}})
    };
    let olds: serde_json::Map<String, Value> = (0..old)
        .map(|i| (format!("A{i}"), two((i + 1) % old, "A")))
        .collect();
    let news: serde_json::Map<String, Value> = (0..new)
        .map(|j| (format!("B{j}"), two((j + 1) % new, "B")))
        .collect();
    let body: serde_json::Map<String, Value> = (0..width)
        .map(|i| (format!("p{i}"), json!({"$ref": "#/components/schemas/B0"})))
        .collect();
    (
        spec(
            Value::Object(olds),
            json!({"$ref": "#/components/schemas/A0"}),
        ),
        spec(
            Value::Object(news),
            json!({"type": "object", "properties": body}),
        ),
    )
}

/// Runs `vimanam args`, killing it and failing the test once `limit` has
/// passed (a regression must fail fast, not hang the suite): the exit code
/// and stdout.
fn bounded(args: &[&str], limit: Duration) -> (i32, Vec<u8>) {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("stdout");
    let mut child = std::process::Command::new(assert_cmd::cargo::cargo_bin("vimanam"))
        .args(args)
        .stdout(std::fs::File::create(&out).unwrap())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "`vimanam {}` did not finish within {limit:?}",
                args.join(" ")
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    (status.code().unwrap(), std::fs::read(&out).unwrap())
}

#[test]
fn facing_reference_cycles_stay_within_the_expansion_budget() {
    // Without a budget 3/4 cycles (width 2) did not finish in a minute and
    // 9/10 grows without bound; with it each is a fraction of a second in a
    // release build. Past the budget the reference is compared as written,
    // so the cut shows as a Breaking `$ref` record (fails closed), never as
    // nothing.
    for (old, new) in [(3, 4), (9, 10)] {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = blow(old, new, 2);
        let (a, b) = (
            write_spec(&dir, "old.json", &a),
            write_spec(&dir, "new.json", &b),
        );
        let (code, stdout) = bounded(
            &[
                "diff",
                &a,
                &b,
                "--fail-on-breaking",
                "--format",
                "json",
                "--contract",
                "1",
            ],
            Duration::from_secs(30),
        );
        assert_eq!(code, 3, "{old}/{new}");
        let doc: Value = serde_json::from_slice(&stdout).unwrap();
        assert!(
            doc["changes"].as_array().unwrap().iter().any(|change| {
                change["details"]["schema_change"]["pointer"]
                    .as_str()
                    .is_some_and(|pointer| pointer.ends_with("/$ref"))
            }),
            "{old}/{new}: no visible cut"
        );
    }
    // Under the budget, the same shapes unrolled differently are no change.
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = blow(2, 5, 1);
    let (a, b) = (
        write_spec(&dir, "old.json", &a),
        write_spec(&dir, "new.json", &b),
    );
    let output = vimanam()
        .args(["diff", &a, &b, "--fail-on-breaking"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn past_the_expansion_cap_the_reference_is_compared_as_written() {
    // 5/7 cycles of width 1: a no-op unroll whose pair recurs only past 64
    // one-sided expansions. Compared as written there, as the model does,
    // and failing closed: the `$ref` record is Breaking, never Review.
    let (records, code) = case("r9-cap");
    assert_eq!(code, 3);
    assert!(
        records
            .iter()
            .any(|(pointer, severity)| pointer.ends_with("/$ref") && severity == "breaking")
    );
    assert!(records.iter().all(|(_, severity)| severity != "review"));
}

#[test]
fn one_sided_expansion_of_an_unparseable_definition_fails_closed() {
    // The use writes `$ref Bad` on one side and an inline schema on the
    // other, so `Bad` (not a valid schema) is expanded in place and its
    // changes belong to the use: they fail closed there too (#195 round 2).
    for stem in [
        "r10-reqstr-add",
        "r10-propsarr",
        "r10-enum-str",
        "r10-nonobj5",
        "r10-nonobjarr",
    ] {
        for position in ["req", "resp"] {
            for reversed in ["", "-rev"] {
                let name = format!("{stem}-{position}{reversed}");
                let (records, code) = case(&name);
                assert_eq!(code, 3, "{name}: {records:?}");
                assert!(
                    records.iter().all(|(_, severity)| severity != "review"),
                    "{name}: {records:?}"
                );
            }
        }
    }
    let (records, _) = case("r10-reqstr-add-req");
    assert_eq!(records, [("/required".to_string(), "breaking".to_string())]);
}

#[test]
fn a_change_hidden_past_the_expansion_budget_fails_closed() {
    // `a` spends the budget on a no-op (4094 or 4095 one-sided expansions
    // and the one into `W`); `z` is `$ref Z` against an inline copy whose
    // `f` changed type. One under the budget the real change is seen; at
    // the budget `z` is refused and compared as written, and its `$ref`
    // record is Breaking, so the gate still fails (main and this PR's
    // round-1 head exited 0 there).
    let (records, code) = case("r9-budget-edge-4094");
    assert_eq!(code, 3);
    assert_eq!(
        records,
        [(
            "/properties/z/properties/f/type".to_string(),
            "breaking".to_string()
        )]
    );
    for name in ["r9-budget-edge-4095", "r9-budget-edge-4095-rev"] {
        let (records, code) = case(name);
        assert_eq!(code, 3, "{name}");
        assert!(
            records.contains(&("/properties/z/$ref".to_string(), "breaking".to_string())),
            "{name}: {records:?}"
        );
    }
}

/// The records of a pinned case whose pointer is `pointer`, or beneath it.
fn beneath(records: &[(String, String)], pointer: &str) -> Vec<(String, String)> {
    let within = |found: &str| {
        found
            .strip_prefix(pointer)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    records
        .iter()
        .filter(|(found, _)| within(found))
        .cloned()
        .collect()
}

#[test]
fn a_position_too_large_to_inline_is_one_breaking_change() {
    // Eight schemas that all reference each other, under `if`: inlining them
    // writes one copy per path between them. The leaf that changed is not
    // looked for, so the position fails closed; `$defs/d` beside it is small
    // and compared as before.
    for name in ["r17-inline-limit-if", "r17-inline-limit-if-resp"] {
        let (found, code) = case(name);
        assert_eq!(code, 3, "{name}");
        assert_eq!(
            found,
            records(&[("/if", "breaking"), ("/$defs/d/type", "review")]),
            "{name}"
        );
    }
}

#[test]
fn past_the_limit_only_what_would_be_compared_counts_as_a_change() {
    // Annotations, the order of a set, and how a number is written are no
    // change below the limit, so not past it either.
    for name in ["note-here", "set-order", "number"] {
        let (found, code) = case(&format!("r17-inline-limit-{name}"));
        assert_eq!((found, code), (records(&[]), 0), "{name}");
    }
    let (found, code) = case("r17-inline-limit-note-there");
    assert_eq!(
        (found, code),
        (records(&[("/maxLength", "non_breaking")]), 0)
    );
    // Inside data a description is a value like any other.
    let (found, code) = case("r17-inline-limit-note-in-data");
    assert_eq!((found, code), (records(&[("/default", "breaking")]), 3));
}

#[test]
fn a_schema_that_accepts_nothing_hides_what_is_beneath_it() {
    let (found, code) = case("r17-inline-limit-never-both");
    assert_eq!((found, code), (records(&[]), 0));
    let (found, code) = case("r17-inline-limit-never-one");
    assert_eq!(
        (found, code),
        (records(&[("/properties/z", "non_breaking")]), 0)
    );
    // A property that is only called `not` does not.
    let (found, code) = case("r17-inline-limit-not-property");
    assert_eq!(
        (found, code),
        (records(&[("/properties/not/default", "breaking")]), 3)
    );
}

#[test]
fn only_a_certain_match_is_skipped() {
    // Beside a reference to `true`, even a description decides what inlining
    // gives, and references in a set may sort differently once inlined.
    let (found, _) = case("r17-inline-limit-note-beside-true");
    assert_eq!(found, records(&[("/if/allOf/0", "review")]));
    let (found, _) = case("r17-inline-limit-set-of-references");
    assert_eq!(
        found,
        records(&[
            ("/default/enum/1/title", "review"),
            ("/if/enum/0/title", "review")
        ])
    );
    // Only a description differs behind both. No certificate covers a set of
    // references read as part of a schema, so that one is reported.
    let (found, _) = case("r17-inline-limit-set-beside-note");
    assert_eq!(found, records(&[("/properties/set/if", "breaking")]));
    // A list where a map belongs, or the reverse, in an entry that is not a
    // valid schema: nothing in it is canonicalised, so its annotations count.
    let (found, code) = case("r17-inline-limit-malformed");
    assert_eq!(code, 3);
    assert_eq!(
        found,
        records(&[
            ("/allOf/k/$defs/q/description", "breaking"),
            ("/allOf/k/if/example", "breaking"),
            ("/properties/0/if/title", "breaking"),
        ])
    );
}

#[test]
fn a_walk_with_nothing_left_still_compares_what_holds_no_reference() {
    for (name, z) in [
        (
            "minimum",
            records(&[("/properties/z/minimum", "non_breaking")]),
        ),
        ("title", records(&[])),
        ("nullable", records(&[])),
    ] {
        let (found, _) = case(&format!("r17-inline-limit-spent-{name}"));
        assert_eq!(beneath(&found, "/properties/z"), z, "{name}");
    }
}

#[test]
fn consts_and_sets_share_the_budget_of_a_walk() {
    for name in ["many-consts", "set-budget-order"] {
        let (found, code) = case(&format!("r17-inline-limit-{name}"));
        assert_eq!(code, 3, "{name}");
        for severity in ["review", "breaking"] {
            assert!(
                found.iter().any(|(_, found)| found == severity),
                "{name}: some compared, the rest cut: {found:?}"
            );
        }
    }
}

#[test]
fn a_diff_of_many_tangled_schemas_is_bounded_as_a_whole() {
    // Each of forty schemas may use a walk's budget of its own. The diff stops
    // inlining before all of them have, and reports the rest as not compared.
    let doc = |leaf: &str| {
        let tangle = |name: &str| -> serde_json::Map<String, Value> {
            (0..6)
                .map(|i| {
                    let properties: serde_json::Map<String, Value> = (0..6)
                        .filter(|j| *j != i)
                        .map(|j| {
                            let target = format!("#/components/schemas/{name}{j}");
                            (format!("p{j}"), json!({"$ref": target}))
                        })
                        .collect();
                    (format!("{name}{i}"), json!({"properties": properties}))
                })
                .collect()
        };
        let mut schemas = tangle("C");
        // The one change in each position: little of what is inlined stays in
        // the report, which has a limit of its own.
        schemas.insert("L".into(), json!({"type": leaf}));
        let leaf = json!({"$ref": "#/components/schemas/L"});
        let mut uses = serde_json::Map::new();
        for n in 0..40 {
            let positions: serde_json::Map<String, Value> = (0..40)
                .map(|i| {
                    let target = format!("#/components/schemas/C{}", i % 6);
                    let both = json!({"allOf": [{"$ref": target}, leaf]});
                    (format!("q{i}"), json!({"if": both}))
                })
                .collect();
            schemas.insert(format!("U{n}"), json!({"properties": positions}));
            let target = format!("#/components/schemas/U{n}");
            uses.insert(format!("u{n}"), json!({"$ref": target}));
        }
        json!({
            "openapi": "3.1.0",
            "info": {"title": "t", "version": "1"},
            "paths": {"/a": {"post": {
                "requestBody": {"content": {"application/json": {"schema": {"properties": uses}}}},
                "responses": {"200": {"description": "ok"}}
            }}},
            "components": {"schemas": schemas}
        })
    };
    let dir = tempfile::tempdir().unwrap();
    for (name, leaf) in [("old.json", "string"), ("new.json", "integer")] {
        std::fs::write(dir.path().join(name), doc(leaf).to_string()).unwrap();
    }
    let output = vimanam()
        .arg("diff")
        .arg(dir.path().join("old.json"))
        .arg(dir.path().join("new.json"))
        .args(["--format", "json", "--contract", "1"])
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let text = report.to_string();
    assert!(text.contains("\"U0\"") && text.contains("\"U39\""));
    let cut = |name: &str| {
        report["changes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|change| change.to_string().contains(&format!("\"{name}\"")))
            .filter(|change| change.to_string().contains("expansion_cut"))
            .count()
    };
    assert_eq!(cut("U39"), 40, "nothing is left for the last one");
    assert!(cut("U0") < 40, "the first one has a whole budget");
}

#[test]
fn a_position_too_large_to_inline_that_cannot_differ_is_no_change() {
    // The same eight schemas, unchanged: only the unrelated change is there.
    let (found, code) = case("r17-inline-limit-stable");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0], ("/maxLength".to_owned(), "breaking".to_owned()));
    assert_eq!(code, 3);
}

#[test]
fn a_set_member_or_const_too_large_to_inline_fails_closed() {
    let (found, code) = case("r17-inline-limit-sets");
    assert_eq!(code, 3);
    for pointer in ["/properties/both/enum", "/properties/const/const"] {
        let at = beneath(&found, pointer);
        assert_eq!(at.len(), 1, "{pointer}: {found:?}");
        assert_eq!(at[0].1, "breaking", "{pointer}");
    }
}

#[test]
fn positions_that_fit_one_by_one_share_the_expansion_budget() {
    // Twelve positions, each small enough. The first ones are compared; once
    // they have used up the budget the rest fail closed, also where nothing
    // but a small schema is left to compare.
    let (found, code) = case("r17-inline-limit-total");
    assert_eq!(code, 3);
    assert!(
        beneath(&found, "/properties/p00/if")
            .iter()
            .all(|(_, severity)| severity == "review"),
        "{found:?}"
    );
    for pointer in ["/properties/p11/if", "/properties/q/if"] {
        assert_eq!(
            beneath(&found, pointer),
            records(&[(pointer, "breaking")]),
            "{found:?}"
        );
    }
}

#[test]
fn a_position_that_was_not_compared_is_described_as_such() {
    let output = vimanam()
        .arg("diff")
        .arg(format!("{CASES}/r17-inline-limit-if.old.json"))
        .arg(format!("{CASES}/r17-inline-limit-if.new.json"))
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains(
            "`/if` `{\"$ref\":\"#/components/schemas/C0\"}` not compared; \
             fails closed: `$ref` expansion limit reached"
        ),
        "{stdout}"
    );
}

#[test]
fn what_a_report_holds_on_to_is_bounded_too() {
    // An `if` that is replaced is a change with everything inlined in it. Kept
    // for every schema, or copied for every body that shares one comparison,
    // that alone would be hundreds of megabytes from a small spec.
    let tangle: serde_json::Map<String, Value> = (0..6)
        .map(|i| {
            let properties: serde_json::Map<String, Value> = (0..6)
                .filter(|j| *j != i)
                .map(|j| {
                    let target = format!("#/components/schemas/C{j}");
                    (format!("p{j}"), json!({"$ref": target}))
                })
                .collect();
            (format!("C{i}"), json!({"properties": properties}))
        })
        .collect();
    let position = |old: bool| {
        if old {
            json!({"$ref": "#/components/schemas/C0"})
        } else {
            json!({"type": "string"})
        }
    };
    let holder = |old: bool| {
        let positions: serde_json::Map<String, Value> = (0..20)
            .map(|i| (format!("q{i}"), json!({"if": position(old)})))
            .collect();
        json!({"properties": positions})
    };
    let doc = |old: bool, shared: bool| {
        let mut schemas = tangle.clone();
        let mut paths = serde_json::Map::new();
        for n in 0..60 {
            let schema = if shared {
                holder(old)
            } else {
                schemas.insert(format!("U{n}"), holder(old));
                json!({"$ref": format!("#/components/schemas/U{n}")})
            };
            let operation = json!({"post": {
                "requestBody": {"content": {"application/json": {"schema": schema}}},
                "responses": {"200": {"description": "ok"}}
            }});
            paths.insert(format!("/a{n:02}"), operation);
        }
        json!({
            "openapi": "3.1.0",
            "info": {"title": "t", "version": "1"},
            "paths": paths,
            "components": {"schemas": schemas}
        })
    };
    let dir = tempfile::tempdir().unwrap();
    for shared in [false, true] {
        let old = write_spec(&dir, "old.json", &doc(true, shared));
        let new = write_spec(&dir, "new.json", &doc(false, shared));
        let output = vimanam()
            .args(["diff", &old, &new, "--format", "json", "--contract", "1"])
            .output()
            .unwrap();
        let size = output.stdout.len() >> 20;
        assert!(size < 48, "shared: {shared}, {size} MiB");
        // Every position is in the report, compared or not.
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        let positions: std::collections::BTreeSet<(String, String)> = report["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|change| {
                let pointer = change["details"]["schema_change"]["pointer"].as_str();
                let pointer = pointer.unwrap().split("/if").next().unwrap().to_owned();
                (change["endpoint"].to_string(), pointer)
            })
            .collect();
        assert_eq!(positions.len(), 60 * 20, "shared: {shared}");
    }
}

/// `T0` to `T12`, each `allOf` the next one twice: 4,096 copies of `T12`.
fn doubling(prefix: &str) -> serde_json::Map<String, Value> {
    let mut schemas: serde_json::Map<String, Value> = (0..12)
        .map(|i| {
            let next = json!({"$ref": format!("{prefix}T{}", i + 1)});
            (format!("T{i}"), json!({"allOf": [next, next]}))
        })
        .collect();
    schemas.insert("T12".into(), json!({"type": "string"}));
    schemas
}

fn diff_json(old: &Value, new: &Value, contract: &str) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", old);
    let new = write_spec(&dir, "new.json", new);
    let args = ["diff", &old, &new, "--format", "json", "--contract"];
    let output = vimanam().args(args).arg(contract).output().unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    report["changes"].as_array().unwrap().clone()
}

#[test]
fn a_deprecation_behind_a_position_too_large_to_inline_is_reported_there() {
    // `P` is no named type, so no fact of its own says that it is deprecated,
    // and the diff itself sees no change: `deprecated` is an annotation.
    let doc = |deprecated: bool, schema: Value| {
        let mut hidden = json!({"allOf": [{"$ref": "#/components/schemas/T0"}]});
        if deprecated {
            hidden["deprecated"] = json!(true);
        }
        json!({
            "openapi": "3.1.0",
            "info": {"title": "t", "version": "1"},
            "paths": {"/a": {"get": {"responses": {"200": {"description": "ok",
                "content": {"application/json": {"schema": schema}}}}}}},
            "components": {"schemas": doubling("#/components/schemas/")},
            "x-defs": {"P": hidden}
        })
    };
    let hidden = json!({"$ref": "#/x-defs/P"});
    for (schema, pointer) in [
        (json!({"if": hidden}), "/if"),
        (json!({"$defs": {"q": {"items": hidden}}}), "/$defs"),
    ] {
        let changes = diff_json(&doc(false, schema.clone()), &doc(true, schema), "2");
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert_eq!(changes[0]["kind"], "deprecated_changed");
        assert_eq!(changes[0]["severity"], "review");
        assert_eq!(changes[0]["details"]["pointer"], pointer);
        assert_eq!(changes[0]["details"]["fail_closed"], "expansion_cut");
    }
    // Behind data it is a value like any other, and nothing is reported behind
    // a position that nothing deprecated.
    let schema = json!({"default": hidden});
    let changes = diff_json(&doc(false, schema.clone()), &doc(true, schema), "2");
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0]["severity"], "breaking");
    let schema = json!({"if": {"$ref": "#/components/schemas/T0"}, "not": hidden});
    let changes = diff_json(&doc(false, schema.clone()), &doc(true, schema), "2");
    assert!(
        changes
            .iter()
            .all(|change| change["details"].get("fail_closed").is_none()),
        "{changes:?}"
    );
}

#[test]
fn a_value_is_only_unread_where_the_comparison_stops() {
    // `k` stops accepting nothing, but an `allOf` that is no list is compared
    // key by key, so `default` is read there.
    let doc = |changed: bool| {
        let mut definitions = doubling("#/definitions/");
        let hidden =
            json!({"allOf": [{"$ref": "#/definitions/T0"}], "minLength": i32::from(changed)});
        definitions.insert("B".into(), hidden);
        let mut kind = json!({"default": {"$ref": "#/definitions/B"}});
        if changed {
            kind["minimum"] = json!(1);
        } else {
            kind["not"] = json!({});
        }
        definitions.insert("A".into(), json!({"allOf": {"k": kind}}));
        json!({
            "swagger": "2.0",
            "info": {"title": "t", "version": "1"},
            "paths": {"/a": {"get": {"responses": {"200": {"description": "ok",
                "schema": {"$ref": "#/definitions/A"}}}}}},
            "definitions": definitions
        })
    };
    let changes = diff_json(&doc(false), &doc(true), "1");
    assert!(
        changes
            .iter()
            .any(|change| change["details"]["schema_change"]["pointer"] == "/allOf/k/default"),
        "{changes:?}"
    );
}

#[test]
fn set_members_are_reported_in_the_order_they_are_written() {
    let doc = |kind: &str| {
        json!({
            "openapi": "3.1.0",
            "info": {"title": "t", "version": "1"},
            "paths": {"/a": {"post": {
                "requestBody": {"content": {"application/json": {"schema": {"enum": [
                    {"$ref": "#/components/schemas/Z"}, {"$ref": "#/components/schemas/A"}
                ]}}}},
                "responses": {"200": {"description": "ok"}}
            }}},
            "components": {"schemas": {"Z": {"type": kind}, "A": {"type": kind}}}
        })
    };
    let changes = diff_json(&doc("string"), &doc("integer"), "1");
    let members: Vec<bool> = changes
        .iter()
        .map(|change| change.to_string().contains("schemas~1Z"))
        .collect();
    assert_eq!(members, [true, false], "{changes:?}");
}

#[test]
fn many_uses_of_what_inlining_multiplied_are_bounded_too() {
    // Every change of `C` lists the 300 bodies that reach it.
    let doc = |leaf: &str| {
        let mut schemas: serde_json::Map<String, Value> = (0..10)
            .map(|i| {
                let next = json!({"$ref": format!("#/components/schemas/T{}", i + 1)});
                (
                    format!("T{i}"),
                    json!({"properties": {"a": next, "b": next}}),
                )
            })
            .collect();
        schemas.insert("T10".into(), json!({"type": leaf}));
        let top = json!({"$ref": "#/components/schemas/T0"});
        schemas.insert("C".into(), json!({"if": top, "maxLength": leaf.len()}));
        let paths: serde_json::Map<String, Value> = (0..300)
            .map(|i| {
                let body = json!({"schema": {"$ref": "#/components/schemas/C"}});
                let post = json!({
                    "requestBody": {"content": {"application/json": body}},
                    "responses": {"200": {"description": "ok"}}
                });
                (format!("/a{i}"), json!({"post": post}))
            })
            .collect();
        json!({
            "openapi": "3.1.0",
            "info": {"title": "t", "version": "1"},
            "paths": paths,
            "components": {"schemas": schemas}
        })
    };
    let changes = diff_json(&doc("string"), &doc("integer"), "2");
    let at = |start: &str| {
        changes
            .iter()
            .filter(|change| {
                change["kind"] != "deprecated_changed"
                    && change["uses"]
                        .as_array()
                        .is_some_and(|uses| uses.len() == 300)
                    && change["native"]["pointer"]
                        .as_str()
                        .is_some_and(|pointer| pointer.starts_with(start))
            })
            .count()
    };
    assert_eq!(at("/types/C/if"), 1, "one change instead of 1,024");
    assert_eq!(at("/types/C/maxLength"), 1, "the others are still there");
}

#[test]
fn an_override_does_not_hide_what_a_cycle_holds() {
    // At the top `maxLength` is overridden; beneath `self` it is not, and that
    // is where the change is.
    let (found, code) = case("r17-inline-limit-overridden-cycle");
    assert_eq!(code, 0);
    assert_eq!(
        found,
        records(&[("/if/properties/self/maxLength", "review")])
    );
}

#[test]
fn overlays_that_hand_each_other_back_end() {
    let (found, code) = case("r17-inline-limit-overlay-cycle");
    assert_eq!((found, code), (Vec::new(), 0));
    // Far deeper than a document can nest without references. An unoptimised
    // build compares about 1,500 levels, before this change too.
    let nest = |inner: Value| (0..15).fold(inner, |inner, _| json!({"items": inner}));
    let doc = |leaf: &str| {
        let mut schemas: serde_json::Map<String, Value> = (0..62)
            .map(|i| {
                let next = json!({"$ref": format!("#/components/schemas/H{}", i + 1)});
                (format!("H{i}"), nest(next))
            })
            .collect();
        schemas.insert("H62".into(), json!({"type": leaf}));
        json!({
            "openapi": "3.1.0",
            "info": {"title": "t", "version": "1"},
            "paths": {"/a": {"post": {
                "requestBody": {"content": {"application/json": {
                    "schema": {"if": {"$ref": "#/components/schemas/H0"}}}}},
                "responses": {"200": {"description": "ok"}}
            }}},
            "components": {"schemas": schemas}
        })
    };
    let changes = diff_json(&doc("string"), &doc("integer"), "1");
    assert_eq!(changes.len(), 1);
}

#[test]
fn an_unread_position_does_not_use_the_budget() {
    let (found, code) = case("r17-inline-limit-unread");
    assert_eq!(code, 0);
    assert!(beneath(&found, "/properties/z").is_empty(), "{found:?}");
}

#[test]
fn one_comparison_does_not_hold_more_than_a_whole_report_may() {
    // 1,024 changes, each at a pointer of 32,000 characters: the long names are
    // at the top, where few copies keep the position itself small enough.
    let doc = |leaf: &str| {
        let mut schemas: serde_json::Map<String, Value> = (0..10)
            .map(|i| {
                let next = json!({"$ref": format!("#/components/schemas/T{}", i + 1)});
                let long = if i < 4 { 8_000 } else { 1 };
                let (a, b) = ("a".repeat(long), "b".repeat(long));
                let properties = json!({a: next, b: next});
                (format!("T{i}"), json!({"properties": properties}))
            })
            .collect();
        schemas.insert("T10".into(), json!({"type": leaf}));
        let body = json!({"schema": {"if": {"$ref": "#/components/schemas/T0"}}});
        json!({
            "openapi": "3.1.0",
            "info": {"title": "t", "version": "1"},
            "paths": {"/a": {"post": {
                "requestBody": {"content": {"application/json": body}},
                "responses": {"200": {"description": "ok"}}
            }}},
            "components": {"schemas": schemas}
        })
    };
    let changes = diff_json(&doc("string"), &doc("integer"), "1");
    assert_eq!(changes.len(), 1);
    assert!(changes[0].to_string().contains("expansion_cut"));
}

#[test]
fn what_stands_beside_a_reference_that_is_not_replaced_is_compared() {
    // `X` holds itself, so the inner `$ref` stays; `q` beside it is compared
    // nowhere else.
    let (found, code) = case("r17-inline-limit-stopped-sibling");
    assert_eq!(code, 0);
    assert_eq!(
        found,
        records(&[("/if/properties/p/properties/q/type", "review")])
    );
}

#[test]
fn an_override_laid_over_an_alias_does_not_hide_what_a_cycle_holds() {
    let (found, code) = case("r17-inline-limit-overridden-alias");
    assert_eq!(code, 0);
    assert_eq!(found, records(&[("/if/properties/p/maxLength", "review")]));
}

/// A `Big` of 6,840 schemas that only differs in a description, which twelve
/// positions inline until a walk has nothing left.
fn using_up_a_walk(changed: bool) -> (serde_json::Map<String, Value>, Value) {
    let reference = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
    let keys = |prefix: &str, count: usize, schema: Value| -> serde_json::Map<String, Value> {
        (0..count)
            .map(|i| (format!("{prefix}{i:03}"), schema.clone()))
            .collect()
    };
    let mut schemas = serde_json::Map::new();
    let middle = keys("k", 75, json!({"type": "string"}));
    let description = if changed { "new" } else { "old" };
    schemas.insert(
        "Mid".into(),
        json!({"type": "object", "description": description, "properties": middle}),
    );
    schemas.insert(
        "Big".into(),
        json!({"type": "object", "properties": keys("m", 90, reference("Mid"))}),
    );
    let positions = keys("p", 12, json!({"type": "object", "if": reference("Big")}));
    (schemas, json!(positions))
}

fn one_body(schemas: serde_json::Map<String, Value>, schema: &Value, uses: usize) -> Value {
    let paths: serde_json::Map<String, Value> = (0..uses)
        .map(|i| {
            let post = json!({
                "requestBody": {"content": {"application/json": {"schema": schema}}},
                "responses": {"200": {"description": "ok"}}
            });
            (format!("/a{i}"), json!({"post": post}))
        })
        .collect();
    json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "paths": paths,
        "components": {"schemas": schemas}
    })
}

#[test]
fn a_deprecation_is_reported_when_the_walk_before_it_used_everything() {
    let reference = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
    let doc = |changed: bool, z: Value| {
        let (mut schemas, mut properties) = using_up_a_walk(changed);
        schemas.insert("A".into(), json!({"type": "string", "deprecated": true}));
        schemas.insert("B".into(), json!({"type": "string"}));
        schemas.insert(
            "W".into(),
            json!({"type": "object", "properties": {"q": reference("A")}}),
        );
        properties["z"] = z;
        let schema = json!({"type": "object", "properties": properties});
        one_body(schemas, &schema, 1)
    };
    let plain = json!({"type": "object", "properties": {"q": {"type": "string"}}});
    for (old, new, at) in [
        (
            json!({"if": reference("A")}),
            json!({"if": reference("B")}),
            "/properties/z/if",
        ),
        (reference("W"), plain, "/properties/z"),
    ] {
        let changes = diff_json(&doc(false, old), &doc(true, new), "2");
        assert!(
            changes.iter().any(|change| {
                change["kind"] == "deprecated_changed"
                    && change["details"]["pointer"]
                        .as_str()
                        .is_some_and(|pointer| pointer.starts_with(at))
            }),
            "{at}: {:?}",
            changes
                .iter()
                .map(|change| (&change["kind"], &change["details"]["pointer"]))
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn comparing_again_with_less_follows_the_references_it_finds() {
    // 250 uses of what `Big` multiplies are more than a report may hold, so the
    // types are compared again with nothing inlined. That leaves the walk with
    // enough to expand the reference at `z`, which it refused before, and only
    // beneath that is `T` reached.
    let reference = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
    let doc = |changed: bool| {
        let (mut schemas, mut properties) = using_up_a_walk(changed);
        for i in 0..150 {
            schemas["Big"]["properties"][format!("x{i:03}")] = reference("Leaf");
        }
        schemas.insert("Leaf".into(), json!({"maxLength": 4 + i32::from(changed)}));
        let leaf = if changed { "integer" } else { "string" };
        schemas.insert("T".into(), json!({"type": leaf}));
        let written = json!({"type": "object", "properties": {"q": reference("T")}});
        schemas.insert("W".into(), written.clone());
        properties["z"] = if changed { written } else { reference("W") };
        schemas.insert(
            "Host".into(),
            json!({"type": "object", "properties": properties}),
        );
        one_body(schemas, &reference("Host"), 250)
    };
    let changes = diff_json(&doc(false), &doc(true), "2");
    let found = changes
        .iter()
        .find(|change| change["native"]["pointer"] == "/types/T/type")
        .expect("the change of `T` is reported");
    assert_eq!(found["severity"], "breaking");
    assert!(changes.len() < 100, "{} changes", changes.len());
}

#[test]
fn copies_per_use_are_counted_for_the_changes_that_are_seen() {
    // The first change is overridden at every use, the 1,600 others at none.
    let reference = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
    let doc = |changed: bool| {
        let forty = |name: &str| -> serde_json::Map<String, Value> {
            (0..40)
                .map(|i| (format!("k{i}"), reference(name)))
                .collect()
        };
        let mut schemas = serde_json::Map::new();
        let leaf = if changed { "integer" } else { "string" };
        schemas.insert("D".into(), json!({"type": leaf}));
        schemas.insert("Mid".into(), json!({"properties": forty("D")}));
        schemas.insert("Big".into(), json!({"properties": forty("Mid")}));
        let first = json!({"maxLength": 4 + i32::from(changed)});
        schemas.insert("A".into(), json!({"else": first, "if": reference("Big")}));
        let mut schema = reference("A");
        schema["else"] = json!({"maxLength": 1});
        one_body(schemas, &schema, 1_000)
    };
    let changes = diff_json(&doc(false), &doc(true), "2");
    let beneath = |start: &str| {
        changes
            .iter()
            .filter(|change| {
                change["native"]["pointer"]
                    .as_str()
                    .is_some_and(|pointer| pointer.starts_with(start))
            })
            .count()
    };
    assert_eq!(beneath("/types/A/if"), 1, "one change instead of 1,600");
}

#[test]
fn deprecations_that_inlining_multiplies_are_bounded_too() {
    // Seven positions of 2,500 schemas each, all of them deprecated. Each fits,
    // and so do all of them in the budget of a walk.
    let reference = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
    let doc = |changed: bool| {
        let keys = |prefix: &str, count: usize, schema: Value| -> serde_json::Map<String, Value> {
            (0..count)
                .map(|i| (format!("{prefix}{i:02}"), schema.clone()))
                .collect()
        };
        let mut schemas = serde_json::Map::new();
        let mut leaf = json!({"type": "string"});
        if changed {
            leaf["deprecated"] = json!(true);
        }
        schemas.insert("D".into(), leaf);
        schemas.insert(
            "Mid".into(),
            json!({"properties": keys("k", 50, reference("D"))}),
        );
        schemas.insert(
            "Big".into(),
            json!({"properties": keys("m", 50, reference("Mid"))}),
        );
        let schema = json!({"properties": keys("p", 7, json!({"if": reference("Big")}))});
        one_body(schemas, &schema, 1)
    };
    let changes = diff_json(&doc(false), &doc(true), "2");
    let deprecated = changes
        .iter()
        .filter(|change| change["kind"] == "deprecated_changed")
        .count();
    assert!(
        (1..=20).contains(&deprecated),
        "{deprecated} deprecations instead of 17,500"
    );
}

#[test]
fn a_deprecation_behind_a_reference_that_is_not_expanded_is_reported_there() {
    // `Mid` is deprecated as well, so looking for that uses up the walk before
    // `z`, whose reference then stays as written.
    let doc = |changed: bool| {
        let (mut schemas, mut properties) = using_up_a_walk(changed);
        let mut leaf = json!({"type": "string"});
        if changed {
            schemas["Mid"]["deprecated"] = json!(true);
        } else {
            leaf["deprecated"] = json!(true);
        }
        let written = json!({"type": "object", "properties": {"q": leaf}});
        schemas.insert("W".into(), written.clone());
        properties["z"] = if changed {
            written
        } else {
            json!({"$ref": "#/components/schemas/W"})
        };
        let schema = json!({"type": "object", "properties": properties});
        one_body(schemas, &schema, 1)
    };
    let changes = diff_json(&doc(false), &doc(true), "2");
    let at = |pointer: &str| {
        changes
            .iter()
            .filter(|change| {
                change["kind"] == "deprecated_changed" && change["details"]["pointer"] == pointer
            })
            .collect::<Vec<_>>()
    };
    let found = at("/properties/z");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["details"]["fail_closed"], "expansion_cut");
    assert!(at("/properties/z/properties/q/deprecated").is_empty());
}

#[test]
fn a_reference_that_meets_what_accepts_nothing_still_counts() {
    // The walk has nothing left at `z`, but only when the references before it,
    // each facing `{"not": {}}`, were counted.
    let (found, code) = case("r17-inline-limit-never-spends");
    assert_eq!(code, 3);
    assert_eq!(
        beneath(&found, "/properties/z"),
        records(&[("/properties/z/if", "breaking")])
    );
}

#[test]
fn each_parameter_reports_its_own_deprecations() {
    // Two query parameters whose schemas are deprecated at the same pointer.
    // `depth` 13 is too much to inline, so each has one fact at the position.
    let doc = |depth: usize, deprecated: bool| {
        let mut defs = serde_json::Map::new();
        for name in ["A", "B"] {
            let mut leaf = json!({"type": "string"});
            if deprecated {
                leaf["deprecated"] = json!(true);
            }
            defs.insert(format!("{name}0"), leaf);
            for level in 1..=depth {
                let next = json!({"$ref": format!("#/$defs/{name}{}", level - 1)});
                let schema = json!({"properties": {"a": next, "b": next}});
                defs.insert(format!("{name}{level}"), schema);
            }
        }
        let parameter = |name: &str, target: &str| {
            let target = format!("#/$defs/{target}{depth}");
            json!({"name": name, "in": "query", "schema": {"if": {"$ref": target}}})
        };
        json!({
            "openapi": "3.1.0",
            "info": {"title": "t", "version": "1"},
            "paths": {"/o": {"get": {
                "parameters": [parameter("first", "A"), parameter("second", "B")],
                "responses": {"200": {"description": "ok"}},
            }}},
            "$defs": defs,
        })
    };
    for (depth, pointer) in [(0, "/if/deprecated"), (13, "/if")] {
        let changes = diff_json(&doc(depth, false), &doc(depth, true), "2");
        let subjects: std::collections::HashSet<_> = changes
            .iter()
            .filter(|change| change["kind"] == "deprecated_changed")
            .inspect(|change| assert_eq!(change["details"]["pointer"], pointer))
            .map(|change| change["subject"].to_string())
            .collect();
        assert_eq!(subjects.len(), 2, "at depth {depth}");
    }
}

#[test]
fn a_deprecated_that_is_no_boolean_is_compared_too() {
    let doc = |deprecated: Value| {
        let mut target = json!({"type": "string"});
        if !deprecated.is_null() {
            target["deprecated"] = deprecated;
        }
        let mut spec = one_body(
            serde_json::Map::new(),
            &json!({"if": {"$ref": "#/$defs/X"}}),
            1,
        );
        spec["$defs"] = json!({"X": target});
        spec
    };
    for (old, new) in [
        (json!("true"), Value::Null),
        (json!(1), json!(0)),
        (json!("yes"), json!("no")),
        (json!({"since": 1}), json!({"since": 2})),
    ] {
        let changes = diff_json(&doc(old.clone()), &doc(new.clone()), "2");
        assert_eq!(changes.len(), 1, "{old} to {new}");
        assert_eq!(changes[0]["kind"], "deprecated_changed");
    }
}

/// Compares `{position: schema}` over two sets of components, and returns
/// where each change is and why it fails closed.
fn changes_under(
    position: &str,
    old: (&Value, Value),
    new: (&Value, Value),
) -> Vec<(String, bool)> {
    let doc = |(schema, components): (&Value, Value)| {
        let components = components.as_object().unwrap().clone();
        one_body(components, &json!({position: schema}), 1)
    };
    diff_json(&doc(old), &doc(new), "2")
        .iter()
        .filter(|change| change["details"]["component"].is_null())
        // What the use shows, not the types' own facts.
        .filter_map(|change| {
            change["details"]["schema_change"]["pointer"]
                .as_str()
                .zip(Some(change))
        })
        .map(|(pointer, change)| (pointer.into(), change["native_kind"] == "expansion_cut"))
        .collect()
}

fn component(name: &str) -> Value {
    json!({"$ref": format!("#/components/schemas/{name}")})
}

#[test]
fn recursions_that_end_at_different_points_are_not_taken_for_equal() {
    let r = component;
    let old = json!({
        "A": {"maxLength": 5, "items": r("A")},
        "B": {"maxLength": 5, "items": r("C")},
        "C": {"maxLength": 6, "items": r("A")},
    });
    let new = json!({
        "A": {"maxLength": 6, "items": r("C")},
        "B": {"maxLength": 5, "items": r("A")},
        "C": {"maxLength": 5, "items": r("A")},
    });
    // 5, 6, 5, 5, ... becomes 5, 6, 5, 6, ...: both are 5, 6, 5 and then `A`.
    for position in ["if", "default"] {
        let found = changes_under(position, (&r("B"), old.clone()), (&r("B"), new.clone()));
        assert_eq!(found, [(format!("/{position}"), true)]);
    }

    // The same as an `enum` member, which one side writes another way.
    let written = json!([{"maxLength": 5, "items": r("A")}]);
    let found = changes_under("enum", (&json!([r("B")]), old), (&written, new));
    assert_eq!(found.len(), 2, "removed and added: {found:?}");
}

#[test]
fn what_a_sibling_added_where_the_recursion_began_counts() {
    let r = component;
    let again = |name: &str| json!({"q": {"items": r(name)}});
    let mut old = r("A");
    old["properties"] = again("B");
    let mut new = r("B");
    new["properties"] = again("B");
    // `B` has `properties` before, and is left without: a sibling adds them.
    let old = json!({"A": {"minLength": 3}, "B": old});
    let new = json!({"B": {"minLength": 3}, "A": new});
    let found = changes_under("default", (&r("B"), old), (&r("A"), new));
    assert_eq!(found, [("/default".to_string(), true)]);
}

#[test]
fn a_change_behind_a_long_chain_of_references_is_reported() {
    let chain = |length: usize, limit: usize| {
        let mut schemas = serde_json::Map::new();
        for level in 0..length {
            let next = component(&format!("C{}", level + 1));
            schemas.insert(format!("C{level}"), json!({"items": next}));
        }
        schemas.insert(format!("C{length}"), json!({"maxLength": limit}));
        Value::Object(schemas)
    };
    let first = component("C0");
    let at = |length| changes_under("if", (&first, chain(length, 1)), (&first, chain(length, 2)));
    assert_eq!(
        at(63),
        [(format!("/if{}/maxLength", "/items".repeat(63)), false)]
    );
    assert_eq!(at(64), [("/if".to_string(), true)]);
    let same = changes_under("if", (&first, chain(80, 1)), (&first, chain(80, 1)));
    assert!(same.is_empty());
}

#[test]
fn a_recursive_schema_written_another_way_is_no_change() {
    let r = component;
    let inline = json!({"N": {"items": r("N"), "not": {"type": "string"}}});
    let extracted = json!({"N": {"items": r("N"), "not": r("S")}, "S": {"type": "string"}});
    for position in ["if", "default"] {
        let (old, new) = ((&r("N"), inline.clone()), (&r("N"), extracted.clone()));
        assert!(changes_under(position, old, new).is_empty());
    }
    // `C` is met again beneath an override of its `if`, which leaves it in place
    // for both points at which it was opened: the inner one is the same.
    let begin = |sibling: &str| {
        json!({"C": {"if": {"$ref": format!("#/components/schemas/{sibling}"),
                            "items": r(sibling), "not": {"type": "integer"}}},
               sibling: {"$ref": "#/components/schemas/C", "if": {"if": r("C")}}})
    };
    let mut overridden = r("C");
    overridden["if"] = r("C");
    let plain = json!({"if": r("C")});
    let found = changes_under("default", (&overridden, begin("B")), (&plain, begin("A")));
    assert!(found.is_empty(), "{found:?}");

    // A sibling adds `minLength` at the outermost reference, or the component has
    // it. The reference that is left says it itself, so that is no difference.
    let mut again = r("A");
    again["minLength"] = json!(1);
    let old = json!({"A": {"items": again}});
    let new = json!({"A": {"minLength": 1, "items": again}});
    let found = changes_under("default", (&again, old), (&r("A"), new));
    assert_eq!(found, []);
}

/// The pointers of the deprecations found under a use whose schema is `schema`,
/// between two sets of `$defs`, which have no facts of their own.
fn deprecations_in(schema: &Value, old: Value, new: Value) -> Vec<String> {
    let doc = |defs: Value| {
        let mut spec = one_body(serde_json::Map::new(), schema, 1);
        spec["$defs"] = defs;
        spec
    };
    diff_json(&doc(old), &doc(new), "2")
        .iter()
        .filter(|change| change["kind"] == "deprecated_changed")
        .map(|change| change["details"]["pointer"].as_str().unwrap().into())
        .collect()
}

fn definition(name: &str) -> Value {
    json!({"$ref": format!("#/$defs/{name}")})
}

#[test]
fn a_property_named_deprecated_is_no_deprecation() {
    // Too much to expand, and only a description differs.
    let defs = |description: &str| {
        let named = json!({"type": "string", "description": description});
        let mut defs = json!({"L0": {"properties": {"deprecated": named}}});
        for level in 1..=14 {
            let next = definition(&format!("L{}", level - 1));
            defs[format!("L{level}")] = json!({"properties": {"a": next, "b": next}});
        }
        defs
    };
    let schema = json!({"if": definition("L14")});
    let found = deprecations_in(&schema, defs("x"), defs("y"));
    assert_eq!(found, [""; 0]);
}

#[test]
fn a_deprecation_behind_an_overriding_sibling_is_reported_further_down() {
    let defs = |deprecated: bool| {
        let mut node = json!({"items": definition("N")});
        if deprecated {
            node["deprecated"] = json!(true);
        }
        json!({"N": node})
    };
    let mut target = definition("N");
    target["deprecated"] = json!(false);
    let schema = json!({"if": target});
    let found = deprecations_in(&schema, defs(false), defs(true));
    assert_eq!(found, ["/if/items/deprecated"]);
}

#[test]
fn a_deprecated_beside_a_reference_overrides_the_one_behind_it() {
    // `C` under `not` is not overridden there, so it is expanded once more and
    // the `B` it holds is reported in there too.
    let defs = |b: Value| {
        let node = json!({"deprecated": true, "items": definition("B"), "not": definition("C")});
        json!({"B": b, "C": node})
    };
    let mut target = definition("C");
    target["deprecated"] = json!(true);
    let schema = json!({"if": target});
    let found = deprecations_in(&schema, defs(json!({})), defs(json!({"deprecated": true})));
    assert_eq!(found, ["/if/items/deprecated", "/if/not/items/deprecated"]);
}

#[test]
fn a_recursion_that_ends_earlier_on_one_side_is_no_deprecation() {
    let node = json!({"deprecated": true, "items": definition("N")});
    let old = json!({"B": {"items": definition("N")}, "N": node});
    let new = json!({"B": {"items": node}, "N": node});
    let schema = json!({"if": definition("B")});
    let found = deprecations_in(&schema, old, new);
    assert_eq!(found, [""; 0], "every item is deprecated in both");
}

#[test]
fn a_deprecation_behind_a_recursion_is_reported_beside_other_changes() {
    // Each definition is the next one's name and whether it is deprecated.
    let defs = |limit: usize, chain: &[(&str, &str, bool)]| {
        let mut defs = json!({});
        for (name, next, deprecated) in chain {
            defs[name] = json!({"items": definition(next)});
            if *deprecated {
                defs[name]["deprecated"] = json!(true);
            }
        }
        defs["B"]["maxLength"] = json!(limit);
        defs
    };
    let schema = json!({"if": definition("B")});
    for limit in [1, 2] {
        // B, C, A, A, ... becomes B, A, C, A, ...: the fourth, where both sides
        // end, is deprecated now.
        let old = [("A", "A", false), ("B", "C", false), ("C", "A", true)];
        let new = [("A", "C", true), ("B", "A", false), ("C", "A", false)];
        let found = deprecations_in(&schema, defs(1, &old), defs(limit, &new));
        assert_eq!(found, ["/if/items/items/items/deprecated"], "{limit}");

        // B, C, D, A, A, ... becomes B, A, C, D, A, ...: both end at the fifth,
        // and it is the one after that.
        let old = [
            ("A", "A", false),
            ("B", "C", false),
            ("C", "D", false),
            ("D", "A", true),
        ];
        let new = [
            ("A", "C", false),
            ("B", "A", false),
            ("C", "D", true),
            ("D", "A", false),
        ];
        let found = deprecations_in(&schema, defs(1, &old), defs(limit, &new));
        assert_eq!(found, ["/if"], "{limit}");
    }
}

#[test]
fn what_a_type_says_itself_does_not_use_up_the_limit() {
    // 700 uses times 400 deprecated properties, which only the type reports.
    let doc = |deprecated: bool| {
        let leaf = if deprecated {
            json!({"type": "string", "deprecated": true})
        } else {
            json!({"type": "string"})
        };
        let properties: serde_json::Map<String, Value> =
            (0..400).map(|n| (format!("p{n}"), leaf.clone())).collect();
        let schemas = json!({
            "Leaf": leaf,
            "Big": {"properties": properties, "if": component("Leaf")},
        });
        one_body(schemas.as_object().unwrap().clone(), &component("Big"), 700)
    };
    let changes = diff_json(&doc(false), &doc(true), "2");
    let inlined: Vec<_> = changes
        .iter()
        .filter(|change| change["native_kind"] == "schema_deprecation")
        .map(|change| change["details"]["pointer"].as_str().unwrap())
        .collect();
    assert_eq!(inlined, ["/if/deprecated"]);
}
