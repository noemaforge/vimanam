//! The security rows of the rule table (#280), one by one, on parsed
//! documents.

use serde_json::{Value, json};

use super::{Acceptance, ChangeKind, Severity, diff, severity};

/// A document with one operation, whose own `security` is `operation`.
fn document(schemes: Value, document: Value, operation: Value) -> Value {
    let mut spec = json!({
        "openapi": "3.1.0",
        "info": {"title": "T", "version": "1"},
        "components": {"securitySchemes": schemes},
        "paths": {"/x": {"get": {"responses": {}}}}
    });
    if !document.is_null() {
        spec["security"] = document;
    }
    if !operation.is_null() {
        spec["paths"]["/x"]["get"]["security"] = operation;
    }
    spec
}

/// The same operation as a webhook.
fn webhook(mut spec: Value) -> Value {
    spec["webhooks"] = json!({"x": spec["paths"]["/x"].take()});
    spec.as_object_mut().unwrap().remove("paths");
    spec
}

fn changes(old: &Value, new: &Value) -> Vec<super::Change> {
    let parse = |spec: &Value| {
        crate::parse_openapi_bytes(&serde_json::to_vec(spec).unwrap(), "json", None).unwrap()
    };
    diff(&parse(old), &parse(new)).changes
}

/// The severity of the only change, `None` when nothing is reported.
fn verdict(old: &Value, new: &Value) -> Option<Severity> {
    let changes = changes(old, new);
    assert!(changes.len() <= 1, "{changes:?}");
    changes.first().map(|change| {
        assert!(matches!(change.kind, ChangeKind::SecurityChanged { .. }));
        severity(change)
    })
}

fn schemes() -> Value {
    json!({
        "key": {"type": "apiKey", "in": "header", "name": "X-Key"},
        "user": {"type": "http", "scheme": "bearer"},
        "oauth": {"type": "oauth2", "flows": {"clientCredentials": {
            "tokenUrl": "https://a.example/token", "scopes": {"r": "", "w": ""}
        }}}
    })
}

const BREAKING: Option<Severity> = Some(Severity::Breaking);
const NON_BREAKING: Option<Severity> = Some(Severity::NonBreaking);
const REVIEW: Option<Severity> = Some(Severity::Review);

/// (row, old requirement, new requirement, verdict, verdict the other way).
#[test]
fn requirement_rows() {
    for (row, old, new, forward, back) in [
        (
            "authentication required",
            json!(null),
            json!([{"key": []}]),
            BREAKING,
            NON_BREAKING,
        ),
        (
            "an empty list asks for nothing",
            json!([]),
            json!([{"key": []}]),
            BREAKING,
            NON_BREAKING,
        ),
        (
            "none, an empty list and {} are one",
            json!(null),
            json!([{}]),
            None,
            None,
        ),
        ("a list and {}", json!([]), json!([{}]), None, None),
        (
            "{} removed",
            json!([{"key": []}, {}]),
            json!([{"key": []}]),
            BREAKING,
            NON_BREAKING,
        ),
        (
            "{} absorbs every other alternative",
            json!([{"key": []}, {}]),
            json!([]),
            None,
            None,
        ),
        (
            "alternative removed",
            json!([{"key": []}, {"user": []}]),
            json!([{"key": []}]),
            BREAKING,
            NON_BREAKING,
        ),
        (
            "scheme replaced",
            json!([{"key": []}]),
            json!([{"user": []}]),
            BREAKING,
            BREAKING,
        ),
        (
            "scheme added to the only alternative",
            json!([{"key": []}]),
            json!([{"key": [], "user": []}]),
            BREAKING,
            NON_BREAKING,
        ),
        (
            "scheme added to one alternative of two",
            json!([{"key": []}, {"user": []}]),
            json!([{"key": [], "oauth": []}, {"user": []}]),
            BREAKING,
            NON_BREAKING,
        ),
        (
            "scope added",
            json!([{"oauth": ["r"]}]),
            json!([{"oauth": ["r", "w"]}]),
            BREAKING,
            NON_BREAKING,
        ),
        (
            "scope replaced",
            json!([{"oauth": ["r"]}]),
            json!([{"oauth": ["w"]}]),
            BREAKING,
            BREAKING,
        ),
        (
            "role added to a scheme that is not OAuth 2.0 (3.1)",
            json!([{"user": []}]),
            json!([{"user": ["admin"]}]),
            BREAKING,
            NON_BREAKING,
        ),
        (
            "alternative with more scopes that another one covers",
            json!([{"oauth": ["r"]}]),
            json!([{"oauth": ["r"]}, {"oauth": ["r", "w"]}]),
            None,
            None,
        ),
        (
            "order and duplicates",
            json!([{"key": [], "oauth": ["r", "w"]}, {"user": []}]),
            json!([{"user": []}, {"oauth": ["w", "r", "w"], "key": []}, {"user": []}]),
            None,
            None,
        ),
        (
            "both split and joined",
            json!([{"key": [], "user": []}]),
            json!([{"key": []}, {"user": []}]),
            NON_BREAKING,
            BREAKING,
        ),
    ] {
        let side = |security: &Value| document(schemes(), json!(null), security.clone());
        assert_eq!(verdict(&side(&old), &side(&new)), forward, "{row}");
        assert_eq!(verdict(&side(&new), &side(&old)), back, "{row}, back");
        // The same as the document's own requirement, inherited.
        let side = |security: &Value| document(schemes(), security.clone(), json!(null));
        assert_eq!(
            verdict(&side(&old), &side(&new)),
            forward,
            "{row}, inherited"
        );
    }
}

