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

fn bearer() -> Value {
    json!({"type": "http", "scheme": "bearer"})
}

/// A document that declares `names`, each with `definition`.
fn named(names: &[&str], definition: &Value, security: Value) -> Value {
    let schemes: serde_json::Map<String, Value> = names
        .iter()
        .map(|name| (name.to_string(), definition.clone()))
        .collect();
    document(schemes.into(), json!(null), security)
}

/// OpenAI's `ApiKeyAuth` and `AdminApiKeyAuth` are both bearer tokens, for two
/// audiences. While both are declared, they are two schemes.
#[test]
fn two_names_with_one_definition_are_two_schemes() {
    let names = ["ApiKeyAuth", "AdminApiKeyAuth"];
    for (row, old, new, forward, back) in [
        (
            "another audience",
            json!([{"ApiKeyAuth": []}]),
            json!([{"AdminApiKeyAuth": []}]),
            BREAKING,
            BREAKING,
        ),
        (
            "both needed",
            json!([{"ApiKeyAuth": []}]),
            json!([{"ApiKeyAuth": [], "AdminApiKeyAuth": []}]),
            BREAKING,
            NON_BREAKING,
        ),
        (
            "one audience shut out",
            json!([{"ApiKeyAuth": []}, {"AdminApiKeyAuth": []}]),
            json!([{"AdminApiKeyAuth": []}]),
            BREAKING,
            NON_BREAKING,
        ),
        (
            "order",
            json!([{"ApiKeyAuth": []}, {"AdminApiKeyAuth": []}]),
            json!([{"AdminApiKeyAuth": []}, {"ApiKeyAuth": []}]),
            None,
            None,
        ),
    ] {
        let side = |security: &Value| named(&names, &bearer(), security.clone());
        assert_eq!(verdict(&side(&old), &side(&new)), forward, "{row}");
        assert_eq!(verdict(&side(&new), &side(&old)), back, "{row}, back");
    }
    // The scheme that is no longer accepted is not declared any more either.
    // The other one was there before, so it is not its new name.
    let old = named(&names, &bearer(), json!([{"ApiKeyAuth": []}]));
    let new = named(&names[1..], &bearer(), json!([{"AdminApiKeyAuth": []}]));
    assert_eq!(verdict(&old, &new), BREAKING);
    assert_eq!(verdict(&new, &old), BREAKING);
}

/// (row, old names and requirement, new names and requirement, verdict, verdict
/// the other way), all names with one definition.
#[test]
fn rename_rows() {
    // authentik declares three bearer schemes.
    let three = ["authentik", "authentik_basic", "authentik_ro"];
    for (row, (old_names, old), (new_names, new), forward, back) in [
        (
            "renamed, beside others that stay",
            (&three[..], json!([{"authentik": []}])),
            (
                &["token", "authentik_basic", "authentik_ro"][..],
                json!([{"token": []}]),
            ),
            None,
            None,
        ),
        (
            "renamed, in an alternative with another scheme of the definition",
            (
                &three[..2],
                json!([{"authentik": [], "authentik_basic": []}]),
            ),
            (
                &["token", "authentik_basic"][..],
                json!([{"token": [], "authentik_basic": []}]),
            ),
            None,
            None,
        ),
        (
            "renamed, with a role added",
            (&["a"][..], json!([{"a": []}])),
            (&["b"][..], json!([{"b": ["admin"]}])),
            BREAKING,
            NON_BREAKING,
        ),
        (
            "renamed elsewhere, dropped here",
            (&["a", "k"][..], json!([{"a": []}, {"k": []}])),
            (&["b", "k"][..], json!([{"k": []}])),
            BREAKING,
            NON_BREAKING,
        ),
        (
            "renamed elsewhere, security removed here",
            (&["a"][..], json!([{"a": []}])),
            (&["b"][..], json!([])),
            NON_BREAKING,
            BREAKING,
        ),
        (
            "two renamed at once",
            (&["a", "b"][..], json!([{"a": []}])),
            (&["c", "d"][..], json!([{"c": []}])),
            REVIEW,
            REVIEW,
        ),
        (
            "merged",
            (&["a", "b"][..], json!([{"a": []}])),
            (&["c"][..], json!([{"c": []}])),
            REVIEW,
            REVIEW,
        ),
        (
            "merged where both were accepted",
            (&["a", "b"][..], json!([{"a": []}, {"b": []}])),
            (&["c"][..], json!([{"c": []}])),
            REVIEW,
            REVIEW,
        ),
        (
            "merged where both were needed",
            (&["a", "b"][..], json!([{"a": [], "b": []}])),
            (&["c"][..], json!([{"c": []}])),
            REVIEW,
            // `c` is one of them at most.
            BREAKING,
        ),
        (
            "merged, with a role added",
            (&["a", "b"][..], json!([{"a": []}])),
            (&["c"][..], json!([{"c": ["admin"]}])),
            BREAKING,
            REVIEW,
        ),
        (
            "one stays and one goes: the one that stays is not its new name",
            (&["a", "b"][..], json!([{"a": []}])),
            (&["b", "c", "d"][..], json!([{"b": []}])),
            BREAKING,
            BREAKING,
        ),
        (
            "nothing renamed is used here",
            (&["a", "b", "k"][..], json!([{"k": []}])),
            (&["c", "k"][..], json!([{"k": []}])),
            None,
            None,
        ),
    ] {
        for definition in [
            bearer(),
            json!({"type": "apiKey", "in": "header", "name": "K"}),
            json!({"type": "mutualTLS"}),
            json!({"type": "openIdConnect", "openIdConnectUrl": "u"}),
            json!({"type": "oauth2", "flows": {"password": {"tokenUrl": "t", "scopes": {}}}}),
            json!({"type": "oauth2", "flows": {
                "password": {"tokenUrl": "t", "scopes": {}},
                "clientCredentials": {"tokenUrl": "t", "scopes": {}}
            }}),
        ] {
            let old = named(old_names, &definition, old.clone());
            let new = named(new_names, &definition, new.clone());
            assert_eq!(verdict(&old, &new), forward, "{row}: {definition}");
            assert_eq!(verdict(&new, &old), back, "{row}, back: {definition}");
        }
    }
}

