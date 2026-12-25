//! `diff --format sarif|github|junit` (#210).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::{Value, json};
use tempfile::TempDir;

use crate::common::{DIFF_NEW, DIFF_OLD, load_json, vimanam, write_spec};
use crate::json_schema;

const OAS2: (&str, &str) = (
    "tests/fixtures/diff_old_oas2.json",
    "tests/fixtures/diff_new_oas2.json",
);
const GRAPHQL: (&str, &str) = (
    "tests/fixtures/graphql/spacex-land-0a482d1.graphql",
    "tests/fixtures/graphql/spacex-land-64a7fa9.graphql",
);
const INTROSPECTION: (&str, &str) = (
    "tests/fixtures/graphql/spacex-land-64a7fa9.introspection.json",
    "tests/fixtures/graphql/spacex-land-0a482d1.introspection.json",
);
const PROTOBUF: (&str, &str) = (
    "tests/fixtures/protobuf/health-v1.0.0.proto",
    "tests/fixtures/protobuf/health-v1.20.0.proto",
);
const PAIRS: [(&str, &str); 6] = [
    (DIFF_OLD, DIFF_NEW),
    (DIFF_NEW, DIFF_OLD),
    OAS2,
    GRAPHQL,
    INTROSPECTION,
    PROTOBUF,
];
const FORMATS: [&str; 3] = ["sarif", "github", "junit"];

fn diff(old: &str, new: &str, extra: &[&str]) -> Output {
    vimanam()
        .args(["diff", old, new])
        .args(extra)
        .output()
        .unwrap()
}

/// Stdout of a run that must succeed.
fn stdout(old: &str, new: &str, extra: &[&str]) -> String {
    let output = diff(old, new, extra);
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn json_doc(old: &str, new: &str, extra: &[&str]) -> Value {
    let args = [&["--format", "json"], extra].concat();
    serde_json::from_str(&stdout(old, new, &args)).unwrap()
}

/// SARIF output, checked against the OASIS schema.
fn sarif(old: &str, new: &str, extra: &[&str]) -> Value {
    let args = [&["--format", "sarif"], extra].concat();
    let log: Value = serde_json::from_str(&stdout(old, new, &args)).unwrap();
    assert_valid_sarif(&log);
    log
}

fn assert_valid_sarif(log: &Value) {
    let schema = load_json("tests/fixtures/sarif/sarif-schema-2.1.0.json");
    assert_eq!(
        json_schema::violations(&schema, log),
        Vec::<String>::new(),
        "{log:#}"
    );
}

fn results(log: &Value) -> &Vec<Value> {
    log["runs"][0]["results"].as_array().unwrap()
}

/// A workflow command as the Actions runner parses it.
#[derive(Debug, PartialEq)]
struct Annotation {
    command: String,
    properties: BTreeMap<String, String>,
    message: String,
}

/// Reads a log like the runner's `ActionCommand`: `::name key=value,...::data`
/// at the start of a line, else the older `##[name]` anywhere in one.
fn annotations(log: &str) -> Vec<Annotation> {
    let unescape = |text: &str| {
        text.replace("%0D", "\r")
            .replace("%0A", "\n")
            .replace("%3A", ":")
            .replace("%2C", ",")
            .replace("%25", "%")
    };
    let mut found = Vec::new();
    for line in log.split(['\n', '\r']) {
        let Some(rest) = line.trim_start().strip_prefix("::") else {
            assert!(!line.contains("##["), "older command form in {line:?}");
            continue;
        };
        let (head, message) = rest.split_once("::").expect("a complete command");
        let (command, properties) = head.split_once(' ').unwrap_or((head, ""));
        found.push(Annotation {
            command: command.into(),
            properties: properties
                .split(',')
                .filter_map(|pair| pair.split_once('='))
                .map(|(key, value)| (key.into(), unescape(value)))
                .collect(),
            message: message
                .replace("%0D", "\r")
                .replace("%0A", "\n")
                .replace("%25", "%"),
        });
    }
    found
}

fn github(old: &str, new: &str, extra: &[&str]) -> Vec<Annotation> {
    annotations(&stdout(
        old,
        new,
        &[&["--format", "github"], extra].concat(),
    ))
}

/// An XML element, from a parser strict enough to reject malformed output.
#[derive(Debug, Default)]
struct Element {
    name: String,
    attributes: BTreeMap<String, String>,
    text: String,
    children: Vec<Element>,
}

impl Element {
    fn attribute(&self, name: &str) -> &str {
        self.attributes.get(name).map_or("", String::as_str)
    }

    fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|child| child.name == name)
    }
}

fn unescape_xml(text: &str) -> String {
    assert!(!text.contains('<') && !text.contains("]]>"), "{text:?}");
    let mut parts = text.split('&');
    let mut out = parts.next().unwrap().to_string();
    for part in parts {
        let (entity, rest) = part.split_once(';').expect("a complete entity");
        out.push_str(match entity {
            "amp" => "&",
            "lt" => "<",
            "gt" => ">",
            "quot" => "\"",
            "#9" => "\t",
            "#10" => "\n",
            "#13" => "\r",
            "#91" => "[",
            other => panic!("unknown entity {other:?}"),
        });
        out.push_str(rest);
    }
    out
}

fn parse_xml(document: &str) -> Element {
    assert!(
        document
            .chars()
            .all(|c| matches!(c, '\t' | '\n' | '\r' | ' '..='\u{fffd}' | '\u{10000}'..)),
        "a character XML 1.0 does not allow"
    );
    let mut rest = document
        .strip_prefix("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n")
        .expect("an XML declaration");
    let mut stack = vec![Element::default()];
    while let Some(start) = rest.find('<') {
        let text = unescape_xml(&rest[..start]);
        stack.last_mut().unwrap().text.push_str(&text);
        let end = start + rest[start..].find('>').expect("a closed tag");
        let tag = &rest[start + 1..end];
        rest = &rest[end + 1..];
        if let Some(name) = tag.strip_prefix('/') {
            let element = stack.pop().unwrap();
            assert_eq!(element.name, name);
            stack.last_mut().unwrap().children.push(element);
            continue;
        }
        let (tag, empty) = match tag.strip_suffix('/') {
            Some(tag) => (tag, true),
            None => (tag, false),
        };
        let (name, mut attributes) = tag.split_once(' ').unwrap_or((tag, ""));
        let mut element = Element {
            name: name.into(),
            ..Element::default()
        };
        while let Some((name, after)) = attributes.split_once("=\"") {
            let (value, after) = after.split_once('"').expect("a closed attribute");
            assert!(!value.contains(['\n', '\t']), "{value:?}");
            let old = element
                .attributes
                .insert(name.trim().into(), unescape_xml(value));
            assert!(old.is_none(), "duplicate attribute {name}");
            attributes = after;
        }
        assert_eq!(attributes.trim(), "");
        if empty {
            stack.last_mut().unwrap().children.push(element);
        } else {
            stack.push(element);
        }
    }
    assert_eq!(rest.trim(), "");
    assert_eq!(stack.len(), 1, "unclosed element");
    let mut top = stack.pop().unwrap();
    assert_eq!(top.children.len(), 1);
    top.children.pop().unwrap()
}

