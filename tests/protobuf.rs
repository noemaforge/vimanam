use prost::Message as _;
use serde_json::{Value, json};
use std::{fs, path::Path};
use vimanam::contract::{
    Change, ChangeKind, Severity,
    protobuf::{self, Document},
};
fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/protobuf")
        .join(name)
}
fn source(body: &str) -> Document {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("api.proto");
    fs::write(&path, format!("syntax = \"proto3\"; package demo; {body}")).unwrap();
    Document::read(&path, &[]).unwrap()
}
fn compare(a: &str, b: &str) -> Vec<Change> {
    protobuf::diff(&source(a), &source(b)).unwrap()
}
fn has_rule(changes: &[Change], rule: &str, impact: &str) -> bool {
    changes.iter().any(|c| {
        c.native_kind == rule
            && c.severity == Severity::Breaking
            && c.impacts.iter().any(|i| i == impact)
    })
}
#[test]
fn public_health_versions_and_descriptor_parity() {
    let a = Document::read(&fixture("health-v1.0.0.proto"), &[]).unwrap();
    let b = Document::read(&fixture("health-v1.20.0.proto"), &[]).unwrap();
    let changes = protobuf::diff(&a, &b).unwrap();
    let expected: Value =
        serde_json::from_slice(&fs::read(fixture("health-expected.json")).unwrap()).unwrap();
    let actual=Value::Array(changes.iter().map(|c|json!({"kind":c.kind,"native_kind":c.native_kind,"severity":c.severity,"name":match &c.native {vimanam::contract::NativeLocation::Protobuf{full_name,..}=>full_name,_=>panic!()}})).collect());
    assert_eq!(actual, expected);
    let ad = Document::read(&fixture("health-v1.0.0.pb"), &[]).unwrap();
    let bd = Document::read(&fixture("health-v1.20.0.pb"), &[]).unwrap();
    assert_eq!(changes, protobuf::diff(&ad, &bd).unwrap());
    assert_eq!(protobuf::adapt(&a), protobuf::adapt(&ad));
}
#[test]
fn incompatible_field_type_is_wire_break() {
    assert!(has_rule(
        &compare(
            "message M { int32 id = 1; }",
            "message M { string id = 1; }"
        ),
        "FIELD_SAME_TYPE",
        "wire"
    ));
}

#[test]
fn required_field_addition_breaks_only_when_parent_message_survives() {
    let (old, new) = proto2_pair(
        "syntax=\"proto2\"; message Existing {}",
        "syntax=\"proto2\"; message Existing {} message Added { required int32 id=1; }",
    );
    for (old, new) in [
        (&old, &new),
        (
            &Document::decode(&old.descriptor_bytes).unwrap(),
            &Document::decode(&new.descriptor_bytes).unwrap(),
        ),
    ] {
        let changes = protobuf::diff(old, new).unwrap();
        assert!(changes.iter().any(|c| {
            c.kind == ChangeKind::FieldAdded
                && c.native_kind == "PROTOBUF_SURFACE_CHANGED"
                && c.severity == Severity::NonBreaking
                && c.impacts.is_empty()
        }));
    }

    let (old, new) = proto2_pair(
        "syntax=\"proto2\"; message Existing {}",
        "syntax=\"proto2\"; message Existing { required int32 id=1; }",
    );
    for (old, new) in [
        (&old, &new),
        (
            &Document::decode(&old.descriptor_bytes).unwrap(),
            &Document::decode(&new.descriptor_bytes).unwrap(),
        ),
    ] {
        assert!(has_rule(
            &protobuf::diff(old, new).unwrap(),
            "PROTOBUF_SURFACE_CHANGED",
            "wire"
        ));
    }
}
#[test]
fn unreserved_field_removal_is_wire_break() {
    assert!(has_rule(
        &compare("message M { int32 id = 1; }", "message M {}"),
        "FIELD_NO_DELETE_UNLESS_NUMBER_RESERVED",
        "wire"
    ));
}
#[test]
fn reserved_field_removal_only_breaks_source() {
    let c = compare("message M { int32 id = 1; }", "message M { reserved 1; }");
    assert!(has_rule(&c, "FIELD_NO_DELETE", "source"));
    assert!(!c.iter().any(|c| c.impacts.iter().any(|i| i == "wire")));
}
#[test]
fn enum_number_reassignment_is_wire_break() {
    assert!(has_rule(
        &compare("enum E { ZERO=0; A=1; B=2; }", "enum E { ZERO=0; A=2; }"),
        "ENUM_VALUE_NUMBER_REUSED",
        "wire"
    ));
}
#[test]
fn enum_moved_onto_occupied_number_is_wire_break_and_cross_enum_move_is_not() {
    // #190 repro 1: A moves onto occupied 2 (kept by B) while reserving old number 1.
    let repro1_old = source("enum E { ZERO=0; A=1; B=2; }");
    let repro1_new = source("enum E { option allow_alias=true; reserved 1; ZERO=0; B=2; A=2; }");
    for (old, new) in [
        (&repro1_old, &repro1_new),
        (
            &Document::decode(&repro1_old.descriptor_bytes).unwrap(),
            &Document::decode(&repro1_new.descriptor_bytes).unwrap(),
        ),
    ] {
        let changes = protobuf::diff(old, new).unwrap();
        assert!(has_rule(&changes, "ENUM_VALUE_NUMBER_REUSED", "wire"));
        assert!(changes.iter().any(|c| {
            c.native_kind == "ENUM_VALUE_NUMBER_REUSED"
                && c.details == json!({"number": 2, "reused": true})
                && matches!(
                    &c.native,
                    vimanam::contract::NativeLocation::Protobuf {
                        full_name,
                        number: Some(2),
                    } if full_name == "demo.B"
                )
        }));
    }

    // #190 repro 2: aliased B moves from 1 (kept by A) onto 2 (kept by C), nothing reserved.
    let repro2 = compare(
        "enum E { option allow_alias=true; ZERO=0; A=1; B=1; C=2; }",
        "enum E { option allow_alias=true; ZERO=0; A=1; B=2; C=2; }",
    );
    assert!(has_rule(&repro2, "ENUM_VALUE_NUMBER_REUSED", "wire"));

    // Moving a label to a fresh number with its old number reserved is source-only.
    let fresh = compare(
        "enum E { ZERO=0; A=1; B=2; }",
        "enum E { reserved 1; ZERO=0; A=3; B=2; }",
    );
    assert!(has_rule(&fresh, "ENUM_VALUE_NO_DELETE", "source"));
    assert!(!fresh.iter().any(|c| c.impacts.iter().any(|i| i == "wire")));

    // Moving a C++-scoped enum value name from E1 to a sibling enum E2 in the same package
    // must not false-fire ENUM_VALUE_NUMBER_REUSED across unrelated enums.
    let cross_enum = compare(
        "enum E1 { E1_ZERO=0; FOO=1; } enum E2 { E2_ZERO=0; BAR=2; }",
        "enum E1 { reserved 1; E1_ZERO=0; } enum E2 { option allow_alias=true; E2_ZERO=0; BAR=2; FOO=2; }",
    );
    assert!(
        !cross_enum
            .iter()
            .any(|c| c.native_kind == "ENUM_VALUE_NUMBER_REUSED"),
        "{cross_enum:#?}"
    );
    assert!(
        !cross_enum
            .iter()
            .any(|c| c.impacts.iter().any(|i| i == "wire")),
        "{cross_enum:#?}"
    );
}
#[test]
fn enum_unreserved_removal_is_wire_break() {
    assert!(has_rule(
        &compare("enum E { ZERO=0; A=1; }", "enum E { ZERO=0; }"),
        "ENUM_VALUE_NO_DELETE_UNLESS_NUMBER_RESERVED",
        "wire"
    ));
}
#[test]
fn enum_reserved_removal_only_breaks_source() {
    let c = compare("enum E { ZERO=0; A=1; }", "enum E { reserved 1; ZERO=0; }");
    assert!(has_rule(&c, "ENUM_VALUE_NO_DELETE", "source"));
    assert!(!c.iter().any(|c| c.impacts.iter().any(|i| i == "wire")));
}
#[test]
fn oneof_membership_is_wire_break() {
    assert!(has_rule(
        &compare(
            "message M { string id=1; }",
            "message M { oneof value { string id=1; } }"
        ),
        "FIELD_SAME_ONEOF",
        "wire"
    ));
}
#[test]
fn presence_breaks_source_only_while_syntax_and_renamed_extension_syntax_break_wire() {
    // #192: proto3 explicit presence (`int32` <-> `optional int32`) breaks source only.
    for (old, new) in [
        (
            source("message M { int32 a = 1; }"),
            source("message M { optional int32 a = 1; }"),
        ),
        (
            source("message M { optional int32 a = 1; }"),
            source("message M { int32 a = 1; }"),
        ),
    ] {
        for (o, n) in [
            (&old, &new),
            (
                &Document::decode(&old.descriptor_bytes).unwrap(),
                &Document::decode(&new.descriptor_bytes).unwrap(),
            ),
        ] {
            let changes = protobuf::diff(o, n).unwrap();
            assert_eq!(changes.len(), 1, "{changes:#?}");
            assert_eq!(changes[0].kind, ChangeKind::ConstraintChanged);
            assert_eq!(changes[0].native_kind, "FIELD_SAME_PRESENCE");
            assert_eq!(changes[0].severity, Severity::Breaking);
            assert_eq!(changes[0].impacts, ["source"]);
        }
    }

    // #192: file syntax (`proto2` <-> `proto3`) breaks wire and source under FILE_SAME_SYNTAX.
    let (p2, p3) = proto2_pair(
        "syntax = \"proto2\"; package demo; message M { optional int32 a = 1; }",
        "syntax = \"proto3\"; package demo; message M { optional int32 a = 1; }",
    );
    for (old, new) in [
        (&p2, &p3),
        (
            &Document::decode(&p2.descriptor_bytes).unwrap(),
            &Document::decode(&p3.descriptor_bytes).unwrap(),
        ),
    ] {
        let changes = protobuf::diff(old, new).unwrap();
        assert!(has_rule(&changes, "FILE_SAME_SYNTAX", "wire"));
        assert!(has_rule(&changes, "FILE_SAME_SYNTAX", "source"));
        let syntax_changes = changes
            .iter()
            .filter(|c| c.native_kind == "FILE_SAME_SYNTAX")
            .collect::<Vec<_>>();
        assert!(!syntax_changes.is_empty());
        assert!(syntax_changes.iter().all(|c| {
            c.details["before"]["value"] == "" && c.details["after"]["value"] == "proto3"
        }));
        assert_eq!(
            syntax_changes
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            [
                "vc2_2e660f8fb98af3b41388504f9ea50222aab7b1900ae280e9b8bcee1580827aba",
                "vc2_9dd7667d5d5217c56beb23dce67e94b9c461286829dab95be6b679545e43297c",
            ]
        );
        assert!(changes.iter().all(|c| {
            c.native_kind != "PROTOBUF_SURFACE_CHANGED" || c.details["pointer"] != "/syntax"
        }));
    }

    // Renamed extension-only file switching proto2 -> proto3 still emits FILE_SAME_SYNTAX.
    let root = tempfile::tempdir().unwrap();
    let old_dir = root.path().join("old");
    let new_dir = root.path().join("new");
    fs::create_dir_all(&old_dir).unwrap();
    fs::create_dir_all(&new_dir).unwrap();
    fs::write(
        old_dir.join("v1_ext.proto"),
        "syntax = \"proto2\"; package demo; import \"google/protobuf/descriptor.proto\"; extend google.protobuf.FieldOptions { optional string tag = 50001; }",
    )
    .unwrap();
    fs::write(
        new_dir.join("v2_ext.proto"),
        "syntax = \"proto3\"; package demo; import \"google/protobuf/descriptor.proto\"; extend google.protobuf.FieldOptions { optional string tag = 50001; }",
    )
    .unwrap();
    let old_ext = Document::read(&old_dir.join("v1_ext.proto"), &[]).unwrap();
    let new_ext = Document::read(&new_dir.join("v2_ext.proto"), &[]).unwrap();
    let renamed_changes = protobuf::diff(&old_ext, &new_ext).unwrap();
    assert!(
        has_rule(&renamed_changes, "FILE_SAME_SYNTAX", "wire"),
        "{renamed_changes:#?}"
    );
    assert!(
        has_rule(&renamed_changes, "FILE_SAME_SYNTAX", "source"),
        "{renamed_changes:#?}"
    );
}