/// (row, old definition, new definition, verdict, verdict the other way).
#[test]
fn scheme_rows() {
    let flows = |flows: Value| json!({"type": "oauth2", "flows": flows});
    let token = |url: &str| json!({"tokenUrl": url, "scopes": {}});
    for (row, old, new, forward, back) in [
        (
            "API key in another place",
            json!({"type": "apiKey", "in": "header", "name": "K"}),
            json!({"type": "apiKey", "in": "query", "name": "K"}),
            BREAKING,
            BREAKING,
        ),
        (
            "API key under another name",
            json!({"type": "apiKey", "in": "query", "name": "k"}),
            json!({"type": "apiKey", "in": "query", "name": "K"}),
            BREAKING,
            BREAKING,
        ),
        (
            "a header name is case-insensitive",
            json!({"type": "apiKey", "in": "header", "name": "x-key"}),
            json!({"type": "apiKey", "in": "header", "name": "X-Key"}),
            None,
            None,
        ),
        (
            "another HTTP scheme",
            json!({"type": "http", "scheme": "basic"}),
            json!({"type": "http", "scheme": "bearer"}),
            BREAKING,
            BREAKING,
        ),
        (
            "an HTTP scheme is case-insensitive, bearerFormat and description are hints",
            json!({"type": "http", "scheme": "Bearer"}),
            json!({"type": "http", "scheme": "bearer", "bearerFormat": "JWT", "description": "d", "x-a": 1}),
            None,
            None,
        ),
        (
            "another type",
            json!({"type": "http", "scheme": "bearer"}),
            json!({"type": "mutualTLS"}),
            BREAKING,
            BREAKING,
        ),
        (
            "mutualTLS",
            json!({"type": "mutualTLS"}),
            json!({"type": "mutualTLS", "description": "d"}),
            None,
            None,
        ),
        (
            "openIdConnectUrl",
            json!({"type": "openIdConnect", "openIdConnectUrl": "https://a.example"}),
            json!({"type": "openIdConnect", "openIdConnectUrl": "https://b.example"}),
            REVIEW,
            REVIEW,
        ),
        (
            "token URL",
            flows(json!({"password": token("https://a.example")})),
            flows(json!({"password": token("https://b.example")})),
            REVIEW,
            REVIEW,
        ),
        (
            "refresh URL added",
            flows(json!({"password": {"tokenUrl": "t", "scopes": {}}})),
            flows(json!({"password": {"tokenUrl": "t", "refreshUrl": "r", "scopes": {}}})),
            NON_BREAKING,
            REVIEW,
        ),
        (
            "flow added",
            flows(json!({"password": token("t")})),
            flows(json!({"password": token("t"), "clientCredentials": token("t")})),
            NON_BREAKING,
            BREAKING,
        ),
        (
            "device flow (3.2) replaces another",
            flows(json!({"password": token("t")})),
            flows(
                json!({"deviceAuthorization": {"deviceAuthorizationUrl": "d", "tokenUrl": "t", "scopes": {}}}),
            ),
            BREAKING,
            BREAKING,
        ),
        (
            "a flow that is not understood",
            flows(json!({"password": token("t")})),
            flows(json!({"password": token("t"), "other": token("t")})),
            REVIEW,
            REVIEW,
        ),
        (
            "the scopes a flow offers",
            flows(json!({"password": {"tokenUrl": "t", "scopes": {"a": "A"}}})),
            flows(json!({"password": {"tokenUrl": "t", "scopes": {"a": "B", "b": ""}, "x-a": 1}})),
            None,
            None,
        ),
        (
            "not fully defined on one side",
            json!({"type": "apiKey"}),
            json!({"type": "apiKey", "in": "header", "name": "K"}),
            REVIEW,
            REVIEW,
        ),
        (
            "not understood, the same on both sides",
            json!({"type": "custom"}),
            json!({"type": "custom", "description": "d"}),
            None,
            None,
        ),
    ] {
        let used = || json!([{"s": []}]);
        let old = document(json!({"s": old}), json!(null), used());
        let new = document(json!({"s": new}), json!(null), used());
        assert_eq!(verdict(&old, &new), forward, "{row}");
        assert_eq!(verdict(&new, &old), back, "{row}, back");
        // Unused, it changes nothing.
        let unused = |spec: &Value| {
            let mut spec = spec.clone();
            spec["paths"]["/x"]["get"]["security"] = json!([]);
            spec
        };
        assert_eq!(verdict(&unused(&old), &unused(&new)), None, "{row}, unused");
    }
}