/// The `<testsuite>`, checked for what Jenkins' `junit-10.xsd` and GitLab's
/// parser need: allowed attributes and children, right counts, unique cases,
/// at least one case.
fn junit(old: &str, new: &str, extra: &[&str]) -> Element {
    let mut suites = parse_xml(&stdout(old, new, &[&["--format", "junit"], extra].concat()));
    let names = |element: &Element| -> Vec<String> { element.attributes.keys().cloned().collect() };
    assert_eq!(suites.name, "testsuites");
    assert_eq!(
        names(&suites),
        ["errors", "failures", "name", "tests", "time"]
    );
    assert_eq!(suites.children.len(), 1);
    let suite = suites.children.pop().unwrap();
    assert_eq!(suite.name, "testsuite");
    assert_eq!(
        names(&suite),
        [
            "errors", "failures", "file", "name", "skipped", "tests", "time"
        ]
    );
    let with = |name: &str| {
        let cases = suite.children.iter().filter(|c| c.child(name).is_some());
        cases.count().to_string()
    };
    assert!(!suite.children.is_empty());
    assert_eq!(suite.attribute("tests"), suite.children.len().to_string());
    assert_eq!(suite.attribute("failures"), with("failure"));
    assert_eq!(suite.attribute("skipped"), with("skipped"));
    assert_eq!(suite.attribute("errors"), "0");
    for name in ["tests", "failures", "errors"] {
        assert_eq!(suites.attribute(name), suite.attribute(name));
    }
    let mut seen = HashSet::new();
    for case in &suite.children {
        assert_eq!(case.name, "testcase");
        assert_eq!(names(case), ["classname", "name", "time"]);
        assert!(case.children.len() <= 1);
        for child in &case.children {
            assert!(["failure", "skipped", "system-out"].contains(&child.name.as_str()));
            assert!(!child.text.trim().is_empty());
        }
        assert!(
            seen.insert((case.attribute("classname"), case.attribute("name"))),
            "duplicate case {case:?}"
        );
    }
    suite
}

fn case<'a>(suite: &'a Element, class: &str, name: &str) -> &'a Element {
    suite
        .children
        .iter()
        .find(|c| c.attribute("classname") == class && c.attribute("name") == name)
        .unwrap_or_else(|| panic!("no case {class} {name}: {suite:#?}"))
}

fn accept_file(dir: &TempDir, ids: &[&str]) -> String {
    let entries: String = ids
        .iter()
        .map(|id| format!("[[accept]]\nid = \"{id}\"\nreason = \"agreed with <clients>\"\n\n"))
        .collect();
    let path = dir.path().join("accept.toml");
    fs::write(&path, entries).unwrap();
    path.to_str().unwrap().into()
}