#[test]
fn implicit_and_explicit_proto2_syntax_compare_equal_and_keep_raw_attributes() {
    let (implicit, renamed) = proto2_pair(
        "syntax = \"proto2\"; package demo; message M { optional int32 id = 1; }",
        "syntax = \"proto2\"; package demo; message M { optional int32 id = 1; }",
    );
    let mut descriptor =
        prost_types::FileDescriptorSet::decode(implicit.descriptor_bytes.as_slice()).unwrap();
    descriptor.file[0].syntax = Some("proto2".into());
    let explicit = Document::decode(&descriptor.encode_to_vec()).unwrap();

    assert!(protobuf::diff(&implicit, &explicit).unwrap().is_empty());

    // File renames take a separate syntax comparison path in `protobuf::diff`.
    let mut renamed_descriptor =
        prost_types::FileDescriptorSet::decode(renamed.descriptor_bytes.as_slice()).unwrap();
    renamed_descriptor.file[0].syntax = Some("proto2".into());
    let renamed_explicit = Document::decode(&renamed_descriptor.encode_to_vec()).unwrap();
    assert!(
        protobuf::diff(&implicit, &renamed_explicit)
            .unwrap()
            .is_empty()
    );
    let implicit_contract = protobuf::adapt(&implicit);
    let explicit_contract = protobuf::adapt(&explicit);
    let syntax_values = |contract: &vimanam::contract::Contract| {
        contract
            .entities
            .iter()
            .filter(|e| e.attributes.get("syntax").is_some())
            .map(|e| e.attributes["syntax"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert!(
        syntax_values(&implicit_contract)
            .iter()
            .all(|syntax| syntax.is_empty())
    );
    assert!(!syntax_values(&implicit_contract).is_empty());
    assert!(
        syntax_values(&explicit_contract)
            .iter()
            .all(|syntax| syntax == "proto2")
    );
    assert!(!syntax_values(&explicit_contract).is_empty());
}
#[test]
fn field_rename_is_source_not_wire_break() {
    let c = compare(
        "message M { string old_name=1; }",
        "message M { string new_name=1; }",
    );
    assert!(has_rule(&c, "FIELD_SAME_NAME", "source"));
    assert!(!c.iter().any(|c| c.impacts.iter().any(|i| i == "wire")));
}
#[test]
fn message_and_enum_renames_break_source() {
    let c = compare(
        "message M {} enum E { ZERO=0; }",
        "message NewM {} enum NewE { ZERO=0; }",
    );
    assert!(has_rule(&c, "MESSAGE_NO_DELETE", "source"));
    assert!(has_rule(&c, "ENUM_NO_DELETE", "source"));
    assert!(!c.iter().any(|c| c.impacts.iter().any(|i| i == "wire")));
}
#[test]
fn service_and_rpc_renames_break_wire_and_source() {
    let c = compare(
        "message M {} service S { rpc Old(M) returns (M); }",
        "message M {} service S { rpc New(M) returns (M); }",
    );
    assert!(has_rule(&c, "RPC_NO_DELETE", "source"));
    assert!(has_rule(&c, "RPC_NO_DELETE", "wire"));
    let c = compare(
        "message M {} service S { rpc R(M) returns (M); }",
        "message M {} service NewS { rpc R(M) returns (M); }",
    );
    assert!(has_rule(&c, "SERVICE_NO_DELETE", "source"));
    assert!(has_rule(&c, "SERVICE_NO_DELETE", "wire"));
}
#[test]
fn streaming_changes_break_wire_and_source() {
    let c = compare(
        "message M {} service S { rpc R(M) returns (M); }",
        "message M {} service S { rpc R(stream M) returns (stream M); }",
    );
    for rule in ["RPC_SAME_CLIENT_STREAMING", "RPC_SAME_SERVER_STREAMING"] {
        assert!(has_rule(&c, rule, "source"), "{rule} source");
        assert!(has_rule(&c, rule, "wire"), "{rule} wire");
    }
    // Each direction is classified on its own, and impacts are excluded from
    // `vc2_` hashing, so the change IDs predate the wire impact (#153).
    let client = compare(
        "message M {} service S { rpc R(M) returns (M); }",
        "message M {} service S { rpc R(stream M) returns (M); }",
    );
    assert_eq!(client.len(), 1);
    assert_eq!(client[0].native_kind, "RPC_SAME_CLIENT_STREAMING");
    assert_eq!(client[0].impacts, ["wire", "source", "wire_json"]);
    let mut legacy = client[0].clone();
    legacy.impacts = vec!["source".into(), "wire_json".into()];
    legacy.refresh_id();
    assert_eq!(legacy.id, client[0].id);
    let server = compare(
        "message M {} service S { rpc R(stream M) returns (stream M); }",
        "message M {} service S { rpc R(stream M) returns (M); }",
    );
    assert_eq!(server.len(), 1);
    assert_eq!(server[0].native_kind, "RPC_SAME_SERVER_STREAMING");
    assert!(has_rule(&server, "RPC_SAME_SERVER_STREAMING", "wire"));
}
#[test]
fn json_name_changes_break_source() {
    assert!(has_rule(
        &compare(
            "message M { string id=1; }",
            "message M { string id=1 [json_name=\"identifier\"]; }"
        ),
        "FIELD_SAME_JSON_NAME",
        "source"
    ));
}
#[test]
fn package_impacts_follow_services_in_the_old_package_across_files() {
    let tmp = tempfile::tempdir().unwrap();
    let read = |package: &str, service: bool| {
        // The service is in a different file from the package change. The
        // unrelated package always defines a service.
        let main = tmp.path().join("api.proto");
        fs::write(
            &main,
            format!(
                r#"syntax="proto3"; package {package};
            import "service.proto"; import "other.proto"; message M {{}}"#
            ),
        )
        .unwrap();
        let body = if service { "service S {}" } else { "" };
        fs::write(
            tmp.path().join("service.proto"),
            format!(r#"syntax="proto3"; package old; {body}"#),
        )
        .unwrap();
        fs::write(
            tmp.path().join("other.proto"),
            r#"syntax="proto3"; package other; service T {}"#,
        )
        .unwrap();
        Document::read(&main, &[]).unwrap()
    };
    for has_service in [false, true] {
        let old = read("old", has_service);
        let new = read("new", true);
        let changes = protobuf::diff(&old, &new).unwrap();
        assert!(has_rule(&changes, "FILE_SAME_PACKAGE", "source"));
        assert_eq!(has_rule(&changes, "FILE_SAME_PACKAGE", "wire"), has_service);
        assert!(!has_rule(&changes, "MESSAGE_NO_DELETE", "wire"));
    }
}

#[test]
fn a_removed_service_package_has_wire_impact_even_without_a_matching_file() {
    let dir = tempfile::tempdir().unwrap();
    let read = |name: &str, package: &str| {
        let path = dir.path().join(name);
        fs::write(
            &path,
            format!(r#"syntax="proto3"; package {package}; service S {{}}"#),
        )
        .unwrap();
        Document::read(&path, &[]).unwrap()
    };
    let old = read("old.proto", "before");
    for path in ["old.proto", "new.proto"] {
        let changes = protobuf::diff(&old, &read(path, "after")).unwrap();
        assert!(has_rule(&changes, "TYPE_NO_DELETE", "wire"));
        assert!(has_rule(&changes, "TYPE_NO_DELETE", "source"));
        assert_eq!(
            has_rule(&changes, "FILE_SAME_PACKAGE", "wire"),
            path == "old.proto"
        );
    }
}

#[test]
fn package_changes_break_source() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("api.proto");
    fs::write(
        &p,
        "syntax=\"proto3\"; package old; option java_package=\"before\"; message M {}",
    )
    .unwrap();
    let a = Document::read(&p, &[]).unwrap();
    fs::write(
        &p,
        "syntax=\"proto3\"; package new; option java_package=\"after\"; message M {}",
    )
    .unwrap();
    let b = Document::read(&p, &[]).unwrap();
    let changes = protobuf::diff(&a, &b).unwrap();
    let new_contract = protobuf::adapt(&b);
    assert!(has_rule(&changes, "FILE_SAME_PACKAGE", "source"));
    assert!(
        !changes
            .iter()
            .any(|c| c.impacts.iter().any(|i| i == "wire"))
    );
    assert_eq!(
        changes
            .iter()
            .filter(|c| c.native_kind == "FILE_OPTIONS_CHANGED")
            .count(),
        1
    );
    for change in changes {
        assert!(
            protobuf::adapt(&a)
                .entities
                .iter()
                .any(|e| e.id == change.subject)
                || new_contract.entities.iter().any(|e| e.id == change.subject)
        );
    }
}

#[test]
fn file_options_deduplicate_within_file_but_not_across_files() {
    fn make_tree(root: &Path, version: &str) -> Document {
        let dir = root.join(version);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("main.proto"),
            "syntax=\"proto3\"; import \"a.proto\"; import \"b.proto\"; message Main {}",
        )
        .unwrap();
        let option = if version == "old" { "before" } else { "after" };
        fs::write(
            dir.join("a.proto"),
            format!("syntax=\"proto3\"; package a; option java_package=\"{option}\"; message A1 {{}} message A2 {{}}"),
        )
        .unwrap();
        fs::write(
            dir.join("b.proto"),
            format!("syntax=\"proto3\"; package b; option java_package=\"{option}\"; message B1 {{}} message B2 {{}}"),
        )
        .unwrap();
        Document::read(&dir.join("main.proto"), &[dir]).unwrap()
    }

    let root = tempfile::tempdir().unwrap();
    let old = make_tree(root.path(), "old");
    let new = make_tree(root.path(), "new");
    let source_changes = protobuf::diff(&old, &new).unwrap();
    assert_eq!(
        source_changes
            .iter()
            .filter(|c| c.native_kind == "FILE_OPTIONS_CHANGED")
            .count(),
        2
    );
    assert!(source_changes.iter().all(|c| {
        protobuf::adapt(&old)
            .entities
            .iter()
            .any(|e| e.id == c.subject)
            && protobuf::adapt(&new)
                .entities
                .iter()
                .any(|e| e.id == c.subject)
    }));

    let old_descriptor = Document::decode(&old.descriptor_bytes).unwrap();
    let new_descriptor = Document::decode(&new.descriptor_bytes).unwrap();
    assert_eq!(
        source_changes,
        protobuf::diff(&old_descriptor, &new_descriptor).unwrap()
    );
}

#[test]
fn file_options_are_compared_without_message_enum_or_service_symbols() {
    let root = tempfile::tempdir().unwrap();
    for kind in ["empty", "extension"] {
        let old_dir = root.path().join("old");
        let new_dir = root.path().join("new");
        fs::create_dir_all(&old_dir).unwrap();
        fs::create_dir_all(&new_dir).unwrap();
        let (filename, suffix) = if kind == "empty" {
            ("empty.proto", "")
        } else {
            (
                "extension.proto",
                "import \"google/protobuf/descriptor.proto\"; extend google.protobuf.FileOptions { optional string custom_file = 50001; }",
            )
        };
        for (dir, value) in [(&old_dir, "before"), (&new_dir, "after")] {
            fs::write(
                dir.join(filename),
                format!(
                    "syntax=\"proto2\"; package {kind}; option java_package=\"{value}\"; {suffix}"
                ),
            )
            .unwrap();
        }
        let old = Document::read(&old_dir.join(filename), &[]).unwrap();
        let new = Document::read(&new_dir.join(filename), &[]).unwrap();
        let changes = protobuf::diff(&old, &new).unwrap();
        assert_eq!(
            changes
                .iter()
                .filter(|c| c.native_kind == "FILE_OPTIONS_CHANGED")
                .count(),
            1,
            "{kind}"
        );
        for change in &changes {
            assert!(
                protobuf::adapt(&old)
                    .entities
                    .iter()
                    .any(|e| e.id == change.subject)
            );
            assert!(
                protobuf::adapt(&new)
                    .entities
                    .iter()
                    .any(|e| e.id == change.subject)
            );
        }
        assert_eq!(
            changes,
            protobuf::diff(
                &Document::decode(&old.descriptor_bytes).unwrap(),
                &Document::decode(&new.descriptor_bytes).unwrap()
            )
            .unwrap(),
            "{kind}"
        );
    }
}

fn proto2_pair(old: &str, new: &str) -> (Document, Document) {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("old.proto");
    let b = t.path().join("new.proto");
    fs::write(&a, old).unwrap();
    fs::write(&b, new).unwrap();
    (
        Document::read(&a, &[]).unwrap(),
        Document::read(&b, &[]).unwrap(),
    )
}

#[test]
fn required_field_removal_is_wire_break_even_when_reserved() {
    let (a, b) = proto2_pair(
        "syntax=\"proto2\"; message M { required int32 id=1; }",
        "syntax=\"proto2\"; message M { reserved 1; }",
    );
    for (old, new) in [
        (&a, &b),
        (
            &Document::decode(&a.descriptor_bytes).unwrap(),
            &Document::decode(&b.descriptor_bytes).unwrap(),
        ),
    ] {
        assert!(has_rule(
            &protobuf::diff(old, new).unwrap(),
            "FIELD_REQUIRED_NO_DELETE",
            "wire"
        ));
    }
}

#[test]
fn group_encoding_changes_are_wire_breaks() {
    let (a, b) = proto2_pair(
        "syntax=\"proto2\"; message M { optional group Item=1 { optional int32 x=2; } }",
        "syntax=\"proto2\"; message M { optional Item item=1; message Item { optional int32 x=2; } }",
    );
    for (old, new) in [
        (&a, &b),
        (
            &Document::decode(&a.descriptor_bytes).unwrap(),
            &Document::decode(&b.descriptor_bytes).unwrap(),
        ),
    ] {
        assert!(has_rule(
            &protobuf::diff(old, new).unwrap(),
            "FIELD_SAME_GROUP_ENCODING",
            "wire"
        ));
    }
}

#[test]
fn enum_reordering_updates_implicit_defaults_but_explicit_defaults_compare_by_value() {
    let prefix = "syntax=\"proto2\"; enum E { A=1; B=2; } message M { optional E e=1";
    let (old, new) = proto2_pair(
        &format!("{prefix}; }}"),
        "syntax=\"proto2\"; enum E { B=2; A=1; } message M { optional E e=1; }",
    );
    let changes = protobuf::diff(&old, &new).unwrap();
    assert!(changes.iter().any(|c| c.kind == ChangeKind::DefaultChanged));
    let (old, new) = proto2_pair(
        "syntax=\"proto2\"; enum E { A=1; B=2; } message M { optional E e=1 [default=A]; }",
        "syntax=\"proto2\"; enum E { B=2; A=1; } message M { optional E e=1 [default=A]; }",
    );
    assert!(
        !protobuf::diff(&old, &new)
            .unwrap()
            .iter()
            .any(|c| c.kind == ChangeKind::DefaultChanged)
    );
}

#[test]
fn non_finite_float_defaults_remain_typed_and_distinct() {
    let (old, new) = proto2_pair(
        "syntax=\"proto2\"; message M { optional double value=1 [default=nan]; }",
        "syntax=\"proto2\"; message M { optional double value=1 [default=inf]; }",
    );
    let field = |d: &Document| {
        protobuf::adapt(d)
            .entities
            .into_iter()
            .find(|e| e.name == "M.value")
            .unwrap()
    };
    assert_eq!(field(&old).attributes["default"]["kind"], "f64");
    assert_eq!(field(&old).attributes["default"]["value"], "NaN");
    assert_eq!(field(&new).attributes["default"]["value"], "Infinity");
    assert!(
        protobuf::diff(&old, &new)
            .unwrap()
            .iter()
            .any(|c| c.kind == ChangeKind::DefaultChanged)
    );
}
#[test]
fn pagination_inference_is_review_only() {
    let c = compare(
        "message In {} message Out {} service S {rpc List(In) returns (Out);}",
        "message In {int32 page_size=1; string page_token=2;} message Out {string next_page_token=1;} service S {rpc List(In) returns (Out);}",
    );
    assert!(
        c.iter()
            .any(|c| c.kind == ChangeKind::PaginationChanged && c.severity == Severity::Review)
    );
}
#[test]
fn deprecation_is_neutral_fact() {
    let c = compare(
        "message M {string id=1;}",
        "message M {string id=1 [deprecated=true];}",
    );
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].kind, ChangeKind::DeprecatedChanged);
}
#[test]
fn additions_are_nonbreaking() {
    let c = compare(
        "message M {} enum E {ZERO=0;}",
        "message M {string id=1;} message Added {} enum E {ZERO=0; ONE=1;}",
    );
    assert!(c.iter().all(|c| c.severity == Severity::NonBreaking));
}
#[test]
fn reserved_field_number_reuse_is_wire_break() {
    assert!(has_rule(
        &compare("message M {reserved 1;}", "message M {string id=1;}"),
        "RESERVED_IDENTITY_REUSED",
        "wire"
    ));
}
#[test]
fn reserved_enum_number_reuse_is_wire_break() {
    assert!(has_rule(
        &compare("enum E {reserved 1; ZERO=0;}", "enum E {ZERO=0; ONE=1;}"),
        "RESERVED_IDENTITY_REUSED",
        "wire"
    ));
}
#[test]
fn enum_alias_addition_is_not_wire_reuse() {
    let c = compare(
        "enum E {ZERO=0; ONE=1;}",
        "enum E {option allow_alias=true; ZERO=0; ONE=1; ALSO_ONE=1;}",
    );
    assert!(c.iter().all(|c| c.severity != Severity::Breaking));
}
#[test]
fn order_and_comments_do_not_change_ids_or_diffs() {
    let a =
        source("message M {string a=1; int32 b=2;} message N {} service S {rpc R(M) returns (N);}");
    let reordered =
        source("service S {rpc R(M) returns (N);} message N {} message M {int32 b=2; string a=1;}");
    let b = source(
        "\n// description\nservice S {rpc R(M) returns (N);} message N {} message M {int32 b=2; string a=1;}",
    );
    assert_eq!(protobuf::adapt(&a), protobuf::adapt(&reordered));
    let surface_a = protobuf::adapt(&a);
    let surface_b = protobuf::adapt(&b);
    assert_eq!(
        surface_a.entities.iter().map(|e| &e.id).collect::<Vec<_>>(),
        surface_b.entities.iter().map(|e| &e.id).collect::<Vec<_>>()
    );
    assert_eq!(
        surface_a
            .entities
            .iter()
            .find(|e| e.name == "demo.S")
            .unwrap()
            .attributes["description"],
        Value::Null
    );
    assert_eq!(
        surface_b
            .entities
            .iter()
            .find(|e| e.name == "demo.S")
            .unwrap()
            .attributes["description"],
        json!("description")
    );
    assert!(protobuf::diff(&a, &b).unwrap().is_empty());
    let c =
        source("message N {} message M {int32 b=2; bool a=1;} service S {rpc R(M) returns (N);}");
    let d =
        source("service S {rpc R(M) returns (N);} message M {bool a=1; int32 b=2;} message N {}");
    assert_eq!(
        protobuf::diff(&a, &c).unwrap(),
        protobuf::diff(&b, &d).unwrap()
    );
}
#[test]
fn proto2_and_nested_types_preserve_native_facts() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("api.proto");
    fs::write(&p,"syntax=\"proto2\"; package demo; message M {message Nested {required int32 id=1;} optional Nested nested=1;}").unwrap();
    let a = Document::read(&p, &[]).unwrap();
    let surface = protobuf::adapt(&a);
    assert!(surface.entities.iter().any(|e| e.name == "demo.M.Nested"));
    assert!(
        surface
            .entities
            .iter()
            .any(|e| e.name == "demo.M.Nested.id" && e.attributes["cardinality"] == "required")
    );
}
#[test]
fn unknown_options_and_original_bytes_are_retained() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("api.proto");
    fs::write(&p,"syntax=\"proto2\"; package demo; import \"google/protobuf/descriptor.proto\"; extend google.protobuf.FieldOptions {optional string meaning=50001;} message M {optional string id=1 [(meaning)=\"identifier\"];} ").unwrap();
    let a = Document::read(&p, &[]).unwrap();
    assert!(protobuf::adapt(&a).entities.iter().any(
        |e| e.name == "demo.M.id" && e.attributes["options"].to_string().contains("identifier")
    ));
    assert_eq!(
        a.descriptor_bytes,
        Document::decode(&a.descriptor_bytes)
            .unwrap()
            .descriptor_bytes
    );
}
#[test]
fn unsupported_editions_and_unknown_syntax_return_errors_without_source_info() {
    use prost::Message;
    for syntax in ["editions", "not-a-syntax", ""] {
        for source_code_info in [None, Some(prost_types::SourceCodeInfo::default())] {
            let set = prost_types::FileDescriptorSet {
                file: vec![prost_types::FileDescriptorProto {
                    name: Some("api.proto".into()),
                    syntax: Some(syntax.into()),
                    source_code_info,
                    ..Default::default()
                }],
            };
            let error = Document::decode(&set.encode_to_vec()).unwrap_err();
            assert!(error.to_string().contains("Unsupported protobuf syntax"));
        }
    }
}
#[test]
fn maximum_enum_reserved_number_does_not_overflow() {
    let a = source("enum E {reserved 2147483647; ZERO=0;}");
    let b = source("enum E {ZERO=0; MAX=2147483647;}");
    assert!(has_rule(
        &protobuf::diff(&a, &b).unwrap(),
        "RESERVED_IDENTITY_REUSED",
        "wire"
    ));
}
#[test]
fn enum_alias_reorder_is_stable_and_removal_breaks_source_only() {
    let a = source("enum E {option allow_alias=true; ZERO=0; ONE=1; ALSO_ONE=1;}");
    let b = source("enum E {option allow_alias=true; ZERO=0; ALSO_ONE=1; ONE=1;}");
    assert_eq!(protobuf::adapt(&a), protobuf::adapt(&b));
    let c = source("enum E {ZERO=0; ONE=1;}");
    let changes = protobuf::diff(&a, &c).unwrap();
    assert!(has_rule(&changes, "ENUM_VALUE_NO_DELETE", "source"));
    assert!(
        !changes
            .iter()
            .any(|c| c.impacts.iter().any(|i| i == "wire"))
    );
}
#[test]
fn recursive_messages_maps_options_and_imports_match_descriptors() {
    let a = source(
        "message M {map<string,M> children=1; M next=2;} enum E {ZERO=0;} service S {rpc R(M) returns(M);}",
    );
    let b = Document::decode(&a.descriptor_bytes).unwrap();
    assert_eq!(protobuf::adapt(&a), protobuf::adapt(&b));
    assert!(protobuf::diff(&a, &b).unwrap().is_empty());
    let c = protobuf::adapt(&a);
    assert!(c.entities.iter().any(|e| e.name == "demo.M.ChildrenEntry"));
}
#[test]
fn extension_fields_have_numbered_native_identity() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("api.proto");
    fs::write(&p,"syntax=\"proto2\";package demo; message M {extensions 100 to max;} extend M {optional string metadata=100;}").unwrap();
    let d = Document::read(&p, &[]).unwrap();
    let c = protobuf::adapt(&d);
    let e = c
        .entities
        .iter()
        .find(|e| e.name == "demo.metadata")
        .unwrap();
    assert_eq!(e.attributes["extension"], true);
    assert!(matches!(
        e.native,
        vimanam::contract::NativeLocation::Protobuf {
            number: Some(100),
            ..
        }
    ));
    assert_eq!(
        c,
        protobuf::adapt(&Document::decode(&d.descriptor_bytes).unwrap())
    );
}
#[test]
fn malformed_descriptor_fields_and_duplicate_symbols_return_errors() {
    use prost::Message;
    let file = prost_types::FileDescriptorProto {
        name: Some("api.proto".into()),
        syntax: Some("proto3".into()),
        message_type: vec![prost_types::DescriptorProto {
            name: Some("M".into()),
            field: vec![prost_types::FieldDescriptorProto {
                name: Some("id".into()),
                number: Some(-1),
                r#type: Some(prost_types::field_descriptor_proto::Type::String as i32),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(
        Document::decode(&prost_types::FileDescriptorSet { file: vec![file] }.encode_to_vec())
            .is_err()
    );
    let file = prost_types::FileDescriptorProto {
        name: Some("api.proto".into()),
        syntax: Some("proto3".into()),
        message_type: vec![
            prost_types::DescriptorProto {
                name: Some("M".into()),
                ..Default::default()
            },
            prost_types::DescriptorProto {
                name: Some("M".into()),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    assert!(
        Document::decode(&prost_types::FileDescriptorSet { file: vec![file] }.encode_to_vec())
            .is_err()
    );
}
#[test]
fn source_comments_appear_in_surface_and_documentation_without_affecting_ids_or_diff() {
    let commented = source(
        r#"
// Manages widget records.
service WidgetService {
  // Fetch a single widget by ID.
  // Returns NOT_FOUND when absent.
  rpc GetWidget(GetWidgetRequest) returns (Widget);
}

// Request payload for GetWidget.
message GetWidgetRequest {
  // Unique widget identifier.
  string id = 1;
  // Optional filter tags.
  repeated string tags = 2;
}

// Lifecycle status of a widget.
enum Status {
  STATUS_UNSPECIFIED = 0; // Default unset status.
  // Active and serving traffic.
  STATUS_ACTIVE = 1;
}

// A stored widget.
message Widget {
  Status status = 1;
}
"#,
    );
    let plain = source(
        r#"
service WidgetService {
  rpc GetWidget(GetWidgetRequest) returns (Widget);
}
message GetWidgetRequest {
  string id = 1;
  repeated string tags = 2;
}
enum Status {
  STATUS_UNSPECIFIED = 0;
  STATUS_ACTIVE = 1;
}
message Widget {
  Status status = 1;
}
"#,
    );

    // Comments never change neutral entity IDs or diff facts.
    let commented_surface = protobuf::adapt(&commented);
    let plain_surface = protobuf::adapt(&plain);
    assert_eq!(
        commented_surface
            .entities
            .iter()
            .map(|e| &e.id)
            .collect::<Vec<_>>(),
        plain_surface
            .entities
            .iter()
            .map(|e| &e.id)
            .collect::<Vec<_>>()
    );
    assert!(protobuf::diff(&commented, &plain).unwrap().is_empty());
    assert!(
        plain_surface
            .entities
            .iter()
            .all(|e| e.attributes["description"].is_null())
    );
    let desc_of = |name: &str| -> Value {
        commented_surface
            .entities
            .iter()
            .find(|e| e.name == name)
            .unwrap_or_else(|| panic!("missing entity {name}"))
            .attributes["description"]
            .clone()
    };
    assert_eq!(
        desc_of("demo.WidgetService"),
        json!("Manages widget records.")
    );
    assert_eq!(
        desc_of("demo.WidgetService.GetWidget"),
        json!("Fetch a single widget by ID.\nReturns NOT_FOUND when absent.")
    );
    assert_eq!(
        desc_of("demo.GetWidgetRequest"),
        json!("Request payload for GetWidget.")
    );
    assert_eq!(
        desc_of("demo.GetWidgetRequest.id"),
        json!("Unique widget identifier.")
    );
    assert_eq!(
        desc_of("demo.Status"),
        json!("Lifecycle status of a widget.")
    );
    assert_eq!(
        desc_of("demo.STATUS_UNSPECIFIED"),
        json!("Default unset status.")
    );
    assert_eq!(
        desc_of("demo.STATUS_ACTIVE"),
        json!("Active and serving traffic.")
    );
    assert_eq!(desc_of("demo.Widget.status"), Value::Null);

    let api_doc = protobuf::documentation(&commented);
    let service = api_doc
        .services
        .iter()
        .find(|s| s.name == "demo.WidgetService")
        .unwrap();
    assert!(
        service
            .description
            .as_deref()
            .unwrap()
            .contains("Manages widget records.")
    );
    let rpc = api_doc
        .endpoints
        .iter()
        .find(|e| e.path == "demo.WidgetService.GetWidget")
        .unwrap();
    let rpc_desc = rpc.description.as_deref().unwrap();
    assert!(rpc_desc.contains("Fetch a single widget by ID.\nReturns NOT_FOUND when absent."));
    assert!(rpc_desc.contains("unary; input `demo.GetWidgetRequest`"));

    let req = api_doc.schemas.get("demo.GetWidgetRequest").unwrap();
    assert!(
        req.description
            .as_deref()
            .unwrap()
            .contains("Request payload for GetWidget.")
    );
    let props = req.properties.as_ref().unwrap();
    let id_desc = props.get("id").unwrap().description.as_deref().unwrap();
    assert!(id_desc.contains("Unique widget identifier."));
    assert!(id_desc.contains("Field #1"));
    let tags_desc = props.get("tags").unwrap().description.as_deref().unwrap();
    assert!(tags_desc.contains("Optional filter tags."));
    assert!(tags_desc.contains("Field #2"));

    let status = api_doc.schemas.get("demo.Status").unwrap();
    let status_desc = status.description.as_deref().unwrap();
    assert!(status_desc.contains("Lifecycle status of a widget."));
    assert!(status_desc.contains("`STATUS_UNSPECIFIED` = 0 (Default unset status.)"));
    assert!(status_desc.contains("`STATUS_ACTIVE` = 1 (Active and serving traffic.)"));

    // Descriptors without source_code_info fall back cleanly to default notes.
    let plain_doc = protobuf::documentation(&plain);
    assert_eq!(
        plain_doc
            .schemas
            .get("demo.Widget")
            .unwrap()
            .description
            .as_deref(),
        Some("Protocol Buffers message")
    );
}

#[test]
fn v2_surface_descriptions_cover_all_protobuf_entities_and_degrade_without_source_info() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("documented.proto");
    fs::write(
        &path,
        r#"// License header attached directly to syntax must never leak onto file/package entities.
syntax = "proto3";
// Package comment must never leak onto package entity.
package demo.v1;

import "google/protobuf/descriptor.proto";

// Detached comment separated by a blank line must be excluded.

// Custom field tag extension.
extend google.protobuf.FieldOptions {
  // Extension field doc.
  optional string field_tag = 50055;
}

// Item payload.
message Item {
  // Leading field doc.
  string id = 1; // Trailing field doc.
  // Map of arbitrary labels.
  map<string, string> labels = 2;
  // Explicit proto3 optional field.
  optional string nickname = 3;
  // Exclusive target selector.
  oneof target {
    // Target URI.
    string uri = 4;
  }
}
"#,
    )
    .unwrap();
    let doc = Document::read(&path, &[]).unwrap();
    let surface = protobuf::adapt(&doc);
    let attr_desc = |name: &str| -> Value {
        surface
            .entities
            .iter()
            .find(|e| e.name == name)
            .unwrap_or_else(|| panic!("missing {name}"))
            .attributes["description"]
            .clone()
    };
    assert_eq!(attr_desc("documented.proto"), Value::Null);
    assert_eq!(attr_desc("demo.v1"), Value::Null);
    assert_eq!(attr_desc("demo.v1.Item"), json!("Item payload."));
    assert_eq!(
        attr_desc("demo.v1.Item.id"),
        json!("Leading field doc.\n\nTrailing field doc.")
    );
    assert_eq!(
        attr_desc("demo.v1.Item.labels"),
        json!("Map of arbitrary labels.")
    );
    assert_eq!(attr_desc("demo.v1.Item.LabelsEntry"), Value::Null);
    assert_eq!(
        attr_desc("demo.v1.Item.nickname"),
        json!("Explicit proto3 optional field.")
    );
    assert_eq!(
        attr_desc("demo.v1.Item.target"),
        json!("Exclusive target selector.")
    );
    assert_eq!(attr_desc("demo.v1.Item.uri"), json!("Target URI."));
    assert_eq!(
        attr_desc("demo.v1.field_tag"),
        json!("Extension field doc.")
    );

    // Binary FileDescriptorSet built without `--include_source_info` (`health-v1.20.0.pb`)
    // yields `null` descriptions and zero diff against the commented `.proto` source.
    let health_proto = Document::read(&fixture("health-v1.20.0.proto"), &[]).unwrap();
    let health_pb = Document::read(&fixture("health-v1.20.0.pb"), &[]).unwrap();
    let proto_surface = protobuf::adapt(&health_proto);
    let pb_surface = protobuf::adapt(&health_pb);
    assert!(
        pb_surface
            .entities
            .iter()
            .all(|e| e.attributes["description"].is_null())
    );
    assert!(
        proto_surface
            .entities
            .iter()
            .find(|e| e.name == "grpc.health.v1.Health.Watch")
            .unwrap()
            .attributes["description"]
            .as_str()
            .unwrap()
            .contains("Performs a watch for the serving status")
    );
    assert_eq!(
        proto_surface
            .entities
            .iter()
            .find(|e| e.name == "grpc.health.v1.HealthCheckResponse.SERVICE_UNKNOWN")
            .unwrap()
            .attributes["description"],
        json!("Used only by the Watch method.")
    );
    assert!(
        protobuf::diff(&health_proto, &health_pb)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn ref_field_comments_and_numbers_render_in_linked_and_inline_markdown() {
    let doc = source(
        r#"
// Manages widget records.
service WidgetService {
  // Fetch a widget.
  rpc GetWidget(Widget) returns (Widget);
}

// Owner metadata.
message Owner {
  // Owner display name.
  string name = 1;
}

// Lifecycle status of a widget.
enum Status {
  STATUS_UNSPECIFIED = 0; // Default unset status.
  // Active and serving traffic.
  STATUS_ACTIVE = 1;
}

// A stored widget.
message Widget {
  // Primary owner metadata.
  Owner owner = 1;
  // Current lifecycle state.
  Status status = 2;
  // Arbitrary key-value labels.
  map<string, string> labels = 3;
}
"#,
    );
    let api_doc = protobuf::documentation(&doc);

    for inline in [false, true] {
        let mut config = vimanam::DocConfig::unfiltered();
        config.inline_schemas = inline;
        let mut out = Vec::new();
        vimanam::markdown::generate_markdown(&mut out, &api_doc, &config).unwrap();
        let md = String::from_utf8(out).unwrap();

        assert!(
            md.contains("Primary owner metadata.") && md.contains("Field #1; JSON name `owner`"),
            "missing singular message field docs (inline={inline}):\n{md}"
        );
        assert!(
            md.contains("Current lifecycle state.") && md.contains("Field #2; JSON name `status`"),
            "missing singular enum field docs (inline={inline}):\n{md}"
        );
        assert!(
            md.contains("Arbitrary key-value labels.")
                && md.contains("Field #3; JSON name `labels`"),
            "missing map field docs (inline={inline}):\n{md}"
        );
        assert!(
            md.contains("Active and serving traffic."),
            "missing enum value comment (inline={inline}):\n{md}"
        );
        assert!(
            md.contains("Owner display name."),
            "missing nested message field comment (inline={inline}):\n{md}"
        );
    }
}

#[cfg(unix)]
#[test]
fn symlinked_proto_under_include_root_preserves_virtual_path_and_shadow_checks() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let shared = temp.path().join("shared");
    let proto = temp.path().join("proto");
    fs::create_dir_all(&shared).unwrap();
    fs::create_dir_all(proto.join("v1")).unwrap();

    // 1. Direct symlink under -I: proto/api.proto -> ../shared/api.proto
    fs::write(
        shared.join("api.proto"),
        "syntax = \"proto3\"; package demo; message Ping { string id = 1; }\n",
    )
    .unwrap();
    symlink(shared.join("api.proto"), proto.join("api.proto")).unwrap();

    let direct = Document::read(&proto.join("api.proto"), std::slice::from_ref(&proto)).unwrap();
    assert!(
        direct.pool.files().any(|f| f.name() == "api.proto"),
        "expected virtual name api.proto, got {:?}",
        direct
            .pool
            .files()
            .map(|f| f.name().to_owned())
            .collect::<Vec<_>>()
    );

    // 2. Subdirectory symlink under -I importing a sibling symlinked dependency.
    let store = temp.path().join("store");
    fs::create_dir_all(&store).unwrap();
    fs::write(
        store.join("dep.proto"),
        "syntax = \"proto3\"; package demo.v1; message Dep { int32 count = 1; }\n",
    )
    .unwrap();
    fs::write(
        store.join("service.proto"),
        "syntax = \"proto3\"; package demo.v1; import \"v1/dep.proto\"; message Resp { Dep dep = 1; }\n",
    )
    .unwrap();
    symlink(store.join("dep.proto"), proto.join("v1/dep.proto")).unwrap();
    symlink(store.join("service.proto"), proto.join("v1/service.proto")).unwrap();

    let nested = Document::read(
        &proto.join("v1/service.proto"),
        std::slice::from_ref(&proto),
    )
    .unwrap();
    let names: Vec<String> = nested.pool.files().map(|f| f.name().to_owned()).collect();
    assert!(
        names.iter().any(|n| n == "v1/service.proto"),
        "got {names:?}"
    );
    assert!(names.iter().any(|n| n == "v1/dep.proto"), "got {names:?}");

    // Canonicalized -I root with uncanonicalized path through a symlinked subdir also works.
    let real_v2 = temp.path().join("real_v2");
    fs::create_dir_all(&real_v2).unwrap();
    symlink(store.join("dep.proto"), real_v2.join("dep.proto")).unwrap();
    fs::write(
        store.join("v2_service.proto"),
        "syntax = \"proto3\"; package demo.v2; import \"v2/dep.proto\"; message Resp { demo.v1.Dep dep = 1; }\n",
    )
    .unwrap();
    symlink(
        store.join("v2_service.proto"),
        real_v2.join("v2_service.proto"),
    )
    .unwrap();
    symlink(&real_v2, proto.join("v2")).unwrap();

    let canon_proto = proto.canonicalize().unwrap();
    let symlinked_dir_doc =
        Document::read(&proto.join("v2/v2_service.proto"), &[canon_proto]).unwrap();
    let v2_names: Vec<String> = symlinked_dir_doc
        .pool
        .files()
        .map(|f| f.name().to_owned())
        .collect();
    assert!(
        v2_names.iter().any(|n| n == "v2/v2_service.proto"),
        "got {v2_names:?}"
    );
    assert!(
        v2_names.iter().any(|n| n == "v2/dep.proto"),
        "got {v2_names:?}"
    );

    // 3. Real shadow with a symlinked entry in a later -I root still fails.
    let v1 = temp.path().join("shadow_v1");
    let v2 = temp.path().join("shadow_v2");
    let other = temp.path().join("other");
    fs::create_dir_all(&v1).unwrap();
    fs::create_dir_all(&v2).unwrap();
    fs::create_dir_all(&other).unwrap();
    fs::write(
        v1.join("api.proto"),
        "syntax = \"proto3\"; package demo; message M { string a = 1; }\n",
    )
    .unwrap();
    fs::write(
        other.join("api.proto"),
        "syntax = \"proto3\"; package demo; message M { string b = 1; }\n",
    )
    .unwrap();
    symlink(other.join("api.proto"), v2.join("api.proto")).unwrap();

    let err = Document::read(&v2.join("api.proto"), &[v1.clone(), v2.clone()])
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("shadowed"),
        "expected shadow error, got: {err}"
    );

    // Reversing -I order so v2 precedes v1 resolves cleanly.
    let ok = Document::read(&v2.join("api.proto"), &[v2, v1]).unwrap();
    assert!(ok.pool.files().any(|f| f.name() == "api.proto"));
}

fn custom_options_source(field_option: &str, option_type: &str) -> Document {
    let temp = tempfile::tempdir().unwrap();
    let text = fs::read_to_string(fixture("custom-options.proto"))
        .unwrap()
        .replace(
            "string label = 50001",
            &format!("{option_type} label = 50001"),
        )
        .replace(
            "(label) = \"identifier\"",
            &format!("(label) = {field_option}"),
        );
    let path = temp.path().join("custom-options.proto");
    fs::write(&path, text).unwrap();
    Document::read(&path, &[]).unwrap()
}
#[test]
fn bundled_descriptor_drift_produces_no_changes_in_mixed_inputs() {
    // The `.pb` embeds protoc 36.2's descriptor.proto (Editions FeatureSet and
    // newer option fields); protox compiles its own bundled copy (#155).
    let descriptor = Document::read(&fixture("custom-options.pb"), &[]).unwrap();
    let source = Document::read(&fixture("custom-options.proto"), &[]).unwrap();
    let names = |d: &Document| {
        protobuf::adapt(d)
            .entities
            .into_iter()
            .map(|e| e.name)
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_ne!(
        names(&descriptor),
        names(&source),
        "fixture must carry descriptor.proto version skew"
    );
    assert_eq!(protobuf::diff(&descriptor, &source).unwrap(), vec![]);
    assert_eq!(protobuf::diff(&source, &descriptor).unwrap(), vec![]);
}
#[test]
fn custom_option_changes_survive_bundled_descriptor_filtering() {
    let descriptor = Document::read(&fixture("custom-options.pb"), &[]).unwrap();
    let applied = protobuf::diff(&descriptor, &custom_options_source("\"id\"", "string")).unwrap();
    assert_eq!(applied.len(), 1, "{applied:#?}");
    assert_eq!(applied[0].kind, ChangeKind::ConstraintChanged);
    assert!(matches!(&applied[0].native,
        vimanam::contract::NativeLocation::Protobuf { full_name, .. } if full_name == "demo.v1.Item.id"));
    assert_eq!(applied[0].details["pointer"], "/options/[demo.v1.label]");

    let retyped = protobuf::diff(&descriptor, &custom_options_source("7", "int32")).unwrap();
    assert!(retyped.iter().any(|c| c.native_kind == "FIELD_SAME_TYPE"
        && matches!(&c.native,
            vimanam::contract::NativeLocation::Protobuf { full_name, .. } if full_name == "demo.v1.label")));
    assert!(retyped.iter().all(|c| !matches!(&c.native,
        vimanam::contract::NativeLocation::Protobuf { full_name, .. } if full_name.starts_with("google.protobuf."))));
}
#[test]
fn bundled_only_inputs_keep_findings() {
    use prost::Message;
    // With no user files on either side the bundled files are the contract
    // being compared, so their changes are reported.
    let pool = |names: &[&str]| {
        let descriptor = Document::read(&fixture("custom-options.pb"), &[]).unwrap();
        let mut set =
            prost_types::FileDescriptorSet::decode(descriptor.descriptor_bytes.as_slice()).unwrap();
        set.file.retain(|f| names.contains(&f.name()));
        Document::decode(&set.encode_to_vec()).unwrap()
    };
    let old = pool(&[
        "google/protobuf/timestamp.proto",
        "google/protobuf/descriptor.proto",
    ]);
    let new = pool(&["google/protobuf/descriptor.proto"]);
    let changes = protobuf::diff(&old, &new).unwrap();
    assert!(changes.iter().any(|c| c.native_kind == "MESSAGE_NO_DELETE"));
}
fn custom_options_text(edit: impl Fn(String) -> String) -> Document {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("custom-options.proto");
    fs::write(
        &path,
        edit(fs::read_to_string(fixture("custom-options.proto")).unwrap()),
    )
    .unwrap();
    Document::read(&path, &[]).unwrap()
}
/// Set `go_package` on one file of the fixture descriptor set. Edits go through
/// `DynamicMessage` so custom options and `retention` (unknown to prost-types)
/// survive re-encoding.
fn descriptor_with_go_package(file: &str, go_package: &str) -> Document {
    use prost::Message;
    use prost_reflect::{DynamicMessage, Value as V};
    let bytes = fs::read(fixture("custom-options.pb")).unwrap();
    let pool = Document::decode(&bytes).unwrap().pool;
    let set_desc = pool
        .get_message_by_name("google.protobuf.FileDescriptorSet")
        .unwrap();
    let mut set = DynamicMessage::decode(set_desc, bytes.as_slice()).unwrap();
    let V::List(files) = set.get_field_by_name_mut("file").unwrap() else {
        panic!()
    };
    let target = files
        .iter_mut()
        .filter_map(V::as_message_mut)
        .find(|f| f.get_field_by_name("name").unwrap().as_str() == Some(file))
        .unwrap();
    let V::Message(options) = target.get_field_by_name_mut("options").unwrap() else {
        panic!()
    };
    options.set_field_by_name("go_package", V::String(go_package.into()));
    Document::decode(&set.encode_to_vec()).unwrap()
}
fn full_name(c: &Change) -> &str {
    match &c.native {
        vimanam::contract::NativeLocation::Protobuf { full_name, .. } => full_name,
        _ => panic!(),
    }
}
#[test]
fn source_retention_options_are_compared_as_descriptors_carry_them() {
    let descriptor = Document::read(&fixture("custom-options.pb"), &[]).unwrap();
    let source = Document::read(&fixture("custom-options.proto"), &[]).unwrap();
    let applied = |d: &Document| {
        let field = d
            .pool
            .get_message_by_name("demo.v1.Item")
            .unwrap()
            .get_field_by_name("id")
            .unwrap();
        let ext = d.pool.get_extension_by_name("demo.v1.source_note").unwrap();
        field.options().has_extension(&ext)
    };
    // protoc strips source-retention options from descriptors; protox keeps them.
    assert!(applied(&source));
    assert!(!applied(&descriptor));
    assert_eq!(protobuf::diff(&descriptor, &source).unwrap(), vec![]);

    let note_changed = custom_options_text(|s| s.replace("kept in source only", "changed"));
    assert_eq!(protobuf::diff(&descriptor, &note_changed).unwrap(), vec![]);
    assert_eq!(protobuf::diff(&source, &note_changed).unwrap(), vec![]);

    let label_changed = custom_options_text(|s| s.replace("\"identifier\"", "\"renamed\""));
    for old in [&descriptor, &source] {
        let changes = protobuf::diff(old, &label_changed).unwrap();
        assert_eq!(changes.len(), 1, "{changes:#?}");
        assert_eq!(full_name(&changes[0]), "demo.v1.Item.id");
        assert_eq!(changes[0].details["pointer"], "/options/[demo.v1.label]");
    }
}
#[test]
fn bundled_file_options_are_filtered_but_user_file_options_are_not() {
    let original = Document::read(&fixture("custom-options.pb"), &[]).unwrap();
    let bundled =
        descriptor_with_go_package("google/protobuf/timestamp.proto", "example.com/drift");
    assert_eq!(protobuf::diff(&original, &bundled).unwrap(), vec![]);
    let user = descriptor_with_go_package("custom-options.proto", "example.com/demo");
    let changes = protobuf::diff(&original, &user).unwrap();
    assert_eq!(changes.len(), 1, "{changes:#?}");
    assert_eq!(full_name(&changes[0]), "custom-options.proto");
    assert_eq!(changes[0].native_kind, "FILE_OPTIONS_CHANGED");
}
#[test]
fn bundled_subjects_on_one_side_are_filtered_while_user_changes_remain() {
    let descriptor = Document::read(&fixture("custom-options.pb"), &[]).unwrap();
    // Dropping both imports removes every google.protobuf message, enum and
    // the package itself from the new side.
    let dropped = custom_options_text(|s| {
        let start = s
            .find("import \"google/protobuf/descriptor.proto\"")
            .unwrap();
        let end = s.find("message Item").unwrap();
        format!("{}{}", &s[..start], &s[end..])
            .replace(
                " [(label) = \"identifier\", (source_note) = \"kept in source only\"]",
                "",
            )
            .replace("google.protobuf.Timestamp created_at", "string created_at")
    });
    assert!(
        dropped
            .pool
            .get_message_by_name("google.protobuf.Timestamp")
            .is_none()
    );
    let changes = protobuf::diff(&descriptor, &dropped).unwrap();
    assert!(
        changes
            .iter()
            .all(|c| !full_name(c).starts_with("google.protobuf")),
        "{changes:#?}"
    );
    assert!(
        changes.iter().any(
            |c| full_name(c) == "demo.v1.Item.created_at" && c.native_kind == "FIELD_SAME_TYPE"
        )
    );
    assert!(changes.iter().any(|c| full_name(c) == "demo.v1.label"));
    assert!(changes.iter().any(|c| full_name(c) == "demo.v1.Item.id"));
}
fn nested_option_source(top_src: &str, kid_src: &str, kid_rt: &str, map_src: &str) -> Document {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("nested.proto");
    fs::write(
        &path,
        format!(
            r#"syntax = "proto2"; package demo;
import "google/protobuf/descriptor.proto";
message Opt {{
  optional string src = 1 [retention = RETENTION_SOURCE];
  optional string rt = 2;
  repeated Opt kids = 3;
  map<string, Opt> by_name = 4;
}}
extend google.protobuf.FieldOptions {{ optional Opt opt = 50010; }}
message M {{
  optional string f = 1 [(opt) = {{
    src: "{top_src}" rt: "top"
    kids {{ src: "{kid_src}" rt: "{kid_rt}" }}
    by_name {{ key: "k" value {{ src: "{map_src}" rt: "mapped" }} }}
  }}];
}}"#
        ),
    )
    .unwrap();
    Document::read(&path, &[]).unwrap()
}
#[test]
fn nested_source_retention_option_values_are_stripped_recursively() {
    let base = nested_option_source("a", "b", "kid", "c");
    for changed in [
        nested_option_source("A", "b", "kid", "c"),
        nested_option_source("a", "B", "kid", "c"),
        nested_option_source("a", "b", "kid", "C"),
    ] {
        assert_eq!(protobuf::diff(&base, &changed).unwrap(), vec![]);
    }
    let changes = protobuf::diff(&base, &nested_option_source("a", "b", "other", "c")).unwrap();
    assert_eq!(changes.len(), 1, "{changes:#?}");
    assert_eq!(full_name(&changes[0]), "demo.M.f");
    assert_eq!(
        changes[0].details["pointer"],
        "/options/[demo.opt]/kids/0/rt"
    );
}

#[test]
fn openapiv2_value_message_literal_custom_options_compile_across_all_option_targets() {
    let temp = tempfile::tempdir().unwrap();
    let opts_dir = temp.path().join("protoc-gen-openapiv2/options");
    fs::create_dir_all(&opts_dir).unwrap();
    fs::write(
        opts_dir.join("annotations.proto"),
        r#"syntax = "proto3";
package grpc.gateway.protoc_gen_openapiv2.options;

import "google/protobuf/descriptor.proto";
import "google/protobuf/struct.proto";

message Swagger {
  map<string, google.protobuf.Value> extensions = 1;
}
message Tag {
  string description = 2;
  map<string, google.protobuf.Value> extensions = 4;
}
message Operation {
  repeated string tags = 1;
  map<string, google.protobuf.Value> extensions = 48;
}
message JSONSchema {
  map<string, google.protobuf.Value> extensions = 48;
}
message Schema {
  JSONSchema json_schema = 1;
}
message EnumSchema {
  map<string, google.protobuf.Value> extensions = 1;
}

extend google.protobuf.FileOptions { Swagger openapiv2_swagger = 1042; }
extend google.protobuf.ServiceOptions { Tag openapiv2_tag = 1042; }
extend google.protobuf.MethodOptions { Operation openapiv2_operation = 1042; }
extend google.protobuf.MessageOptions { Schema openapiv2_schema = 1042; }
extend google.protobuf.FieldOptions { JSONSchema openapiv2_field = 1042; }
extend google.protobuf.EnumOptions { EnumSchema openapiv2_enum = 1042; }
"#,
    )
    .unwrap();

    let api_path = temp.path().join("example.proto");
    fs::write(
        &api_path,
        r#"syntax = "proto3";
package example.v1;

import "protoc-gen-openapiv2/options/annotations.proto";

option (grpc.gateway.protoc_gen_openapiv2.options.openapiv2_swagger) = {
  extensions [
    { key: "x-file-ext"; value { string_value: "keep [ { literal } ]" } }
  ]
};

// ExampleService leading comment kept intact.
service ExampleService {
  option (grpc.gateway.protoc_gen_openapiv2.options.openapiv2_tag) = {
    // Comment inside custom option with [ { brackets } ]
    extensions: {
      key: "x-internal";
      value {bool_value: false}
    }
    extensions [
      { key: "x-null"; value: { null_value: NULL_VALUE } },
      { key: "x-num"; value < number_value: 42.5 > },
      {
        key: "x-nested"
        value {
          struct_value {
            fields {
              key: "items"
              value {
                list_value {
                  values [
                    { bool_value: true },
                    { string_value: "ok" }
                  ]
                }
              }
            }
          }
        }
      }
    ]
  };

  // Check RPC doc comment.
  rpc Check(CheckRequest) returns (CheckResponse) {
    option (grpc.gateway.protoc_gen_openapiv2.options.openapiv2_operation) = {
      extensions: {
        key: "x-internal";
        value: { bool_value: true }
      }
    };
  }
}

message CheckRequest {
  option (grpc.gateway.protoc_gen_openapiv2.options.openapiv2_schema) = {
    json_schema: {
      extensions [ { key: "x-schema"; value { bool_value: false } } ]
    }
  };
  string id = 1 [(grpc.gateway.protoc_gen_openapiv2.options.openapiv2_field) = {
    extensions: { key: "x-field"; value { string_value: "v1" } }
  }];
}

enum CheckMode {
  option (grpc.gateway.protoc_gen_openapiv2.options.openapiv2_enum) = {
    extensions [ { key: "x-enum"; value { number_value: 7 } } ]
  };
  CHECK_MODE_UNSPECIFIED = 0;
}

message CheckResponse {}
"#,
    )
    .unwrap();

    let doc = Document::read(&api_path, &[temp.path().to_path_buf()]).unwrap();
    let surface = protobuf::adapt(&doc);
    let svc = surface
        .entities
        .iter()
        .find(|e| e.name == "example.v1.ExampleService")
        .unwrap();
    assert_eq!(
        svc.attributes["options"]["[grpc.gateway.protoc_gen_openapiv2.options.openapiv2_tag]"]["extensions"],
        json!({
            "x-internal": false,
            "x-null": null,
            "x-num": 42.5,
            "x-nested": { "items": [true, "ok"] }
        })
    );
    let file_ent = surface
        .entities
        .iter()
        .find(|e| e.name == "example.proto")
        .unwrap();
    assert_eq!(
        file_ent.attributes["file_options"]["[grpc.gateway.protoc_gen_openapiv2.options.openapiv2_swagger]"]
            ["extensions"]["x-file-ext"],
        json!("keep [ { literal } ]")
    );

    // Scalar list without colon (`tags [ "a" ]`) must still be rejected just like protoc.
    let invalid_path = temp.path().join("invalid_scalar_list.proto");
    fs::write(
        &invalid_path,
        r#"syntax = "proto3";
package example.v1;
import "protoc-gen-openapiv2/options/annotations.proto";
service BadService {
  rpc Check(M) returns (M) {
    option (grpc.gateway.protoc_gen_openapiv2.options.openapiv2_operation) = {
      tags [ "a" ]
    };
  }
}
message M {}
"#,
    )
    .unwrap();
    let invalid_err = Document::read(&invalid_path, &[temp.path().to_path_buf()])
        .unwrap_err()
        .to_string();
    assert!(
        invalid_err.contains("invalid_scalar_list.proto:"),
        "expected file:line:col in scalar-list error, got: {invalid_err}"
    );
}

#[test]
fn stale_custom_option_definition_error_preserves_file_line_col_and_option_detail() {
    let temp = tempfile::tempdir().unwrap();
    let opts_dir = temp.path().join("protoc-gen-openapiv2/options");
    fs::create_dir_all(&opts_dir).unwrap();
    // Stale openapiv2 Tag definition missing `extensions = 4`.
    fs::write(
        opts_dir.join("annotations.proto"),
        r#"syntax = "proto3";
package grpc.gateway.protoc_gen_openapiv2.options;

import "google/protobuf/descriptor.proto";

message Tag {
  string description = 2;
}

extend google.protobuf.ServiceOptions { Tag openapiv2_tag = 1042; }
"#,
    )
    .unwrap();

    let api_path = temp.path().join("stale_consumer.proto");
    fs::write(
        &api_path,
        r#"syntax = "proto3";
package example.v1;

import "protoc-gen-openapiv2/options/annotations.proto";

service ExampleService {
  option (grpc.gateway.protoc_gen_openapiv2.options.openapiv2_tag) = {
    extensions [
      { key: "x-internal"; value { bool_value: false } }
    ]
  };
  rpc Ping(M) returns (M);
}
message M {}
"#,
    )
    .unwrap();

    let err = Document::read(&api_path, &[temp.path().to_path_buf()]).unwrap_err();
    let display = err.to_string();
    assert!(
        display.contains("stale_consumer.proto:7:"),
        "expected file:line:col diagnostic on stale custom option, got: {display}"
    );
    assert!(
        display.contains("openapiv2_tag") && display.contains("Tag"),
        "expected option and target type names in diagnostic, got: {display}"
    );

    // Custom string errors (such as Editions rejection) remain unquoted.
    let edition_path = temp.path().join("ed.proto");
    fs::write(&edition_path, "edition = \"2023\";\nmessage M {}\n").unwrap();
    let edition_err = Document::read(&edition_path, &[temp.path().to_path_buf()])
        .unwrap_err()
        .to_string();
    assert!(
        edition_err.contains("Editions are not yet supported"),
        "unexpected edition error: {edition_err}"
    );
    assert!(
        !edition_err.contains("\"Unsupported protobuf syntax"),
        "custom string error must not be quote-escaped: {edition_err}"
    );
}

/// A protobuf `map` has no entry order and is held in a hash map, so an option
/// value containing one used to serialise its keys in a different order on
/// every run (the v2 JSON surface was not reproducible). Keys are sorted, at
/// every depth; message fields keep their declaration order.
#[test]
fn map_valued_options_serialize_in_sorted_key_order() {
    let labels = [
        "zeta", "alpha", "mu", "beta", "omega", "delta", "kappa", "eta",
    ];
    let entries: String = labels
        .iter()
        .map(|label| format!("labels: {{ key: \"{label}\" value: \"v\" }} "))
        .collect();
    let body = format!(
        r#"import "google/protobuf/descriptor.proto";
        message Inner {{ map<string, bool> flags = 1; string note = 2; }}
        message Meta {{ string title = 3; map<string, string> labels = 1; map<int32, Inner> by_number = 2; }}
        extend google.protobuf.MessageOptions {{ Meta meta = 50001; }}
        message M {{
          option (demo.meta) = {{
            title: "t"
            {entries}
            by_number: {{ key: 30 value: {{ note: "n" flags: {{ key: "y" value: true }} flags: {{ key: "x" value: true }} flags: {{ key: "w" value: true }} flags: {{ key: "z" value: true }} flags: {{ key: "v" value: true }} flags: {{ key: "u" value: true }} }} }}
            by_number: {{ key: 4 value: {{ note: "m" }} }}
            by_number: {{ key: 100 value: {{ note: "o" }} }}
          }};
          int32 id = 1;
        }}"#
    );
    let keys =
        |value: &Value| -> Vec<String> { value.as_object().unwrap().keys().cloned().collect() };
    let mut sorted: Vec<String> = labels.iter().map(|label| (*label).to_owned()).collect();
    sorted.sort();
    // Every document has its own randomly seeded maps: a handful of them
    // cannot all come out sorted by chance.
    for _ in 0..4 {
        let contract = protobuf::adapt(&source(&body));
        let message = contract
            .entities
            .iter()
            .find(|e| e.name == "demo.M")
            .expect("message entity");
        let meta = &message.attributes["options"]["[demo.meta]"];
        assert_eq!(keys(&meta["labels"]), sorted);
        assert_eq!(keys(&meta["byNumber"]), ["100", "30", "4"]);
        assert_eq!(
            keys(&meta["byNumber"]["30"]["flags"]),
            ["u", "v", "w", "x", "y", "z"]
        );
        // Declaration order, not key order, for a message's own fields.
        assert_eq!(keys(meta), ["labels", "byNumber", "title"]);
    }
}

fn list_rpc(index: usize, request_fields: &str) -> String {
    format!(
        "message ListRequest{index} {{ {request_fields} }} \
         message ListResponse{index} {{ repeated string items = 1; string next_page_token = 2; }} \
         service Service{index} {{ rpc List(ListRequest{index}) returns (ListResponse{index}); }} "
    )
}

const PAGED: &str = "int32 page_size = 1; string page_token = 2;";

#[test]
fn rpc_pagination_change_is_a_review_fact() {
    let unpaged = "int32 page_size = 1;";
    let changes = compare(&list_rpc(0, unpaged), &list_rpc(0, PAGED));
    let pagination: Vec<&Change> = changes
        .iter()
        .filter(|c| c.native_kind == "RPC_PAGINATION_CHANGED")
        .collect();
    assert_eq!(pagination.len(), 1, "{changes:#?}");
    assert_eq!(pagination[0].kind, ChangeKind::PaginationChanged);
    assert_eq!(pagination[0].severity, Severity::Review);
    assert_eq!(
        pagination[0].details,
        json!({"before": false, "after": true, "inferred": true})
    );
    // The same shape on both sides is no fact.
    assert!(
        compare(&list_rpc(0, PAGED), &list_rpc(0, PAGED))
            .iter()
            .all(|c| c.native_kind != "RPC_PAGINATION_CHANGED")
    );
}

/// The pagination check reads each RPC's input and output fields from an index
/// built once per side. It used to scan every entity, hashing an ID per field,
/// for every RPC: quadratic, and seconds on a schema with a thousand RPCs.
#[test]
fn rpc_pagination_check_scales_with_many_rpcs() {
    const RPCS: usize = 1500;
    let schema = |changed: usize| -> String {
        (0..RPCS)
            .map(|index| {
                list_rpc(
                    index,
                    if index == changed {
                        "int32 page_size = 1;"
                    } else {
                        PAGED
                    },
                )
            })
            .collect()
    };
    let old = source(&schema(RPCS));
    let new = source(&schema(RPCS / 2));
    let started = std::time::Instant::now();
    let changes = protobuf::diff(&old, &new).unwrap();
    let elapsed = started.elapsed();
    let pagination: Vec<&Change> = changes
        .iter()
        .filter(|c| c.native_kind == "RPC_PAGINATION_CHANGED")
        .collect();
    assert_eq!(pagination.len(), 1, "{pagination:#?}");
    assert!(
        matches!(&pagination[0].native, vimanam::contract::NativeLocation::Protobuf { full_name, .. }
            if full_name == &format!("demo.Service{}.List", RPCS / 2)),
        "{:?}",
        pagination[0].native
    );
    assert!(
        elapsed < std::time::Duration::from_secs(20),
        "diff of {RPCS} RPCs took {elapsed:?}"
    );
}