/// A new name with anything else that is new, or with a definition that leaves
/// something open, is another scheme.
#[test]
fn a_rename_needs_two_equal_and_complete_definitions() {
    let flow = |flow: &str, urls: Value| json!({"type": "oauth2", "flows": {flow: urls}});
    let format = |format: &str| json!({"type": "http", "scheme": "bearer", "bearerFormat": format});
    let side = |name: &str, definition: &Value| named(&[name], definition, json!([{name: []}]));
    for (row, old, new, expected) in [
        ("same", bearer(), bearer(), None),
        (
            "written another way",
            json!({"type": "http", "scheme": "Bearer"}),
            bearer(),
            None,
        ),
        (
            "with another URL",
            flow("password", json!({"tokenUrl": "a"})),
            flow("password", json!({"tokenUrl": "b"})),
            BREAKING,
        ),
        (
            "with a refresh URL",
            flow("password", json!({"tokenUrl": "a"})),
            flow("password", json!({"tokenUrl": "a", "refreshUrl": "r"})),
            BREAKING,
        ),
        (
            "with another bearerFormat",
            format("JWT"),
            format("opaque"),
            BREAKING,
        ),
        (
            "with a bearerFormat on one side",
            format("JWT"),
            bearer(),
            BREAKING,
        ),
        (
            "with the same bearerFormat",
            format("JWT"),
            format("JWT"),
            None,
        ),
        (
            "not understood",
            json!({"type": "custom"}),
            json!({"type": "custom"}),
            BREAKING,
        ),
        ("no definition", json!({}), json!({}), BREAKING),
        (
            "incomplete API key",
            json!({"type": "apiKey", "in": "header"}),
            json!({"type": "apiKey", "in": "header"}),
            BREAKING,
        ),
        (
            "flow without its URL",
            flow("clientCredentials", json!({"scopes": {}})),
            flow("clientCredentials", json!({"scopes": {}})),
            BREAKING,
        ),
        (
            "flow without one of its URLs",
            flow("authorizationCode", json!({"tokenUrl": "t"})),
            flow("authorizationCode", json!({"tokenUrl": "t"})),
            BREAKING,
        ),
        (
            "flow with both",
            flow(
                "authorizationCode",
                json!({"tokenUrl": "t", "authorizationUrl": "a"}),
            ),
            flow(
                "authorizationCode",
                json!({"tokenUrl": "t", "authorizationUrl": "a"}),
            ),
            None,
        ),
    ] {
        assert_eq!(
            verdict(&side("a", &old), &side("b", &new)),
            expected,
            "{row}"
        );
    }

    // Undeclared: the name is all there is.
    let undeclared = |name: &str| document(json!({}), json!(null), json!([{name: []}]));
    let key = json!({"type": "apiKey", "in": "header", "name": "K"});
    assert_eq!(verdict(&undeclared("a"), &undeclared("a")), None);
    // An empty definition says no more than none.
    assert_eq!(verdict(&undeclared("a"), &side("a", &json!({}))), None);
    assert_eq!(verdict(&undeclared("a"), &undeclared("b")), BREAKING);
    assert_eq!(verdict(&undeclared("a"), &side("a", &key)), REVIEW);
    assert_eq!(verdict(&side("a", &key), &undeclared("a")), REVIEW);
    assert_eq!(verdict(&side("a", &key), &undeclared("b")), BREAKING);

    // `b` is the new name of `a`, and also a name that the old document used
    // without declaring it.
    let old = named(&["a"], &key, json!([{"b": []}]));
    let new = named(&["b"], &key, json!([{"b": []}]));
    assert_eq!(verdict(&old, &new), REVIEW);
}

/// Fields that are not compared under one name still tell two names apart: they
/// are all that says whose key this is.
#[test]
fn a_silent_rename_needs_the_whole_definition() {
    let with = |mut definition: Value, field: &str, value: Value| {
        definition[field] = value;
        definition
    };
    let flow = |scopes: Value| json!({"type": "oauth2", "flows": {"password": {"tokenUrl": "t", "scopes": scopes}}});
    let authorizer = |kind: &str| {
        json!({
            "type": "apiKey", "name": "Authorization", "in": "header",
            "x-amazon-apigateway-authtype": kind
        })
    };
    for (row, old, new, fields) in [
        (
            "Amazon API Gateway",
            authorizer("awsSigv4"),
            authorizer("cognito_user_pools"),
            [
                json!({"x-amazon-apigateway-authtype": "awsSigv4"}),
                json!({"x-amazon-apigateway-authtype": "cognito_user_pools"}),
            ],
        ),
        (
            "description",
            with(bearer(), "description", json!("A user key")),
            with(bearer(), "description", json!("An administrator key")),
            [
                json!({"description": "A user key"}),
                json!({"description": "An administrator key"}),
            ],
        ),
        (
            "on one side",
            bearer(),
            with(bearer(), "x-a/b", json!(null)),
            [json!({}), json!({"x-a~1b": null})],
        ),
        (
            "of a later version",
            with(flow(json!({})), "oauth2MetadataUrl", json!("a")),
            with(flow(json!({})), "oauth2MetadataUrl", json!("b")),
            [
                json!({"oauth2MetadataUrl": "a"}),
                json!({"oauth2MetadataUrl": "b"}),
            ],
        ),
        (
            "the scopes a flow offers",
            flow(json!({"r": ""})),
            flow(json!({"w": ""})),
            [
                json!({"flows/password/scopes": "{\"r\":\"\"}"}),
                json!({"flows/password/scopes": "{\"w\":\"\"}"}),
            ],
        ),
        (
            "of another type",
            with(bearer(), "name", json!("a")),
            with(bearer(), "name", json!("b")),
            [json!({"name": "a"}), json!({"name": "b"})],
        ),
        (
            "a number and its text",
            with(bearer(), "x-a", json!(1)),
            with(bearer(), "x-a", json!("1")),
            [json!({"x-a": 1}), json!({"x-a": "1"})],
        ),
        (
            "a flow's own extension",
            json!({"type": "oauth2", "flows": {"password": {"tokenUrl": "t", "x-a": true}}}),
            json!({"type": "oauth2", "flows": {"password": {"tokenUrl": "t"}, "x-b": 1}}),
            [json!({"flows/password/x-a": true}), json!({"flows/x-b": 1})],
        ),
    ] {
        let side = |name: &str, definition: &Value| named(&[name], definition, json!([{name: []}]));
        assert_eq!(verdict(&side("a", &old), &side("b", &old)), None, "{row}");
        let (old, new) = (side("a", &old), side("b", &new));
        assert_eq!(verdict(&old, &new), REVIEW, "{row}");
        assert_eq!(verdict(&new, &old), REVIEW, "{row}, back");
        let schemes = details(&old, &new)["schemes"].clone();
        for (side, fields) in fields.iter().enumerate() {
            assert_eq!(schemes[side]["perhaps_renamed"], true, "{row}");
            assert_eq!(schemes[side]["other_fields"], *fields, "{row}");
        }
        // Under one name they are not compared.
        let mut kept = new.clone();
        let schemes = &mut kept["components"]["securitySchemes"];
        *schemes = json!({"a": schemes["b"]});
        kept["paths"]["/x"]["get"]["security"] = json!([{"a": []}]);
        assert_eq!(verdict(&old, &kept), None, "{row}, one name");
    }

    // What stands beside a reference belongs to the name that it defines.
    let by_ref = |name: &str, description: &str| {
        let schemes = json!({
            "shared": bearer(),
            name: {"$ref": "#/components/securitySchemes/shared", "description": description}
        });
        document(schemes, json!(null), json!([{name: []}]))
    };
    assert_eq!(
        verdict(&by_ref("a", "A user"), &by_ref("b", "A user")),
        None
    );
    assert_eq!(
        verdict(&by_ref("a", "A user"), &by_ref("b", "An administrator")),
        REVIEW
    );

    // Swagger 2 says the same in other places.
    let swagger = |name: &str, definition: Value| {
        json!({
            "swagger": "2.0",
            "info": {"title": "T", "version": "1"},
            "securityDefinitions": {name: definition},
            "paths": {"/x": {"get": {"security": [{name: []}], "responses": {}}}}
        })
    };
    let old = json!({
        "type": "oauth2", "flow": "application", "tokenUrl": "t", "scopes": {"r": ""}
    });
    let new = |scopes: Value| {
        named(
            &["b"],
            &json!({"type": "oauth2", "flows": {
                "clientCredentials": {"tokenUrl": "t", "scopes": scopes}
            }}),
            json!([{"b": []}]),
        )
    };
    let old = swagger("a", old);
    assert_eq!(verdict(&old, &new(json!({"r": ""}))), None);
    assert_eq!(verdict(&old, &new(json!({"w": ""}))), REVIEW);
}