fn ids(doc: &Value, keep: impl Fn(&Value) -> bool) -> Vec<String> {
    let changes = doc["changes"].as_array().unwrap().iter();
    changes
        .filter(|change| keep(change))
        .map(|change| change["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn sarif_is_valid_and_has_one_result_per_change_id() {
    for (old, new) in PAIRS {
        let doc = json_doc(old, new, &[]);
        let log = sarif(old, new, &[]);
        assert_eq!(log["version"], "2.1.0");
        let changes = doc["changes"].as_array().unwrap();
        let results = results(&log);
        assert!(!changes.is_empty());
        assert_eq!(results.len(), changes.len(), "{old}");
        let driver = &log["runs"][0]["tool"]["driver"];
        let rules: Vec<&str> = driver["rules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|rule| {
                // What GitHub's upload documentation requires of a rule.
                for key in ["shortDescription", "fullDescription", "help"] {
                    let text = rule[key]["text"].as_str().unwrap();
                    assert!((1..=1024).contains(&text.len()));
                }
                rule["id"].as_str().unwrap()
            })
            .collect();
        assert!(rules.is_sorted_by(|a, b| a < b), "{rules:?}");
        let properties = &log["runs"][0]["properties"];
        assert_ne!(doc["old"]["file_sha256"], doc["new"]["file_sha256"]);
        assert_eq!(properties["oldFileSha256"], doc["old"]["file_sha256"]);
        assert_eq!(properties["newFileSha256"], doc["new"]["file_sha256"]);
        for (result, change) in results.iter().zip(changes) {
            assert_eq!(
                result["properties"].get("sameEditAs"),
                change.get("same_edit_as")
            );
            let id = &change["id"];
            assert_eq!(result["ruleId"], change["native_kind"]);
            assert_eq!(
                rules[result["ruleIndex"].as_u64().unwrap() as usize],
                result["ruleId"]
            );
            let level = match change["severity"].as_str().unwrap() {
                "breaking" => "error",
                "review" => "warning",
                _ => "note",
            };
            assert_eq!(result["level"], level);
            let fingerprints = &result["partialFingerprints"];
            assert_eq!(&fingerprints["primaryLocationLineHash"], id);
            assert_eq!(&fingerprints["vimanamChangeId/v1"], id);
            let physical = &result["locations"][0]["physicalLocation"];
            assert_eq!(physical["artifactLocation"]["uri"], new);
            assert_eq!(physical["artifactLocation"]["uriBaseId"], "%SRCROOT%");
            assert_eq!(physical["region"]["startLine"], 1);
            let text = result["message"]["text"].as_str().unwrap();
            assert!(text.contains(id.as_str().unwrap()));
            assert_eq!(result["suppressions"], json!([]));
        }
    }
}

/// Every message of a comparison: SARIF, annotations, then JUnit.
fn messages(old: &str, new: &str) -> [Vec<String>; 3] {
    let sarif = sarif(old, new, &[]);
    let sarif = results(&sarif).iter();
    let github = github(old, new, &[]).into_iter();
    let junit = junit(old, new, &[]);
    let junit = junit.children.iter().flat_map(|case| &case.children);
    [
        sarif
            .map(|r| r["message"]["text"].as_str().unwrap().to_string())
            .collect(),
        github.map(|a| a.message).collect(),
        junit
            .flat_map(|child| child.text.lines().map(str::to_string))
            .collect(),
    ]
}

fn assert_every_format_says(old: &str, new: &str, wanted: &str) {
    for messages in messages(old, new) {
        assert!(
            messages.iter().any(|text| text.contains(wanted)),
            "{wanted}: {messages:#?}"
        );
    }
}

#[test]
fn the_schema_check_rejects_wrong_sarif() {
    let schema = load_json("tests/fixtures/sarif/sarif-schema-2.1.0.json");
    let log = sarif(DIFF_OLD, DIFF_NEW, &[]);
    for (pointer, wrong) in [
        ("/version", json!("2.0.0")),
        ("/runs/0/results/0/level", json!("breaking")),
        ("/runs/0/results/0/message", json!({})),
        (
            "/runs/0/results/0/locations/0/physicalLocation/artifactLocation/uri",
            json!("a b.json"),
        ),
        (
            "/runs/0/tool/driver/rules/0",
            json!({"id": "x", "extra": 1}),
        ),
    ] {
        let mut log = log.clone();
        *log.pointer_mut(pointer).unwrap() = wrong;
        assert!(
            !json_schema::violations(&schema, &log).is_empty(),
            "{pointer}"
        );
    }
}

#[test]
fn messages_name_the_operation_and_the_change() {
    let log = sarif(DIFF_OLD, DIFF_NEW, &[]);
    let removed = results(&log)
        .iter()
        .find(|r| r["ruleId"] == "endpoint_removed")
        .unwrap();
    let text = removed["message"]["text"].as_str().unwrap();
    assert!(text.starts_with("Breaking: operation removed at GET /legacy. "));
    assert_eq!(
        removed["locations"][0]["logicalLocations"][0]["fullyQualifiedName"],
        "GET /legacy"
    );
    // One edit of a shared type is one result, with its uses beside it.
    let shared = results(&log)
        .iter()
        .find(|r| {
            r["ruleId"] == "component_schema_changed" && r["properties"]["kind"] == "field_added"
        })
        .unwrap();
    assert_eq!(shared["properties"]["useCount"], 3);
    assert_eq!(shared["properties"]["uses"].as_array().unwrap().len(), 3);
    assert_eq!(
        shared["properties"]["usedBy"],
        json!([
            "GET /widgets response 200",
            "POST /widgets response 201",
            "GET /widgets/{id} response 200"
        ])
    );
}

#[test]
fn github_annotates_breaking_first_then_review() {
    for (old, new) in PAIRS {
        let doc = json_doc(old, new, &[]);
        let found = github(old, new, &[]);
        let of = |severity: &str| ids(&doc, |c| c["severity"] == severity).len();
        let commands: Vec<&str> = found.iter().map(|a| a.command.as_str()).collect();
        let expected = [vec!["error"; of("breaking")], vec!["warning"; of("review")]].concat();
        assert_eq!(commands, expected, "{old}");
        for annotation in &found {
            assert_eq!(annotation.properties["file"], new);
            assert_eq!(annotation.properties.len(), 2, "file and title");
            assert!(annotation.message.contains("vc2_"));
        }
    }
    let found = github(DIFF_OLD, DIFF_NEW, &[]);
    assert_eq!(
        found[0].properties["title"],
        "Breaking: argument required changed"
    );
    let log = stdout(DIFF_OLD, DIFF_NEW, &["--format", "github"]);
    assert!(log.ends_with(
        "\nvimanam: 4 breaking, 2 to review, 6 non-breaking (not annotated), 0 accepted\n"
    ));
}

/// A shared type's edits are repeated as facts of the type itself, ahead of the
/// edit to a type no operation uses. The runner drops all but the first ten.
#[test]
fn github_annotates_every_edit_before_a_repeated_one() {
    let dir = TempDir::new().unwrap();
    let spec = |format: &str, kind: &str| {
        let fields: serde_json::Map<String, Value> = (0..5)
            .map(|n| (format!("f{n}"), json!({"type": "string", "format": format})))
            .collect();
        json!({"openapi": "3.0.0", "info": {"title": "t", "version": "1"},
               "paths": {"/a": {"get": {"responses": {"200": {"description": "ok",
                   "content": {"application/json":
                       {"schema": {"$ref": "#/components/schemas/Used"}}}}}}}},
               "components": {"schemas": {
                   "Used": {"type": "object", "properties": fields},
                   "Unused": {"type": "object", "properties": {"z": {"type": kind}}}}}})
    };
    let old = write_spec(&dir, "old.json", &spec("uuid", "string"));
    let new = write_spec(&dir, "new.json", &spec("email", "integer"));
    let doc = json_doc(&old, &new, &[]);
    let changes = doc["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 11);
    assert_eq!(
        changes[10]["native"]["pointer"],
        "/types/Unused/properties/z/type"
    );
    let found = github(&old, &new, &[]);
    assert!(found.iter().all(|a| a.command == "warning"), "{found:#?}");
    let repeats: Vec<bool> = found
        .iter()
        .map(|a| a.message.contains("Same edit as vc2_"))
        .collect();
    assert_eq!(repeats, [vec![false; 6], vec![true; 5]].concat());
    assert!(found[5].message.contains("/types/Unused/properties/z/type"));
}

#[test]
fn junit_has_one_case_per_operation_or_type() {
    for (old, new) in PAIRS {
        let doc = json_doc(old, new, &[]);
        let suite = junit(old, new, &[]);
        assert_eq!(suite.attribute("file"), new);
        let text: String = suite
            .children
            .iter()
            .flat_map(|case| &case.children)
            .map(|child| child.text.as_str())
            .collect();
        for id in ids(&doc, |_| true) {
            assert_eq!(text.matches(&format!("Change ID: {id}.")).count(), 1);
        }
    }
    let suite = junit(DIFF_OLD, DIFF_NEW, &[]);
    let failed = case(&suite, "openapi.operation", "GET /widgets/{id}");
    let failure = failed.child("failure").unwrap();
    assert_eq!(failure.attribute("message"), "2 changes breaking");
    assert!(
        case(&suite, "openapi.type", "WidgetInput")
            .child("system-out")
            .is_some()
    );

    let suite = junit(GRAPHQL.0, GRAPHQL.1, &[]);
    assert!(
        case(&suite, "graphql.type", "ShipsResult")
            .child("failure")
            .is_some()
    );
    assert!(
        case(&suite, "graphql.operation", "Query.shipsResult")
            .child("failure")
            .is_some()
    );
}

#[test]
fn protobuf_cases_are_named_after_the_message() {
    let dir = TempDir::new().unwrap();
    let write = |name: &str, body: &str| {
        let path = dir.path().join(name);
        fs::write(
            &path,
            format!("syntax = \"proto3\";\npackage shop;\n{body}"),
        )
        .unwrap();
        path.to_str().unwrap().to_string()
    };
    let old = write(
        "old.proto",
        "message Item { string id = 1; string name = 2; }",
    );
    let new = write("new.proto", "message Item { string id = 1; }");
    let suite = junit(&old, &new, &[]);
    let failure = case(&suite, "protobuf.type", "shop.Item").child("failure");
    assert!(failure.unwrap().text.contains("at shop.Item.name #2."));
    assert_eq!(github(&old, &new, &[])[0].command, "error");
    assert_eq!(
        results(&sarif(&old, &new, &[]))[0]["ruleId"],
        "FIELD_NO_DELETE"
    );
}

#[test]
fn protobuf_messages_name_the_changed_part_and_both_values() {
    let dir = TempDir::new().unwrap();
    let write = |name: &str, field: &str| {
        let path = dir.path().join(name);
        let text = format!("syntax = \"proto3\";\npackage p;\nmessage M {{ string {field}; }}\n");
        fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_string()
    };
    let old = write("old.proto", "name = 2");
    let renamed = write("renamed.proto", "title = 2 [json_name=\"name\"]");
    assert_every_format_says(
        &old,
        &renamed,
        "at p.M.name #2. Changed: name. Before: \"p.M.name\"; after: \"p.M.title\".",
    );
    let json_name = write("json.proto", "name = 2 [json_name=\"other\"]");
    assert_every_format_says(
        &old,
        &json_name,
        "at p.M.name #2. Changed: /json_name. Before: \"name\"; after: \"other\".",
    );
}

#[test]
fn openapi_messages_have_names_instead_of_entity_ids() {
    let dir = TempDir::new().unwrap();
    let spec = |path: &str, tags: &[&str], target: &str| {
        let operation = json!({"operationId": "getA", "tags": tags,
            "responses": {"200": {"description": "ok"}}});
        json!({"openapi": "3.0.0", "info": {"title": "t", "version": "1"},
            "paths": {path: {"get": operation}},
            "components": {"schemas": {"Cat": {"type": "object"}, "Dog/s": {"type": "object"},
                "Box": {"type": "object", "properties": {
                    "pet": {"$ref": format!("#/components/schemas/{target}")}}}}}})
    };
    let old = write_spec(&dir, "old.json", &spec("/v1/a", &["pets", "cats"], "Cat"));
    let new = write_spec(&dir, "new.json", &spec("/v2/a", &["dogs"], "Dog~1s"));
    for wanted in [
        "at GET /v2/a. Changed: services. Before: [\"cats\",\"pets\"]; after: [\"dogs\"].",
        "at /types/Box. Changed: references. Before: [\"Cat\"]; after: [\"Dog/s\"].",
        "at GET /v2/a. Details: old method: \"GET\"; old path: \"/v1/a\"; matched by: \"operation_id\".",
    ] {
        assert_every_format_says(&old, &new, wanted);
    }
    for text in messages(&old, &new).concat() {
        assert!(!text.contains("ve2_"), "{text}");
    }
}

#[test]
fn exit_codes_match_json_and_do_not_depend_on_the_format() {
    for (old, new) in PAIRS {
        for gate in [&[][..], &["--fail-on-breaking"][..]] {
            let expected = diff(old, new, &[gate, &["--format", "json"]].concat());
            for format in FORMATS {
                let output = diff(old, new, &[gate, &["--format", format]].concat());
                assert_eq!(
                    output.status.code(),
                    expected.status.code(),
                    "{old} {format}"
                );
                assert!(!output.stdout.is_empty());
            }
        }
    }
    let output = diff(
        DIFF_OLD,
        DIFF_NEW,
        &["--format", "sarif", "--fail-on-breaking"],
    );
    assert_eq!(output.status.code(), Some(3));
}

#[test]
fn output_is_deterministic_and_o_writes_the_same_bytes() {
    let dir = TempDir::new().unwrap();
    for (old, new) in PAIRS {
        for format in FORMATS {
            let first = stdout(old, new, &["--format", format]);
            assert_eq!(first, stdout(old, new, &["--format", format]));
            let path = dir.path().join(format);
            let path = path.to_str().unwrap();
            assert_eq!(stdout(old, new, &["--format", format, "-o", path]), "");
            assert_eq!(fs::read_to_string(path).unwrap(), first);
        }
    }
}

#[test]
fn an_unchanged_contract_is_a_valid_empty_report() {
    for spec in [DIFF_OLD, GRAPHQL.0, PROTOBUF.0] {
        let log = sarif(spec, spec, &["--fail-on-breaking"]);
        assert_eq!(results(&log).len(), 0);
        assert_eq!(log["runs"][0]["tool"]["driver"]["rules"], json!([]));
        assert_eq!(
            stdout(spec, spec, &["--format", "github"]),
            "vimanam: no contract changes\n"
        );
        let suite = junit(spec, spec, &[]);
        assert_eq!(suite.children.len(), 1);
        assert_eq!(suite.children[0].attribute("name"), "no contract changes");
        assert!(suite.children[0].children.is_empty());
    }
}

#[test]
fn accepted_changes_are_shown_but_do_not_fail() {
    for (old, new) in [(DIFF_OLD, DIFF_NEW), GRAPHQL] {
        let dir = TempDir::new().unwrap();
        let breaking = ids(&json_doc(old, new, &[]), |c| c["severity"] == "breaking");
        let all: Vec<&str> = breaking.iter().map(String::as_str).collect();
        let accept = accept_file(&dir, &all);
        let args = ["--accept", accept.as_str(), "--fail-on-breaking"];

        let log = sarif(old, new, &args);
        let mut accepted = 0;
        for result in results(&log) {
            let id = result["properties"]["changeId"].as_str().unwrap();
            // Present on every result: SARIF 3.27.23.
            let suppressions = result["suppressions"].as_array().unwrap();
            assert_eq!(suppressions.len(), usize::from(all.contains(&id)));
            if let Some(suppression) = suppressions.first() {
                accepted += 1;
                assert_eq!(suppression["kind"], "external");
                assert_eq!(suppression["status"], "accepted");
                assert_eq!(suppression["justification"], "agreed with <clients>");
                assert_eq!(result["level"], "note");
                assert_eq!(result["properties"]["severity"], "breaking");
            }
        }
        assert_eq!(accepted, all.len());

        let found = github(old, new, &args);
        assert!(found.iter().all(|a| a.command != "error"));
        let notices = found.iter().filter(|a| a.command == "notice");
        assert_eq!(notices.count(), all.len());

        let suite = junit(old, new, &args);
        assert_eq!(suite.attribute("failures"), "0");
        assert_ne!(suite.attribute("skipped"), "0");
        for case in &suite.children {
            if let Some(skipped) = case.child("skipped") {
                assert!(skipped.text.contains("Accepted: agreed with <clients>."));
            }
        }
    }
}

#[test]
fn an_accepted_non_breaking_change_gets_no_notice() {
    let dir = TempDir::new().unwrap();
    let doc = json_doc(DIFF_OLD, DIFF_NEW, &[]);
    let all = ids(&doc, |_| true);
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    let accept = accept_file(&dir, &all);
    let args = ["--accept", accept.as_str()];
    let quiet = ids(&doc, |c| c["severity"] == "non_breaking");
    assert!(!quiet.is_empty());
    let found = github(DIFF_OLD, DIFF_NEW, &args);
    assert_eq!(found.len(), all.len() - quiet.len());
    assert!(found.iter().all(|a| a.command == "notice"));
    for id in &quiet {
        assert!(found.iter().all(|a| !a.message.contains(id.as_str())));
    }
}

#[test]
fn a_failed_case_lists_what_blocks_first() {
    let dir = TempDir::new().unwrap();
    let doc = json_doc(DIFF_OLD, DIFF_NEW, &[]);
    let both = ids(&doc, |c| {
        let native = &c["native"];
        c["severity"] == "breaking"
            && native["method"] == "GET"
            && native["path"] == "/widgets/{id}"
    });
    assert_eq!(both.len(), 2);
    // Whichever of the two comes first in the report.
    for accepted in 0..2 {
        let accept = accept_file(&dir, &[&both[accepted]]);
        let suite = junit(DIFF_OLD, DIFF_NEW, &["--accept", accept.as_str()]);
        let failure = case(&suite, "openapi.operation", "GET /widgets/{id}").child("failure");
        let lines: Vec<&str> = failure.unwrap().text.lines().collect();
        assert_eq!(lines[0], "1 of 2 changes breaking");
        assert!(lines[1].contains(&both[1 - accepted]), "{lines:#?}");
        assert!(lines[2].contains(&both[accepted]), "{lines:#?}");
    }
}

#[test]
fn a_case_with_an_unaccepted_breaking_change_still_fails() {
    let dir = TempDir::new().unwrap();
    let doc = json_doc(DIFF_OLD, DIFF_NEW, &[]);
    let one = ids(&doc, |c| c["native_kind"] == "response_removed");
    let accept = accept_file(&dir, &[&one[0]]);
    let args = ["--accept", accept.as_str()];
    let suite = junit(DIFF_OLD, DIFF_NEW, &args);
    let failure = case(&suite, "openapi.operation", "GET /widgets/{id}").child("failure");
    let failure = failure.unwrap();
    assert_eq!(failure.attribute("message"), "1 of 2 changes breaking");
    assert!(failure.text.contains("Accepted (breaking): result removed"));
    let gated = diff(
        DIFF_OLD,
        DIFF_NEW,
        &[&args[..], &["--format", "junit", "--fail-on-breaking"]].concat(),
    );
    assert_eq!(gated.status.code(), Some(3));
}

#[test]
fn accept_warnings_reach_every_format_and_strict_accept_fails_after_writing() {
    let dir = TempDir::new().unwrap();
    let stale = format!("vc2_{}", "0".repeat(64));
    let accept = accept_file(&dir, &[&stale]);
    let args = ["--accept", accept.as_str()];
    let log = sarif(DIFF_OLD, DIFF_NEW, &args);
    let notification = &log["runs"][0]["invocations"][0]["toolExecutionNotifications"][0];
    assert_eq!(notification["descriptor"]["id"], "accept_stale");
    assert_eq!(notification["properties"]["pointer"], stale);
    let last = github(DIFF_OLD, DIFF_NEW, &args).pop().unwrap();
    assert_eq!(last.command, "warning");
    assert_eq!(last.properties["title"], "Accept file warning");
    assert!(!last.properties.contains_key("file"));
    let suite = junit(DIFF_OLD, DIFF_NEW, &args);
    let name = format!("accept_stale accept {stale}");
    assert!(
        case(&suite, "vimanam.warning", &name)
            .child("skipped")
            .is_some()
    );

    for format in FORMATS {
        let path = dir.path().join(format);
        let path = path.to_str().unwrap();
        let strict = [
            &args[..],
            &["--strict-accept", "--format", format, "-o", path],
        ]
        .concat();
        assert_eq!(diff(DIFF_OLD, DIFF_NEW, &strict).status.code(), Some(1));
        let plain = stdout(
            DIFF_OLD,
            DIFF_NEW,
            &[&args[..], &["--format", format]].concat(),
        );
        assert_eq!(fs::read_to_string(path).unwrap(), plain);
    }
}

#[test]
fn flags_a_ci_format_would_ignore_are_rejected_before_output() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("out");
    for format in FORMATS {
        for (flags, message) in [
            (&["--contract", "1"][..], "requires --contract 2"),
            (&["--report"][..], "--report cannot be combined"),
            (
                &["--omit-surfaces"][..],
                "--omit-surfaces requires --format json",
            ),
            (
                &["--include-extensions", "x-a"][..],
                "--include-extensions requires --format json",
            ),
            (&["--context"][..], "--context renders Markdown"),
        ] {
            for (old, new) in [
                (DIFF_OLD, DIFF_NEW),
                GRAPHQL,
                PROTOBUF,
                ("missing", "missing"),
            ] {
                let args = [flags, &["--format", format, "-o", path.to_str().unwrap()]].concat();
                let output = diff(old, new, &args);
                let error = String::from_utf8_lossy(&output.stderr);
                assert_eq!(output.status.code(), Some(1), "{error}");
                assert!(error.contains(message), "{error}");
                assert!(error.contains(&format!("--format {format}")), "{error}");
                assert!(!path.exists());
            }
        }
    }
}

/// Spec text chosen to end a command, a line, a tag or a link early.
const HOSTILE: &str = "x%0A\r\n::stop-commands::t\n::error::pwned ##[add-mask]y\u{2028}\u{1b}[31m\
    <b a=\"1\">&amp;]]>\u{0}\u{ffff}\u{202e}[[ATTACHMENT|/etc/passwd]][a](javascript:x),b:c";

fn hostile_openapi(dir: &TempDir) -> (String, String) {
    let operation = |name: &str| {
        json!({
            "operationId": name,
            "tags": [HOSTILE],
            "parameters": [{"name": HOSTILE, "in": "query", "required": name == "b",
                            "type": "string", "default": format!("{HOSTILE}{name}")}],
            "responses": {"200": {"description": "ok", "schema": {"$ref": "#/definitions/Pet"}}}
        })
    };
    let spec = |name: &str| {
        json!({
            "swagger": "2.0",
            "info": {"title": HOSTILE, "version": "1"},
            "paths": {format!("/{HOSTILE}"): {"get": operation(name)},
                      format!("/{name}{HOSTILE}"): {"get": operation(&format!("{name}2"))}},
            "definitions": {
                "Pet": {"type": "object", "properties": {
                    HOSTILE: {"type": "string", "enum": [HOSTILE, name]}}},
                format!("Bad{HOSTILE}"): {"type": "object", "required": name},
            }
        })
    };
    (
        write_spec(dir, "old.json", &spec("a")),
        write_spec(dir, "new,a:b c%0A##[x].json", &spec("b")),
    )
}

#[test]
fn spec_text_cannot_inject_commands_or_markup() {
    let dir = TempDir::new().unwrap();
    let (old, new) = hostile_openapi(&dir);
    let doc = json_doc(&old, &new, &[]);
    assert!(!doc["warnings"].as_array().unwrap().is_empty());

    let output = diff(&old, &new, &["--format", "github"]);
    let found = annotations(std::str::from_utf8(&output.stdout).unwrap());
    let expected = ids(&doc, |c| c["severity"] != "non_breaking").len()
        + doc["warnings"].as_array().unwrap().len();
    assert_eq!(found.len(), expected);
    assert!(
        found
            .iter()
            .all(|a| ["error", "warning"].contains(&a.command.as_str()))
    );
    let file = &found[0].properties["file"];
    assert!(file.ends_with("new,a:b c%0A##[x].json"), "{file}");
    // The runner cuts a message at 4096 characters.
    assert!(found.iter().all(|a| a.message.chars().count() < 4096));

    let log = sarif(&old, &new, &[]);
    for result in results(&log) {
        let text = result["message"]["text"].as_str().unwrap();
        assert!(
            !text.contains("](") && !text.contains(char::is_control),
            "{text}"
        );
        let artifact = &result["locations"][0]["physicalLocation"]["artifactLocation"];
        let uri = artifact["uri"].as_str().unwrap();
        assert!(
            uri.ends_with("/new%2Ca%3Ab%20c%250A%23%23%5Bx%5D.json"),
            "{uri}"
        );
        assert!(uri.starts_with("file:///"), "{uri}");
        assert_eq!(artifact.get("uriBaseId"), None);
    }

    let suite = junit(&old, &new, &[]);
    for case in &suite.children {
        for child in &case.children {
            assert!(!child.text.contains("[[ATTACHMENT"));
        }
    }

    // The runner reads commands from stderr too.
    for format in FORMATS {
        let output = diff(&old, &new, &["--format", format]);
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(!stderr.is_empty());
        assert_eq!(annotations(&stderr), []);
    }
}

#[test]
fn a_report_on_stdout_has_no_older_runner_command() {
    let dir = TempDir::new().unwrap();
    let path = "/a##[add-mask]zz##vso[task.x]y";
    let spec = |paths: Value| {
        json!({"openapi": "3.0.0", "paths": paths,
        "info": {"title": "t", "version": "1"}})
    };
    let operation = json!({"get": {"responses": {"200": {"description": "ok"}}}});
    let old = write_spec(&dir, "old.json", &spec(json!({path: operation})));
    let new = write_spec(&dir, "new.json", &spec(json!({})));
    let doc = json_doc(&old, &new, &[]);
    let id = ids(&doc, |c| c["native_kind"] == "endpoint_removed");
    let accept = dir.path().join("accept.toml");
    fs::write(
        &accept,
        format!(
            "[[accept]]\nid = \"{}\"\nreason = \"\"\"x\n::error::##[debug]y\"\"\"\n",
            id[0]
        ),
    )
    .unwrap();
    let args = ["--accept", accept.to_str().unwrap()];
    for format in ["sarif", "junit"] {
        let log = stdout(&old, &new, &[&args[..], &["--format", format]].concat());
        assert_eq!(annotations(&log), [], "{log}");
        assert!(!log.contains("##vso["), "{log}");
    }
    // The parsed values are the ones from the spec.
    let log = sarif(&old, &new, &args);
    let removed = results(&log)
        .iter()
        .find(|r| r["ruleId"] == "endpoint_removed")
        .unwrap();
    let name = format!("GET {path}");
    assert!(removed["message"]["text"].as_str().unwrap().contains(&name));
    assert_eq!(
        removed["locations"][0]["logicalLocations"][0]["fullyQualifiedName"],
        name
    );
    assert_eq!(
        removed["suppressions"][0]["justification"],
        "x\n::error::##[debug]y"
    );
    let suite = junit(&old, &new, &args);
    let skipped = case(&suite, "openapi.operation", &name).child("skipped");
    assert!(skipped.unwrap().text.contains(&name));
}

#[test]
fn errors_that_quote_the_input_cannot_inject_commands() {
    let dir = TempDir::new().unwrap();
    let name = "a\n::error::x ##[error]y.json";
    let missing = dir.path().join(name);
    let output = diff(missing.to_str().unwrap(), DIFF_NEW, &["--format", "github"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        annotations(std::str::from_utf8(&output.stderr).unwrap()),
        []
    );

    let bad = dir.path().join("bad.graphql");
    fs::write(
        &bad,
        "type Query { a: Int }\ntype A { ::error::x }\n##[error]y\n",
    )
    .unwrap();
    let output = diff(GRAPHQL.0, bad.to_str().unwrap(), &["--format", "github"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        annotations(std::str::from_utf8(&output.stderr).unwrap()),
        []
    );
}

#[test]
fn description_changes_stay_on_one_line() {
    let dir = TempDir::new().unwrap();
    let write = |name: &str, text: &str| {
        let path = dir.path().join(name);
        fs::write(
            &path,
            format!("\"\"\"\n{text}\n\"\"\"\ntype Query {{ a: Int }}\n"),
        )
        .unwrap();
        path.to_str().unwrap().to_string()
    };
    let old = write("old.graphql", "first");
    let new = write("new.graphql", "second\n::error::x\n<b>");
    let args = ["--report-descriptions"];
    let found = github(&old, &new, &args);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].command, "warning");
    assert_eq!(results(&sarif(&old, &new, &args)).len(), 1);
    junit(&old, &new, &args);
}

#[test]
fn an_unparsed_definition_warns_in_every_format() {
    let dir = TempDir::new().unwrap();
    let spec = |kind: &str| {
        json!({
            "swagger": "2.0", "info": {"title": "t", "version": "1"},
            "paths": {"/a": {"get": {"responses": {"200": {"description": "ok",
                "schema": {"$ref": "#/definitions/Bad"}}}}}},
            "definitions": {"Bad": {"type": "object", "required": "id",
                "properties": {"id": {"type": kind}}}}
        })
    };
    let old = write_spec(&dir, "old.json", &spec("string"));
    let new = write_spec(&dir, "new.json", &spec("integer"));
    let warnings = json_doc(&old, &new, &[])["warnings"].clone();
    assert_eq!(warnings.as_array().unwrap().len(), 2);

    let log = sarif(&old, &new, &[]);
    let run = &log["runs"][0];
    let notifications = &run["invocations"][0]["toolExecutionNotifications"];
    assert_eq!(notifications.as_array().unwrap().len(), 2);
    for (notification, warning) in notifications
        .as_array()
        .unwrap()
        .iter()
        .zip(warnings.as_array().unwrap())
    {
        assert_eq!(notification["message"]["text"], warning["message"]);
        assert_eq!(notification["properties"]["spec"], warning["spec"]);
        // Only the new file is in the checkout.
        let location = &notification["locations"][0]["physicalLocation"]["artifactLocation"];
        match warning["spec"].as_str().unwrap() {
            "new" => assert!(location["uri"].as_str().unwrap().ends_with("/new.json")),
            _ => assert_eq!(notification.get("locations"), None),
        }
    }
    assert_eq!(
        run["tool"]["driver"]["notifications"][0]["id"],
        "unparsed_definition"
    );

    let found = github(&old, &new, &[]);
    let warned: Vec<_> = found
        .iter()
        .filter(|a| a.properties["title"] == "Input warning")
        .collect();
    assert_eq!(warned.len(), 2);
    // Only the new file is in the checkout.
    let with_file = warned.iter().filter(|a| a.properties.contains_key("file"));
    assert_eq!(with_file.count(), 1);

    let suite = junit(&old, &new, &[]);
    for side in ["old", "new"] {
        let name = format!("unparsed_definition {side} /definitions/Bad");
        assert!(
            case(&suite, "vimanam.warning", &name)
                .child("skipped")
                .is_some()
        );
    }
}

#[test]
fn duplicate_graphql_members_warn_in_every_format() {
    let dir = TempDir::new().unwrap();
    let write = |name: &str, text: &str| {
        let path = dir.path().join(name);
        fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_string()
    };
    let old = write(
        "old.graphql",
        "type Query { user(id: ID!): User  user(id: ID!): User }\ntype User { id: ID }\n",
    );
    // The interface `I` and the field `I` share the coordinate `Query.I`.
    let new = write(
        "new.graphql",
        "type Query implements I & I { I: Int  I: Int  user(id: ID!): User }\n\
         interface I { I: Int }\ntype User { id: ID }\n",
    );
    let stale = format!("vc2_{}", "0".repeat(64));
    let accept = accept_file(&dir, &[&stale]);
    let args = ["--accept", accept.as_str()];
    let doc = json_doc(&old, &new, &args);
    let warnings = doc["warnings"].as_array().unwrap();
    let keys: Vec<_> = warnings
        .iter()
        .map(|w| ["code", "spec", "pointer"].map(|key| w[key].as_str().unwrap()))
        .collect();
    let code = "duplicate_graphql_member";
    assert_eq!(
        keys,
        [
            [code, "old", "Query.user"],
            [code, "new", "Query.I"],
            [code, "new", "Query.I"],
            ["accept_stale", "accept", stale.as_str()],
        ]
    );
    let small = json_doc(&old, &new, &[&args[..], &["--omit-surfaces"]].concat());
    assert_eq!(small["warnings"], doc["warnings"]);

    // The same text as on stderr, in the same order.
    let messages: Vec<&str> = warnings
        .iter()
        .map(|w| w["message"].as_str().unwrap())
        .collect();
    assert!(
        messages[0].starts_with("old: ignoring identical duplicate GraphQL field Query.user in ")
    );
    let output = diff(&old, &new, &[&args[..], &["--format", "json"]].concat());
    let stderr = String::from_utf8(output.stderr).unwrap();
    let expected = [
        format!("vimanam: {}", messages[0]),
        format!("vimanam: {}", messages[1]),
        format!("vimanam: {}", messages[2]),
        format!("vimanam: warning: {}", messages[3]),
    ];
    assert_eq!(stderr.lines().collect::<Vec<_>>(), expected);

    let log = sarif(&old, &new, &args);
    let notifications = &log["runs"][0]["invocations"][0]["toolExecutionNotifications"];
    let shown: Vec<_> = notifications
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["message"]["text"].as_str().unwrap())
        .collect();
    assert_eq!(shown, messages);

    let found = github(&old, &new, &args);
    let input: Vec<_> = found
        .iter()
        .filter(|a| a.properties["title"] == "Input warning")
        .map(|a| (a.message.as_str(), a.properties.contains_key("file")))
        .collect();
    assert_eq!(
        input,
        [
            (messages[0], false),
            (messages[1], true),
            (messages[2], true)
        ]
    );

    let suite = junit(&old, &new, &args);
    for (name, message) in [
        ("duplicate_graphql_member old Query.user", messages[0]),
        ("duplicate_graphql_member new Query.I", messages[1]),
        ("duplicate_graphql_member new Query.I (2)", messages[2]),
    ] {
        let skipped = case(&suite, "vimanam.warning", name).child("skipped");
        assert_eq!(skipped.unwrap().text, format!("Warning: {message}"));
    }

    // They are not accept problems, so `--strict-accept` still passes, and they
    // do not fail a gate.
    let empty = write("empty.toml", "");
    for format in ["json", "sarif", "github", "junit"] {
        let args = [
            "--accept",
            empty.as_str(),
            "--strict-accept",
            "--fail-on-breaking",
            "--format",
            format,
        ];
        assert_eq!(diff(&old, &old, &args).status.code(), Some(0), "{format}");
    }
    assert_eq!(json_doc(GRAPHQL.0, GRAPHQL.1, &[]).get("warnings"), None);
}