#[test]
fn schemes_are_compared_by_definition_not_by_name() {
    let key = json!({"type": "apiKey", "in": "header", "name": "K"});
    let oauth = |url: &str| json!({"type": "oauth2", "flows": {"password": {"tokenUrl": url, "scopes": {}}}});
    let side = |name: &str, definition: &Value| {
        document(json!({name: definition}), json!(null), json!([{name: []}]))
    };
    assert_eq!(verdict(&side("a", &key), &side("b", &key)), None);
    // Two names with two providers are two providers.
    assert_eq!(
        verdict(&side("a", &oauth("t")), &side("b", &oauth("u"))),
        BREAKING
    );

    // Undeclared: the name is all there is.
    let undeclared = |name: &str| document(json!({}), json!(null), json!([{name: []}]));
    assert_eq!(verdict(&undeclared("a"), &undeclared("a")), None);
    assert_eq!(verdict(&undeclared("a"), &undeclared("b")), BREAKING);
    assert_eq!(verdict(&undeclared("a"), &side("a", &key)), REVIEW);
    assert_eq!(verdict(&side("a", &key), &undeclared("a")), REVIEW);
}

#[test]
fn scheme_references_are_resolved() {
    let key = json!({"type": "apiKey", "in": "header", "name": "K"});
    let side = |schemes: Value| document(schemes, json!(null), json!([{"s": []}]));
    let inline = side(json!({"s": key}));
    let by_ref = side(json!({
        "s": {"$ref": "#/components/securitySchemes/a%20b", "description": "mine"},
        "a b": {"$ref": "#/components/securitySchemes/c~1d"},
        "c/d": key
    }));
    assert_eq!(verdict(&inline, &by_ref), None);
    let mut query = by_ref.clone();
    query["components"]["securitySchemes"]["c/d"]["in"] = json!("query");
    assert_eq!(verdict(&by_ref, &query), BREAKING);

    // A reference that leads nowhere, or round in a circle, is a scheme that
    // is not defined.
    for unresolved in [
        json!({"s": {"$ref": "other.json#/s"}}),
        json!({"s": {"$ref": "#/components/securitySchemes/gone"}}),
        json!({"s": {"$ref": "#/components/securitySchemes/t"}, "t": {"$ref": "#/components/securitySchemes/s"}}),
    ] {
        let unresolved = side(unresolved);
        assert_eq!(verdict(&unresolved, &unresolved), None);
        assert_eq!(verdict(&inline, &unresolved), REVIEW);
    }
}

/// An operation's own requirement replaces the document's.
#[test]
fn a_document_change_is_reported_where_it_is_inherited() {
    let spec = |document: Value| {
        json!({
            "openapi": "3.0.3",
            "info": {"title": "T", "version": "1"},
            "components": {"securitySchemes": schemes()},
            "security": document,
            "paths": {
                "/inherits": {"get": {"responses": {}}},
                "/open": {"get": {"security": [], "responses": {}}},
                "/own": {"get": {"security": [{"user": []}], "responses": {}}},
                "/same": {"get": {"security": [{"key": []}], "responses": {}}}
            }
        })
    };
    let found = changes(&spec(json!([{"key": []}])), &spec(json!([{"user": []}])));
    let paths: Vec<&str> = found
        .iter()
        .map(|change| change.endpoint.path.as_str())
        .collect();
    assert_eq!(paths, ["/inherits"]);

    // Writing out what was inherited, or the other way round, is no change.
    let inherited = document(schemes(), json!([{"key": []}]), json!(null));
    let written = document(schemes(), json!(null), json!([{"key": []}]));
    assert_eq!(verdict(&inherited, &written), None);
    assert_eq!(verdict(&written, &inherited), None);
}