/// With several schemes to choose from nothing is certain, though one of them
/// be the same in every field: a description may have moved.
#[test]
fn several_candidates_are_never_silent() {
    let described = |text: &str| {
        let mut definition = bearer();
        definition["description"] = json!(text);
        definition
    };
    let old = document(
        json!({"a": described("A user")}),
        json!(null),
        json!([{"a": []}]),
    );
    for name in ["b", "c"] {
        let new = document(
            json!({"b": described("A user"), "c": described("An administrator")}),
            json!(null),
            json!([{name: []}]),
        );
        assert_eq!(verdict(&old, &new), REVIEW, "{name}");
        assert_eq!(verdict(&new, &old), REVIEW, "{name}, back");
        assert_eq!(
            details(&old, &new)["schemes"][1],
            json!({"name": name, "after": bearer(), "perhaps_renamed": true})
        );
    }
}

/// A scheme can be renamed to one other at most.
#[test]
fn one_credential_is_not_two() {
    let side = |names: &[&str], security: Value| named(names, &bearer(), security);
    let user = side(&["user"], json!([{"user": []}]));
    let both = side(
        &["client", "partner"],
        json!([{"client": [], "partner": []}]),
    );
    assert_eq!(verdict(&user, &both), BREAKING);
    // Whoever sent both still sends the one of them that is `user`.
    assert_eq!(verdict(&both, &user), REVIEW);

    // One of two alternatives is enough.
    let either = side(
        &["client", "partner"],
        json!([{"client": []}, {"partner": []}]),
    );
    assert_eq!(verdict(&user, &either), REVIEW);

    let two = |names: [&str; 2], scopes: [Value; 2]| {
        side(&names, json!([{names[0]: scopes[0], names[1]: scopes[1]}]))
    };
    let held = two(["a", "b"], [json!(["r", "w"]), json!([])]);
    // `a` has every scope, so either name could be `a`, but not both.
    let split = two(["c", "d"], [json!(["r"]), json!(["w"])]);
    assert_eq!(verdict(&held, &split), BREAKING);
    let one = two(["c", "d"], [json!(["r", "w"]), json!([])]);
    assert_eq!(verdict(&held, &one), REVIEW);
    let one = two(["c", "d"], [json!([]), json!(["w"])]);
    assert_eq!(verdict(&held, &one), REVIEW);

    // `k`, which both documents declare, stands for itself alone.
    let kept = side(&["a", "k"], json!([{"a": [], "k": []}]));
    let gone = side(&["c", "d", "k"], json!([{"c": [], "d": []}]));
    assert_eq!(verdict(&kept, &gone), BREAKING);
}

/// Any field may matter to a scheme that is not understood, so none changes
/// without a word but those that never matter.
#[test]
fn definitions_that_are_not_understood_are_compared_whole() {
    let side =
        |definition: Value| document(json!({"s": definition}), json!(null), json!([{"s": []}]));
    let flow = |fields: Value| side(json!({"type": "oauth2", "flows": {"later": fields}}));
    for (row, old, new, expected) in [
        (
            "a field",
            side(json!({"type": "later", "url": "a"})),
            side(json!({"type": "later", "url": "b"})),
            REVIEW,
        ),
        (
            "a field that is no text",
            side(json!({"type": "later", "url": ["a"]})),
            side(json!({"type": "later", "url": ["b"]})),
            REVIEW,
        ),
        (
            "description and extension",
            side(json!({"type": "later", "description": "a"})),
            side(json!({"type": "later", "x-a": 1})),
            None,
        ),
        (
            "a flow of a later version",
            flow(json!({"laterUrl": "a"})),
            flow(json!({"laterUrl": "b"})),
            REVIEW,
        ),
        (
            "its scopes",
            flow(json!({"laterUrl": "a", "scopes": {}})),
            flow(json!({"laterUrl": "a", "scopes": {"r": ""}})),
            None,
        ),
        (
            "a URL that is no text",
            side(json!({"type": "openIdConnect", "openIdConnectUrl": ["a"]})),
            side(json!({"type": "openIdConnect", "openIdConnectUrl": ["b"]})),
            REVIEW,
        ),
    ] {
        assert_eq!(verdict(&old, &new), expected, "{row}");
        assert_eq!(verdict(&new, &old), expected, "{row}, back");
    }
}