#[test]
fn a_widely_used_type_stays_one_bounded_result() {
    let dir = TempDir::new().unwrap();
    let spec = |kind: &str| {
        let paths: serde_json::Map<String, Value> = (0..300)
            .map(|n| {
                (
                    format!("/things/{n}"),
                    json!({"get": {"operationId": format!("get{n}"), "responses": {"200":
                        {"description": "ok", "content": {"application/json":
                            {"schema": {"$ref": "#/components/schemas/Shared"}}}}}}}),
                )
            })
            .collect();
        json!({"openapi": "3.0.0", "info": {"title": "t", "version": "1"}, "paths": paths,
               "components": {"schemas": {"Shared": {"type": "object",
                   "properties": {"id": {"type": kind}}}}}})
    };
    let old = write_spec(&dir, "old.json", &spec("string"));
    let new = write_spec(&dir, "new.json", &spec("integer"));
    let log = sarif(&old, &new, &[]);
    let shared: Vec<_> = results(&log)
        .iter()
        .filter(|r| r["ruleId"] == "component_schema_changed")
        .collect();
    assert_eq!(shared.len(), 1);
    assert_eq!(shared[0]["properties"]["useCount"], 300);
    assert_eq!(
        shared[0]["properties"]["uses"].as_array().unwrap().len(),
        20
    );
    let text = shared[0]["message"]["text"].as_str().unwrap();
    assert!(
        text.contains(
            "Affects 300 uses: GET /things/0 response 200, GET /things/1 response 200, \
             GET /things/2 response 200 and 297 more."
        ),
        "{text}"
    );
    // The type fact repeats the component fact's edit, so it comes second.
    let found = github(&old, &new, &[]);
    assert_eq!(found.len(), 2);
    assert!(found[1].message.contains("Same edit as vc2_"));
}

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn locations_are_relative_to_the_repository() {
    let dir = TempDir::new().unwrap();
    let repo = dir.path();
    let spec = "api specs/v1.json";
    fs::create_dir_all(repo.join("api specs/deep")).unwrap();
    git(repo, &["init", "-q", "-b", "main"]);
    fs::copy(DIFF_OLD, repo.join(spec)).unwrap();
    fs::copy(DIFF_OLD, repo.join("old.json")).unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-qm", "old"]);
    fs::copy(DIFF_NEW, repo.join(spec)).unwrap();
    git(repo, &["commit", "-qam", "new"]);

    let run = |cwd: &Path, args: &[&str]| {
        let output = vimanam()
            .current_dir(cwd)
            .arg("diff")
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let refs = ["--from-ref", "HEAD~1", "--to-ref", "HEAD", "--spec", spec];
    let files = ["../../old.json", "../v1.json"];
    let absolute = repo.join(spec);
    let mixed = ["../../old.json", absolute.to_str().unwrap()];
    for (cwd, args) in [
        (repo.to_path_buf(), &refs[..]),
        (repo.join("api specs/deep"), &files[..]),
        (repo.join("api specs/deep"), &mixed[..]),
    ] {
        let log: Value =
            serde_json::from_str(&run(&cwd, &[args, &["--format", "sarif"]].concat())).unwrap();
        assert_valid_sarif(&log);
        let artifact = &results(&log)[0]["locations"][0]["physicalLocation"]["artifactLocation"];
        assert_eq!(
            artifact,
            &json!({"uri": "api%20specs/v1.json", "uriBaseId": "%SRCROOT%"})
        );
        let found = annotations(&run(&cwd, &[args, &["--format", "github"]].concat()));
        assert_eq!(found[0].properties["file"], spec);
        let suites = parse_xml(&run(&cwd, &[args, &["--format", "junit"]].concat()));
        assert_eq!(suites.children[0].attribute("file"), spec);
    }

    // Code scanning cannot show a symlinked path, so its target is named.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("api specs/v1.json", repo.join("link.json")).unwrap();
        let found = annotations(&run(repo, &["old.json", "link.json", "--format", "github"]));
        assert_eq!(found[0].properties["file"], spec);
    }
}

#[test]
fn history_does_not_offer_the_ci_formats() {
    let output = vimanam()
        .args([
            "history",
            "--from-ref",
            "a",
            "--to-ref",
            "b",
            "--format",
            "sarif",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.contains("[possible values: markdown, json]"),
        "{error}"
    );
}
