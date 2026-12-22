//! `--include-operation`/`--include-operation-id`: exact operations kept beside
//! a `--method-filter` (#240).

use crate::common::{vimanam, write_spec};
use serde_json::{Value, json};

fn run(args: &[&str]) -> (i32, String, String) {
    let output = vimanam().args(args).output().unwrap();
    (
        output.status.code().unwrap(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

/// Two GETs, a read-only POST query, a mutating POST and a deprecated POST.
fn api() -> Value {
    let op = |tag: &str, id: &str| {
        json!({"tags": [tag], "operationId": id, "responses": {"200": {
            "description": "ok", "content": {"application/json": {"schema": {
                "type": "object", "properties": {"a": {"type": "object", "properties": {
                    "b": {"type": "string"}}}}}}}}}})
    };
    let mut old_search = op("Search", "oldSearch");
    old_search["deprecated"] = json!(true);
    json!({
        "openapi": "3.0.3",
        "info": {"title": "Reads", "version": "1"},
        "paths": {
            "/users": {"get": op("Users", "listUsers"), "post": op("Users", "createUser")},
            "/queries": {"get": op("Search", "listQueries"), "post": op("Search", "runQuery")},
            "/old-queries": {"post": old_search}
        }
    })
}

struct Fixture {
    dir: tempfile::TempDir,
    path: String,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = write_spec(&dir, "api.json", &api());
    Fixture { dir, path }
}

fn operations(fixture: &Fixture, extra: &[&str]) -> Vec<String> {
    let args = [
        &[fixture.path.as_str(), "--detail", "basic", "--flat"][..],
        extra,
    ]
    .concat();
    let (code, stdout, stderr) = run(&args);
    assert_eq!(code, 0, "{stderr}");
    let mut found: Vec<String> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("**Operation:** "))
        .map(str::to_owned)
        .collect();
    found.sort();
    found
}

const GET_ONLY: [&str; 2] = ["GET /queries", "GET /users"];
const WITH_QUERY: [&str; 3] = ["GET /queries", "GET /users", "POST /queries"];

#[test]
fn included_operations_join_the_method_filter() {
    let fixture = fixture();
    let filter = ["--method-filter", "GET"];
    assert_eq!(operations(&fixture, &filter), GET_ONLY);
    for include in [
        ["--include-operation", "POST /queries"],
        ["--include-operation", "post /queries"],
        ["--include-operation-id", "runQuery"],
    ] {
        let args = [&filter[..], &include].concat();
        assert_eq!(operations(&fixture, &args), WITH_QUERY, "{include:?}");
    }
    // Naming an operation the filter keeps anyway changes nothing.
    let args = [&filter[..], &["--include-operation", "GET /users"]].concat();
    assert_eq!(operations(&fixture, &args), GET_ONLY);
}

#[test]
fn every_mode_covers_the_included_operation_and_no_other_post() {
    let fixture = fixture();
    let scope = [
        "--method-filter",
        "GET",
        "--include-operation",
        "POST /queries",
    ];
    for mode in [
        &["--detail", "basic"][..],
        &["--detail", "basic", "--method"],
        &["--detail", "basic", "--group-by", "path"],
        &["--costs"],
    ] {
        let (code, stdout, _) = run(&[&[fixture.path.as_str()][..], &scope, mode].concat());
        assert_eq!(code, 0);
        assert!(stdout.contains("POST /queries"), "{mode:?}: {stdout}");
        assert!(!stdout.contains("POST /users"), "{mode:?}: {stdout}");
    }
    let (_, stats, _) = run(&[&[fixture.path.as_str(), "--stats"][..], &scope].concat());
    let total = stats
        .lines()
        .find(|line| line.starts_with("TOTAL"))
        .unwrap();
    assert_eq!(total.split_whitespace().nth(1), Some("3"), "{stats}");

    let out = fixture.dir.path().join("skill");
    let args = [
        &[fixture.path.as_str(), "--output-mode", "skill"][..],
        &["-o", out.to_str().unwrap()],
        &scope,
    ]
    .concat();
    assert_eq!(run(&args).0, 0);
    let mut titles: Vec<String> = std::fs::read_dir(out.join("endpoints"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.file_name().unwrap() != "index.md")
        .map(|path| {
            let page = std::fs::read_to_string(path).unwrap();
            page.lines().next().unwrap().to_owned()
        })
        .collect();
    titles.sort();
    assert_eq!(titles, WITH_QUERY.map(|operation| format!("# {operation}")));
}

/// The flag widens the method filter alone; any other filter still removes the
/// operation, and says so.
#[test]
fn other_filters_still_apply_with_a_warning() {
    let fixture = fixture();
    for (filter, include, flag) in [
        (
            &["--exclude-deprecated"][..],
            "POST /old-queries",
            "--exclude-deprecated",
        ),
        (
            &["--path-filter", "/users"],
            "POST /queries",
            "--path-filter",
        ),
        (
            &["--service-filter", "Users"],
            "POST /queries",
            "--service-filter",
        ),
    ] {
        let args = [
            &[fixture.path.as_str(), "--method-filter", "GET"][..],
            &["--include-operation", include, "--detail", "basic"],
            filter,
        ]
        .concat();
        let (code, stdout, stderr) = run(&args);
        assert_eq!(code, 0);
        assert!(!stdout.contains(include), "{filter:?}: {stdout}");
        assert!(
            stderr.contains(&format!(
                "--include-operation {include:?} matched an operation removed by {flag};"
            )),
            "{filter:?}: {stderr}"
        );
    }
}

#[test]
fn typos_fail_before_creating_output() {
    let fixture = fixture();
    let out = fixture.dir.path().join("never.md");
    for (include, expected) in [
        (
            ["--include-operation", "POST /querys"],
            r#"--include-operation matched no endpoint: "POST /querys" (did you mean "POST /queries"?)"#,
        ),
        (
            ["--include-operation-id", "runQuerry"],
            r#"--include-operation-id matched no endpoint: "runQuerry" (did you mean "runQuery"?)"#,
        ),
    ] {
        let args = [
            &[fixture.path.as_str(), "--method-filter", "GET"][..],
            &["-o", out.to_str().unwrap()],
            &include,
        ]
        .concat();
        let (code, _, stderr) = run(&args);
        assert_eq!(code, 1);
        assert!(stderr.contains(expected), "{stderr}");
        assert!(!out.exists());
    }
    // Without a method filter there is nothing to widen.
    let (code, _, stderr) = run(&[&fixture.path, "--include-operation", "POST /queries"]);
    assert_eq!(code, 2);
    assert!(stderr.contains("--method-filter"), "{stderr}");
}

/// Each generated command must still find the operation it was written for.
#[test]
fn retrieval_commands_for_an_included_operation_work() {
    let fixture = fixture();
    let base = [
        &[fixture.path.as_str(), "--method-filter", "GET"][..],
        &["--include-operation", "POST /queries"],
        &["--detail", "full", "--include-schemas"],
        &["--schema-depth", "0", "--no-report"],
    ]
    .concat();
    for extra in [&[][..], &["--operation", "POST /queries"]] {
        let (_, stdout, _) = run(&[&base[..], extra].concat());
        let command = stdout
            .match_indices("vimanam '")
            .map(|(index, _)| stdout[index..].split(" |").next().unwrap())
            .find(|command| command.contains("--operation 'POST /queries'"))
            .unwrap_or_else(|| panic!("no command for the operation: {stdout}"));
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(command.replacen("vimanam", env!("CARGO_BIN_EXE_vimanam"), 1))
            .output()
            .unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(output.status.success(), "{command}");
        assert!(
            text.contains("**Operation:** POST /queries"),
            "{command}: {text}"
        );
    }
}