fn details(old: &Value, new: &Value) -> Value {
    let changes = changes(old, new);
    assert_eq!(changes.len(), 1, "{changes:?}");
    json!(super::json::json_kind_and_details(&changes[0].kind).1)
}

/// The same edit of an operation is worse in one document than in another one:
/// the details, and with them the ID, have to say so.
#[test]
fn details_tell_apart_what_the_rest_of_the_document_decides() {
    let old = named(&["a"], &bearer(), json!([{"a": ["r", "w"]}]));
    let security = json!([{"b": ["r"]}]);
    let renamed = named(&["b"], &bearer(), security.clone());
    let kept = named(&["a", "b"], &bearer(), security.clone());
    let split = named(&["b", "c"], &bearer(), security);
    assert_eq!(verdict(&old, &renamed), NON_BREAKING);
    assert_eq!(verdict(&old, &kept), BREAKING);
    assert_eq!(verdict(&old, &split), REVIEW);
    let schemes = |new: &Value| details(&old, new)["schemes"].clone();
    let definition = bearer();
    assert_eq!(
        schemes(&renamed),
        json!([
            {"name": "a", "before": definition},
            {"name": "b", "after": definition, "renamed_from": "a"}
        ])
    );
    assert_eq!(
        schemes(&kept),
        json!([
            {"name": "a", "before": definition},
            {"name": "b", "after": definition}
        ])
    );
    assert_eq!(
        schemes(&split),
        json!([
            {"name": "a", "before": definition, "perhaps_renamed": true},
            {"name": "b", "after": definition, "perhaps_renamed": true}
        ])
    );

    // A rename that has no part in the change is not in its details.
    let dropped = named(&["b"], &bearer(), json!([]));
    assert_eq!(
        details(&old, &dropped)["schemes"],
        json!([{"name": "a", "before": definition}])
    );

    // Nor is one of a scheme that the old requirement does not use.
    let other = json!({"type": "mutualTLS"});
    let side = |name: &str, security: Value| {
        document(json!({name: bearer(), "k": other}), json!(null), security)
    };
    assert_eq!(
        details(
            &side("a", json!([{"k": []}])),
            &side("b", json!([{"b": []}]))
        )["schemes"],
        json!([{"name": "b", "after": definition}, {"name": "k", "before": other}])
    );

    // Two groups were renamed. Which one a scheme belongs to is in its
    // definition.
    let formats = |names: [&str; 4], security: Value| {
        let format =
            |format: &str| json!({"type": "http", "scheme": "bearer", "bearerFormat": format});
        let schemes = json!({
            names[0]: format("1"), names[1]: format("1"),
            names[2]: format("2"), names[3]: format("2")
        });
        document(schemes, json!(null), security)
    };
    let old = formats(["a", "b", "c", "d"], json!([{"a": ["x"]}, {"c": ["y"]}]));
    let security = json!([{"e": ["x"]}, {"g": ["y"]}]);
    let straight = formats(["e", "f", "g", "h"], security.clone());
    let crossed = formats(["g", "h", "e", "f"], security);
    assert_eq!(verdict(&old, &straight), REVIEW);
    assert_eq!(verdict(&old, &crossed), BREAKING);
    assert_ne!(details(&old, &straight), details(&old, &crossed));
}

/// Over all the documents of the oracle: one set of details has one verdict, so
/// that an accepted ID never stands for a worse change. Then again with
/// requirements so long that the details have only hashes of them.
#[test]
fn details_decide_the_verdict() {
    use super::formal_oracle::{ELSEWHERE, security_document, surface};

    /// Long names of more schemes.
    fn more() -> impl Iterator<Item = String> {
        (0..16).map(|i| format!("{}{i:02}", "p".repeat(40)))
    }

    /// Asks for all of them in every alternative of `security`.
    fn padded(security: &Value) -> Value {
        let mut security = security.clone();
        if security.as_array().is_none_or(Vec::is_empty) {
            security = json!([{}]);
        }
        for alternative in security.as_array_mut().unwrap() {
            for name in more() {
                alternative[name] = json!([]);
            }
        }
        security
    }

    let vectors: Value =
        serde_json::from_str(include_str!("../../formal/oracle/Security.json")).unwrap();
    for long in [false, true] {
        let mut verdicts = std::collections::HashMap::new();
        let (mut seen, mut limited) = (0, 0);
        for case in vectors["functions"][0]["cases"].as_array().unwrap() {
            let mut input = case["input"].clone();
            if long {
                for side in 1..=2 {
                    let side = &mut input[side];
                    let own = !side["operation"].is_null();
                    let key = if own { "operation" } else { "document" };
                    side[key] = padded(&side[key]);
                    for name in more() {
                        side["schemes"][name] = json!({"type": "mutualTLS"});
                    }
                }
            }
            let surface = surface(&input[0]);
            let [old, new] = [1, 2].map(|side| security_document(surface, &input[side]));
            let mut changes = diff(&old, &new).changes;
            changes.retain(|change| change.endpoint.path != ELSEWHERE);
            let found = changes.first().map(severity);
            // What both sides ask for besides makes no difference.
            let expected = case["output"].as_str().map(|name| match name {
                "breaking" => Severity::Breaking,
                "non_breaking" => Severity::NonBreaking,
                "review" => Severity::Review,
                other => panic!("{other}"),
            });
            let details = changes
                .first()
                .map(|change| json!(super::json::json_kind_and_details(&change.kind).1));
            // The flows of many schemes, too many to write out.
            if details
                .as_ref()
                .is_some_and(|it| it.get("fail_closed").is_some())
            {
                assert!(long, "{}", case["input"]);
                limited += 1;
                continue;
            }
            assert_eq!(found, expected, "{}", case["input"]);
            let (Some(level), Some(details)) = (found, details) else {
                continue;
            };
            for part in ["before", "after", "schemes"] {
                let hashed = details[part].get("sha256").is_some();
                assert_eq!(hashed, long, "{details}");
            }
            let key = (surface, super::json::canonical_json(&details));
            seen += 1;
            let first = verdicts.entry(key).or_insert(level);
            assert_eq!(*first, level, "{}", case["input"]);
        }
        assert!(seen > 1_500 && verdicts.len() < seen, "{seen}");
        assert!(limited < 50, "{limited}");
    }
}