/// The provider calls the consumer, who checks what it sends.
#[test]
fn webhook_rows() {
    let key = json!([{"key": []}]);
    let own = |security: Value| webhook(document(schemes(), json!(null), security));
    let inherits = |security: Value| webhook(document(schemes(), security, json!(null)));
    for (row, old, new, expected) in [
        ("sends more", own(json!([])), own(key.clone()), NON_BREAKING),
        (
            "stops sending it",
            own(key.clone()),
            own(json!([])),
            BREAKING,
        ),
        (
            "may send something else",
            own(key.clone()),
            own(json!([{"key": []}, {"user": []}])),
            BREAKING,
        ),
        (
            "drops an alternative",
            own(json!([{"key": []}, {"user": []}])),
            own(key.clone()),
            NON_BREAKING,
        ),
        (
            "the document's may be meant for the API alone",
            inherits(key.clone()),
            inherits(json!([{"key": []}, {"user": []}])),
            REVIEW,
        ),
        (
            "the document's, on one side",
            inherits(key.clone()),
            own(json!([])),
            REVIEW,
        ),
        (
            "the document's, more asked for",
            inherits(json!([])),
            inherits(key.clone()),
            NON_BREAKING,
        ),
    ] {
        assert_eq!(verdict(&old, &new), expected, "{row}");
    }
}

#[test]
fn swagger_2_definitions_read_like_openapi_3() {
    let swagger = |definitions: Value, security: Value| {
        json!({
            "swagger": "2.0",
            "info": {"title": "T", "version": "1"},
            "securityDefinitions": definitions,
            "paths": {"/x": {"get": {"security": security, "responses": {}}}}
        })
    };
    let every = json!([{"basic": []}, {"key": []}, {"code": ["r"]}, {"machine": []}]);
    let old = swagger(
        json!({
            "basic": {"type": "basic"},
            "key": {"type": "apiKey", "in": "header", "name": "K"},
            "code": {"type": "oauth2", "flow": "accessCode", "authorizationUrl": "a", "tokenUrl": "t", "scopes": {"r": ""}},
            "machine": {"type": "oauth2", "flow": "application", "tokenUrl": "t", "scopes": {}}
        }),
        every.clone(),
    );
    let new = document(
        json!({
            "basic": {"type": "http", "scheme": "basic"},
            "key": {"type": "apiKey", "in": "header", "name": "K"},
            "code": {"type": "oauth2", "flows": {"authorizationCode": {"authorizationUrl": "a", "tokenUrl": "t", "scopes": {"r": ""}}}},
            "machine": {"type": "oauth2", "flows": {"clientCredentials": {"tokenUrl": "t", "scopes": {}}}}
        }),
        json!(null),
        every,
    );
    assert_eq!(verdict(&old, &new), None);

    let key = |place: &str| {
        swagger(
            json!({"key": {"type": "apiKey", "in": place, "name": "K"}}),
            json!([{"key": []}]),
        )
    };
    assert_eq!(verdict(&key("header"), &key("query")), BREAKING);
}

/// Past the limit nothing is compared, and a difference is refused both ways.
#[test]
fn requirements_past_the_limit_fail_closed() {
    // Ten schemes of three flows each: 59,049 combinations.
    let flow = json!({"tokenUrl": "t", "scopes": {}});
    let names: Vec<String> = (0..10).map(|i| format!("s{i}")).collect();
    let schemes: serde_json::Map<String, Value> = names
        .iter()
        .map(|name| {
            let flows =
                json!({"password": flow, "clientCredentials": flow, "deviceAuthorization": flow});
            (name.clone(), json!({"type": "oauth2", "flows": flows}))
        })
        .collect();
    let all: serde_json::Map<String, Value> =
        names.iter().map(|name| (name.clone(), json!([]))).collect();
    let old = document(
        json!(schemes),
        json!(null),
        json!([all.clone(), {"s0": ["r"]}]),
    );
    let new = document(json!(schemes), json!(null), json!([all]));
    assert_eq!(verdict(&old, &old), None);
    let found = changes(&new, &old);
    let ChangeKind::SecurityChanged {
        old_callers,
        new_callers,
        ..
    } = &found[0].kind
    else {
        panic!("{found:?}");
    };
    assert_eq!(
        (*old_callers, *new_callers),
        (Acceptance::Refused, Acceptance::Refused)
    );
    assert_eq!(severity(&found[0]), Severity::Breaking);
}