/// What the hash of long details is made of: everything that the short ones
/// say.
#[test]
fn hashed_details_tell_apart_what_short_ones_do() {
    // Sixty schemes that both requirements ask for besides.
    let long = |schemes: Value, security: Value, elsewhere: Value| {
        let mut spec = document(schemes, json!(null), security);
        for i in 0..60 {
            let name = format!("p{i:02}");
            spec["components"]["securitySchemes"][&name] = json!({"type": "mutualTLS"});
            spec["paths"]["/x"]["get"]["security"][0][name] = json!([]);
        }
        spec["paths"]["/y"] = json!({"get": {"security": elsewhere, "responses": {}}});
        spec
    };
    let hash = |old: &Value, new: &Value| {
        let mut found = changes(old, new);
        found.retain(|change| change.endpoint.path == "/x");
        let details = json!(super::json::json_kind_and_details(&found[0].kind).1);
        assert!(details["schemes"]["sha256"].is_string(), "{details}");
        (severity(&found[0]), details["schemes"].clone())
    };
    let bearer = |note: &str| json!({"type": "http", "scheme": "bearer", "x-note": note});
    let old = |elsewhere: Value| {
        long(
            json!({"user": bearer("a")}),
            json!([{"user": ["r"]}]),
            elsewhere,
        )
    };
    let new = |schemes: Value, elsewhere: Value| long(schemes, json!([{"admin": []}]), elsewhere);
    let renamed = new(json!({"admin": bearer("a")}), json!([]));
    let others = [
        // Another scheme.
        new(
            json!({"admin": bearer("a"), "user": bearer("a")}),
            json!([]),
        ),
        // Perhaps renamed, for three reasons that JSON tells apart.
        new(json!({"admin": bearer("b")}), json!([])),
        new(json!({"admin": bearer("c")}), json!([])),
        new(json!({"admin": bearer("a"), "k": bearer("a")}), json!([])),
        new(json!({"admin": bearer("a")}), json!([{"user": []}])),
    ];
    let mut seen = vec![hash(&old(json!([])), &renamed)];
    assert_eq!(seen[0].0, Severity::NonBreaking);
    seen.extend(others.iter().map(|new| hash(&old(json!([])), new)));
    seen.push(hash(&old(json!([{"admin": []}])), &renamed));
    let levels: Vec<Severity> = seen.iter().map(|(level, _)| *level).collect();
    assert_eq!(levels[1], Severity::Breaking);
    assert!(levels[2..].iter().all(|level| *level == Severity::Review));
    for (at, (_, hashed)) in seen.iter().enumerate() {
        assert!(seen[..at].iter().all(|(_, other)| other != hashed), "{at}");
    }

    // The definitions, understood or not.
    let old = old(json!([]));
    let define = |definition: Value| {
        long(
            json!({"user": definition}),
            json!([{"user": ["r"]}]),
            json!([]),
        )
    };
    let key = |name: Value| define(json!({"type": "apiKey", "in": "header", "name": name}));
    let list = hash(&old, &key(json!(["X"])));
    let text = hash(&old, &key(json!("[\"X\"]")));
    let other = hash(&old, &key(json!("Y")));
    assert_eq!(
        [list.0, text.0, other.0],
        [Severity::Review, Severity::Breaking, Severity::Breaking]
    );
    assert!(list.1 != text.1 && text.1 != other.1 && list.1 != other.1);
}

/// The hash is part of change IDs, which accept files keep. Whatever goes into
/// it, a new formula gives every long change a new ID.
#[test]
fn hashed_details_keep_their_hash() {
    let key = |name: &str, note: &str| json!({"type": "apiKey", "in": "header", "name": name, "x-note": note});
    let side = |names: [&str; 3], note: &str, unreadable: &str, scope: &str| {
        let [renamed, noted, used] = names;
        let mut schemes = json!({
            renamed: key("A", ""), noted: key("B", note), used: key("C", ""),
            "unreadable": {"type": "http", "scheme": [unreadable]}
        });
        let mut all = json!({renamed: [scope], noted: [], used: [], "unreadable": []});
        for i in 0..16 {
            schemes[format!("s{i}")] = json!({"type": "mutualTLS"});
            all[format!("s{i}")] = json!([]);
        }
        let mut spec = document(schemes, json!(null), json!([all]));
        spec["paths"]["/y"] = json!({"get": {"security": [{"new3": []}], "responses": {}}});
        spec
    };
    let old = side(["old1", "old2", "old3"], "a", "x", "r");
    let new = side(["new1", "new2", "new3"], "b", "y", "w");
    let mut found = changes(&old, &new);
    found.retain(|change| change.endpoint.path == "/x");
    let ChangeKind::SecurityChanged { change, .. } = &found[0].kind else {
        panic!("{found:?}");
    };
    let text = super::describe_security_change(change, &|text| text.to_string());
    assert!(text.contains("renamed: new1 is old1; perhaps renamed: old2 → new2 (x-note a → b) and old3 → new3 (the old spec uses new3 too)"), "{text}");
    let details = json!(super::json::json_kind_and_details(&found[0].kind).1);
    assert_eq!(
        details["schemes"],
        json!({"count": 23, "sha256": "3dfe15c05bad534591442e24a7200323f1ea4250f9d96a38417c6889c041d007"})
    );
}

/// What is not understood is compared as it is written, and says so in the
/// details.
#[test]
fn a_value_of_another_type_is_not_its_text() {
    let side = |scheme: Value| document(json!({"s": scheme}), json!(null), json!([{"s": []}]));
    let flow = |url: Value| json!({"type": "oauth2", "flows": {"password": {"tokenUrl": url}}});
    for (row, old, field) in [
        (
            "name",
            json!({"type": "apiKey", "in": "query", "name": "X"}),
            "name",
        ),
        (
            "in",
            json!({"type": "apiKey", "in": "query", "name": "X"}),
            "in",
        ),
        (
            "scheme",
            json!({"type": "http", "scheme": "basic"}),
            "scheme",
        ),
        ("type", json!({"type": "http", "scheme": "basic"}), "type"),
    ] {
        let with = |value: Value| {
            let mut new = old.clone();
            new[field] = value;
            side(new)
        };
        let old = side(old.clone());
        let list = with(json!(["X"]));
        let text = with(json!("[\"X\"]"));
        assert_eq!(verdict(&old, &list), REVIEW, "{row}");
        assert_eq!(
            details(&old, &list)["schemes"][0]["not_understood"],
            json!(["after"])
        );
        assert_ne!(details(&old, &list), details(&old, &text), "{row}");
        assert_eq!(verdict(&list, &text), REVIEW, "{row}");
        assert_eq!(verdict(&list, &list), None, "{row}");
        assert_eq!(verdict(&list, &with(json!(["Y"]))), REVIEW, "{row}");
    }
    let understood = details(
        &side(json!({"type": "apiKey", "in": "query", "name": "X"})),
        &side(json!({"type": "apiKey", "in": "query", "name": "[\"X\"]"})),
    );
    assert_eq!(understood["schemes"][0].get("not_understood"), None);

    // The same for a URL of a flow, and for a whole definition of Swagger 2.
    let (list, text) = (flow(json!(["u"])), flow(json!("[\"u\"]")));
    assert_eq!(verdict(&side(list.clone()), &side(text.clone())), REVIEW);
    let old = side(flow(json!("t")));
    assert_ne!(details(&old, &side(list)), details(&old, &side(text)));
    let swagger = |definition: Value| {
        json!({
            "swagger": "2.0", "info": {"title": "T", "version": "1"},
            "securityDefinitions": {"s": definition},
            "paths": {"/x": {"get": {"security": [{"s": []}], "responses": {}}}}
        })
    };
    assert_eq!(verdict(&swagger(json!("a")), &swagger(json!("b"))), REVIEW);
    let one = swagger(json!({"type": "oauth2", "flow": ["password"], "tokenUrl": "t"}));
    let other = swagger(json!({"type": "oauth2", "flow": ["implicit"], "tokenUrl": "t"}));
    assert_eq!(verdict(&one, &other), REVIEW);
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

    // To anywhere in the document.
    let elsewhere = |scheme: Value| {
        let mut spec = side(json!({"s": {"$ref": "#/x-auth/0/a%20b~1c"}}));
        spec["x-auth"] = json!([{"a b/c": scheme}]);
        spec
    };
    assert_eq!(verdict(&inline, &elsewhere(key.clone())), None);
    assert_eq!(
        verdict(&elsewhere(key.clone()), &elsewhere(bearer())),
        BREAKING
    );

    // The map of the document's version counts.
    let mut both = inline.clone();
    both["securityDefinitions"] = json!({"s": bearer()});
    assert_eq!(verdict(&inline, &both), None);
    let mut changed = both.clone();
    changed["components"]["securitySchemes"]["s"] = json!({"type": "mutualTLS"});
    assert_eq!(verdict(&both, &changed), BREAKING);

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

/// Fields beside any `$ref` on the way tell renames apart, the nearest first.
#[test]
fn fields_beside_every_reference_tell_renames_apart() {
    let side = |name: &str, first: Value, second: Value| {
        let mut schemes = json!({"end": bearer()});
        let reference = |to: &str, beside: Value| {
            let mut written = beside;
            written["$ref"] = json!(format!("#/components/securitySchemes/{to}"));
            written
        };
        schemes[name] = reference("middle", first);
        // Not a name of its own that could have been renamed.
        schemes["middle"] = reference("end", second);
        let mut spec = document(schemes, json!(null), json!([{name: []}]));
        spec["paths"]["/y"] = json!({"get": {
            "security": [{"middle": [], "end": []}], "responses": {}
        }});
        spec
    };
    let none = || json!({});
    let note = |text: &str| json!({"x-note": text});
    let old = |first: Value, second: Value| side("a", first, second);
    let new = |first: Value, second: Value| side("b", first, second);
    assert_eq!(verdict(&old(none(), none()), &new(none(), none())), None);
    for (row, old, new, expected) in [
        (
            "beside the first",
            (note("1"), none()),
            (note("2"), none()),
            REVIEW,
        ),
        (
            "beside the second",
            (none(), note("1")),
            (none(), note("2")),
            REVIEW,
        ),
        (
            "only on one side",
            (none(), note("1")),
            (none(), none()),
            REVIEW,
        ),
        (
            "the first covers the second",
            (note("1"), note("2")),
            (note("1"), note("3")),
            None,
        ),
        (
            "either place",
            (note("1"), none()),
            (none(), note("1")),
            None,
        ),
    ] {
        let (old, new) = (side("a", old.0, old.1), side("b", new.0, new.1));
        assert_eq!(verdict(&old, &new), expected, "{row}");
    }
}

/// Two operations that end up with one requirement and came from different
/// ones, and the other way round.
#[test]
fn operations_that_share_one_side_are_compared_by_themselves() {
    let side = |securities: [Value; 3]| {
        let mut spec = document(schemes(), json!([{"user": []}]), json!(null));
        for (path, security) in ["/a", "/b", "/c"].into_iter().zip(securities) {
            spec["paths"][path] = json!({"get": {"security": security, "responses": {}}});
        }
        spec["paths"].as_object_mut().unwrap().shift_remove("/x");
        spec
    };
    let key = || json!([{"key": []}]);
    let one = side([key(), json!([]), json!([{"key": []}, {"user": []}])]);
    let other = side([key(), key(), key()]);
    let found = |old: &Value, new: &Value| -> Vec<(String, Severity)> {
        let changes = changes(old, new);
        let of = |change: &super::Change| (change.endpoint.path.clone(), severity(change));
        changes.iter().map(of).collect()
    };
    let paths = |first, second| vec![("/b".to_string(), first), ("/c".to_string(), second)];
    assert_eq!(
        found(&one, &other),
        paths(Severity::Breaking, Severity::Breaking)
    );
    assert_eq!(
        found(&other, &one),
        paths(Severity::NonBreaking, Severity::NonBreaking)
    );
}

/// A name that a requirement uses is taken, though nothing declares it.
#[test]
fn a_name_in_use_is_not_a_rename() {
    let side = |declared: &str, securities: [&str; 2], inherited: Value| {
        let mut spec = document(json!({declared: bearer()}), inherited, json!(null));
        for (path, name) in ["/p0", "/p1"].into_iter().zip(securities) {
            spec["paths"][path] = json!({"get": {"security": [{name: []}], "responses": {}}});
        }
        spec["paths"]["/x"]["get"]["security"] = json!([]);
        spec
    };
    let none = || json!(null);
    let levels = |old: &Value, new: &Value| -> Vec<(String, Severity)> {
        let changes = changes(old, new);
        let of = |change: &super::Change| (change.endpoint.path.clone(), severity(change));
        changes.iter().map(of).collect()
    };
    let review = |paths: &[&str]| -> Vec<(String, Severity)> {
        let paths = paths.iter();
        paths
            .map(|path| (path.to_string(), Severity::Review))
            .collect()
    };
    let renamed = side("admin", ["admin", "admin"], none());
    // The old document has a scheme `admin` that it does not describe.
    let mixed = side("user", ["user", "admin"], none());
    assert_eq!(levels(&mixed, &renamed), review(&["/p0", "/p1"]));
    assert_eq!(levels(&renamed, &mixed), review(&["/p0", "/p1"]));
    let user = side("user", ["user", "user"], none());
    assert_eq!(levels(&user, &renamed), []);
    // In the document's requirement, which no operation inherits.
    let inherited = side("user", ["user", "user"], json!([{"admin": []}]));
    assert_eq!(levels(&inherited, &renamed), review(&["/p0", "/p1"]));

    let entries = |old: &Value, new: &Value| {
        let found = changes(old, new);
        json!(super::json::json_kind_and_details(&found[0].kind).1)["schemes"].clone()
    };
    assert_eq!(
        entries(&mixed, &renamed),
        json!([
            {"name": "admin", "after": bearer(), "perhaps_renamed": true, "used_by_both": true},
            {"name": "user", "before": bearer(), "perhaps_renamed": true}
        ])
    );
    assert_eq!(
        entries(&renamed, &mixed),
        json!([
            {"name": "admin", "before": bearer(), "perhaps_renamed": true, "used_by_both": true},
            {"name": "user", "after": bearer(), "perhaps_renamed": true}
        ])
    );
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

    // The same two requirements, inherited (Review) and its own (Breaking).
    let more = json!([{"key": []}, {"user": []}]);
    let inherited = details(&inherits(key.clone()), &inherits(more.clone()));
    let mut its_own = details(&own(key), &own(more));
    assert_eq!(inherited["inherited"], true);
    assert_ne!(inherited, its_own);
    its_own["inherited"] = json!(true);
    assert_eq!(inherited, its_own);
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

/// Ten schemes of three flows each: 59,049 combinations.
fn many_flows() -> (Value, Value) {
    let flow = json!({"tokenUrl": "t", "scopes": {}});
    let flows = json!({"password": flow, "clientCredentials": flow, "implicit": flow});
    let names: Vec<String> = (0..10).map(|i| format!("s{i}")).collect();
    let schemes: serde_json::Map<String, Value> = names
        .iter()
        .map(|name| (name.clone(), json!({"type": "oauth2", "flows": flows})))
        .collect();
    let all: serde_json::Map<String, Value> =
        names.iter().map(|name| (name.clone(), json!([]))).collect();
    (schemes.into(), all.into())
}

/// Past the limit nothing is compared, and a difference is refused both ways.
#[test]
fn requirements_past_the_limit_fail_closed() {
    let (schemes, all) = many_flows();
    let side = |security: Value| document(schemes.clone(), json!(null), security);
    let old = side(json!([all, {"s0": ["r"]}]));
    let new = side(json!([all]));
    assert_eq!(verdict(&old, &old), None);
    let found = changes(&new, &old);
    let ChangeKind::SecurityChanged { change, .. } = &found[0].kind else {
        panic!("{found:?}");
    };
    assert!(change.limited);
    assert_eq!(
        (change.old_callers, change.new_callers),
        (Acceptance::Refused, Acceptance::Refused)
    );
    assert_eq!(severity(&found[0]), Severity::Breaking);
    assert_eq!(details(&new, &old)["fail_closed"], "requirement_limit");

    // The worst verdict of a webhook that inherits the requirement.
    let inherits = |security: Value| webhook(document(schemes.clone(), security, json!(null)));
    let (many, more) = (json!([all]), json!([all, {"s0": ["r"]}]));
    let (many, more) = (inherits(many), inherits(more));
    assert_eq!(verdict(&many, &more), REVIEW);
    assert_eq!(details(&many, &more)["fail_closed"], "requirement_limit");

    // Nothing has to be compared when one side asks for nothing.
    let none = side(json!([]));
    assert_eq!(verdict(&old, &none), NON_BREAKING);
    assert_eq!(verdict(&none, &old), BREAKING);
    assert_eq!(details(&old, &none).get("fail_closed"), None);
    assert_eq!(details(&none, &old).get("fail_closed"), None);
    assert_eq!(
        verdict(&webhook(old.clone()), &webhook(none.clone())),
        BREAKING
    );
    assert_eq!(verdict(&webhook(none), &webhook(old)), NON_BREAKING);
}

#[test]
fn the_limit_is_512_schemes_and_scopes() {
    // One scheme and one scope each, and one more scheme.
    let side = |alternatives: usize, more: bool| {
        let mut security: Vec<Value> = (0..alternatives)
            .map(|i| json!({"oauth": [format!("s{i}")]}))
            .collect();
        security.extend(more.then(|| json!({"key": []})));
        document(schemes(), json!(null), security.into())
    };
    let limited = |old: &Value, new: &Value| details(old, new).get("fail_closed").is_some();
    let (below, at, past) = (side(255, false), side(256, false), side(256, true));
    assert_eq!(verdict(&below, &at), NON_BREAKING);
    assert!(!limited(&below, &at) && !limited(&at, &below));
    assert_eq!(verdict(&at, &past), BREAKING);
    assert!(limited(&at, &past) && limited(&past, &at));
}

/// What a document repeats is kept once, however many operations inherit it and
/// however many references name it.
#[test]
fn shared_requirements_and_definitions_are_kept_once() {
    let side = |url: &str| {
        let mut schemes = serde_json::Map::new();
        schemes.insert(
            "big".into(),
            json!({"type": "openIdConnect", "openIdConnectUrl": format!("{}{url}", "u".repeat(40_000))}),
        );
        let names: Vec<String> = (0..200).map(|i| format!("s{i}")).collect();
        for name in &names {
            schemes.insert(
                name.clone(),
                json!({"$ref": "#/components/securitySchemes/big"}),
            );
        }
        let security: Vec<Value> = names.iter().map(|name| json!({name: []})).collect();
        let mut spec = document(schemes.into(), security.into(), json!(null));
        spec["paths"]["/y"] = spec["paths"]["/x"].clone();
        let own = json!([{"s1": []}, {"s2": []}]);
        spec["paths"]["/z"] = json!({"get": {"security": own, "responses": {}}});
        spec["paths"]["/zz"] = spec["paths"]["/z"].clone();
        spec
    };
    let (old, new) = (side("a"), side("b"));
    let parsed = crate::parse_openapi_bytes(&serde_json::to_vec(&old).unwrap(), "json", None);
    let definitions = parsed.unwrap().security_definitions;
    assert!(
        definitions
            .values()
            .all(|it| std::sync::Arc::ptr_eq(&it.definition, &definitions["big"].definition))
    );

    let found = changes(&old, &new);
    let shared: Vec<_> = found
        .iter()
        .map(|change| match &change.kind {
            ChangeKind::SecurityChanged { change, .. } => change,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(shared.len(), 4);
    assert!(std::sync::Arc::ptr_eq(shared[0], shared[1]));
    assert!(std::sync::Arc::ptr_eq(shared[2], shared[3]));

    let text = |change: &super::Change| {
        json!(super::json::json_kind_and_details(&change.kind).1).to_string()
    };
    assert!(text(&found[0]).len() < 2_100, "{}", text(&found[0]).len());
    assert!(text(&found[0]).contains(r#""schemes":{"count":200,"sha256":""#));
    // Two long definitions on either side are past the limit, one is not.
    assert!(text(&found[2]).contains(r#""schemes":{"count":2,"sha256":""#));
    let security = json!([{"s1": []}]);
    let [old, new] = [old, new].map(|mut side| {
        side["paths"]["/z"]["get"]["security"] = security.clone();
        side
    });
    let own = text(&changes(&old, &new)[2]);
    assert!(own.len() < 1_100, "{}", own.len());
    assert!(own.contains("uuu… (40001 characters, sha256 "), "{own}");
}

/// However a requirement is written, a change of it has the same details.
#[test]
fn details_hold_the_normalized_requirement() {
    let side = |security: Value| document(schemes(), json!(null), security);
    let new = side(json!([]));
    let short = details(&side(json!([{"key": []}, {"oauth": ["r", "w"]}])), &new);
    let long = json!([
        {"oauth": ["w", "r", "w"]}, {"oauth": ["r", "w", "x"]}, {"key": []},
        {"key": ["r"]}, {"key": [], "basic": []}, {"key": []}
    ]);
    assert_eq!(details(&side(long), &new), short);
    assert_eq!(short["before"], json!([{"key": []}, {"oauth": ["r", "w"]}]));
}

/// A shortened text or list still tells two values apart.
#[test]
fn long_details_are_shortened_without_collisions() {
    let long = "s".repeat(5_000);
    let side = |scopes: Vec<String>| document(schemes(), json!(null), json!([{"oauth": scopes}]));
    let open = document(schemes(), json!(null), json!([]));
    let one = details(&open, &side(vec![format!("{long}a")]));
    let other = details(&open, &side(vec![format!("{long}b")]));
    assert_ne!(one, other);
    let scope = one["after"][0]["oauth"][0].as_str().unwrap().to_string();
    assert!(scope.starts_with("sss") && scope.contains("… (5001 characters, sha256 "));
    let whole = "ä".repeat(200);
    let kept = details(&open, &side(vec![whole.clone()]));
    assert_eq!(kept["after"][0]["oauth"][0], whole);
    let cut = details(&open, &side(vec![format!("{whole}b")]));
    let cut = cut["after"][0]["oauth"][0].as_str().unwrap().to_string();
    assert!(
        cut.starts_with(&format!("{whole}… (201 characters, sha256 ")),
        "{cut}"
    );
    // A scope that is written like a shortened one is not that one.
    assert_ne!(one, details(&open, &side(vec![scope])));

    let many = |last: &str| {
        let mut scopes: Vec<String> = (0..400).map(|i| format!("scope{i}")).collect();
        scopes.push(last.into());
        details(&open, &side(scopes))
    };
    assert_ne!(many("x")["after"], many("y")["after"]);
    assert_eq!(many("x")["after"]["count"], 1);
    assert_eq!(many("x")["before"], json!([]));
}

/// YAML reads an unquoted value as a number or a boolean.
#[test]
fn scalars_count_as_their_text() {
    let key = |name: Value| {
        let schemes = json!({"s": {"type": "apiKey", "in": "header", "name": name}});
        document(schemes, json!(null), json!([{"s": []}]))
    };
    assert_eq!(verdict(&key(json!(1)), &key(json!(2))), BREAKING);
    assert_eq!(verdict(&key(json!(true)), &key(json!(false))), BREAKING);
    assert_eq!(verdict(&key(json!(1)), &key(json!("1"))), None);
    let token = |url: Value| {
        let flows = json!({"password": {"tokenUrl": url, "scopes": {}}});
        let schemes = json!({"s": {"type": "oauth2", "flows": flows}});
        document(schemes, json!(null), json!([{"s": []}]))
    };
    assert_eq!(verdict(&token(json!(1)), &token(json!(2))), REVIEW);
}

/// A flow that is no object leaves the scheme open, and `x-` fields beside the
/// flows are no flows.
#[test]
fn malformed_flows_and_extensions() {
    let side = |flows: Value| {
        let schemes = json!({"s": {"type": "oauth2", "flows": flows}});
        document(schemes, json!(null), json!([{"s": []}]))
    };
    let flow = json!({"tokenUrl": "t", "scopes": {}});
    let good = side(json!({"password": flow}));
    for bad in [json!("t"), json!(null), json!(5), json!([])] {
        let bad = side(json!({"password": flow, "implicit": bad}));
        assert_eq!(verdict(&good, &bad), REVIEW);
        assert_eq!(verdict(&bad, &good), REVIEW);
        assert_eq!(verdict(&bad, &bad), None);
    }
    let text = |text: &str| side(json!({"password": text}));
    assert_eq!(verdict(&text("a"), &text("b")), REVIEW);
    assert_eq!(verdict(&side(json!("a")), &side(json!("b"))), REVIEW);

    let extended = side(json!({"password": flow, "x-flow": flow, "x-note": "n"}));
    assert_eq!(verdict(&good, &extended), None);
    assert_eq!(verdict(&extended, &good), None);
}
