//! Tests of what documents alone do not show: the assignment against all of
//! them, and how much work the comparison and the reports take.

use serde_json::{Value, json};

use super::text::excerpt;
use super::*;
use crate::diff::diff;
use crate::diff::json::json_kind_and_details;

/// A small generator (xorshift), so that the cases are the same on every run.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }
}

/// Whether `needs` can be given different members of `sent` that may meet them,
/// by trying them all.
fn some_assignment(sent: &[Sent<'_>], needs: &[Need<'_>], taken: &mut Vec<usize>) -> bool {
    let Some((need, rest)) = needs.split_first() else {
        return true;
    };
    (0..sent.len()).any(|at| {
        if taken.contains(&at) || need.met_by(&sent[at]) == Acceptance::Refused {
            return false;
        }
        taken.push(at);
        let found = some_assignment(sent, rest, taken);
        taken.pop();
        found
    })
}

/// An alternative is out of reach exactly when no one-to-one choice of the
/// schemes that a caller holds may meet it, whatever the names, the possible
/// renames, the definitions and the scopes are.
#[test]
fn an_alternative_needs_a_scheme_for_each_of_its_own() {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let key = |name: &str| Credential::ApiKey {
        location: "header".into(),
        name: name.into(),
    };
    let unknown = Credential::Unknown { definition: None };
    // Of the names, `k` and `l` stand for themselves, the others may be renames
    // in two groups. Undeclared ones may be met by any credential.
    let old_names = ["a", "b", "c", "d", "e", "k", "l"];
    let new_names = ["m", "n", "o", "p", "q", "k", "l"];
    let group = |index: usize| (index < 5).then_some(Rename::Unclear(index / 3));
    let credentials = [vec![key("0")], vec![key("1")], vec![unknown]];
    let credential = |index: usize| match index {
        0..=4 => index / 3,
        _ => 2,
    };
    let scopes: Vec<Vec<String>> = (0..8)
        .map(|bits| {
            let all = ["r", "s", "t"].iter().enumerate();
            let some = all.filter(|(bit, _)| bits & (1 << bit) != 0);
            some.map(|(_, scope)| scope.to_string()).collect()
        })
        .collect();
    let mut assignment = Assignment::default();
    let mut seen = [0; 3];
    for _ in 0..20_000 {
        let mut pick = |most: usize| {
            let mut left: Vec<usize> = (0..old_names.len()).collect();
            let picked = (0..=random.below(most)).map(|_| {
                let at = left.swap_remove(random.below(left.len()));
                (at, random.below(8) | random.below(8))
            });
            picked.collect::<Vec<_>>()
        };
        let sent: Vec<Sent<'_>> = pick(5)
            .into_iter()
            .map(|(at, all)| Sent {
                name: Name {
                    text: old_names[at],
                    rename: group(at),
                },
                credential: &credentials[credential(at)][0],
                scopes: &scopes[all],
            })
            .collect();
        let needs: Vec<Need<'_>> = pick(5)
            .into_iter()
            .map(|(at, some)| Need {
                name: Name {
                    text: new_names[at],
                    rename: group(at),
                },
                credentials: &credentials[credential(at)],
                scopes: &scopes[some & 5],
            })
            .collect();
        let expected = some_assignment(&sent, &needs, &mut Vec::new());
        let found = assignment.exists(&sent, &needs);
        assert_eq!(found, expected, "{sent:?}\n{needs:?}");
        let each = needs
            .iter()
            .all(|need| best(&sent, |sent| need.met_by(sent)) != Acceptance::Refused);
        seen[usize::from(each) + usize::from(expected)] += 1;
        let fares = fare(std::slice::from_ref(&sent), std::slice::from_ref(&needs));
        assert_eq!(fares != Acceptance::Refused, expected);
    }
    // Refused, refused only because one scheme would have to be two, and not.
    assert!(seen.iter().all(|&cases| cases > 300), "{seen:?}");
}

/// A document of `count` operations, with their own requirements if `own` gives
/// them.
fn document(schemes: Value, inherited: Value, count: usize, own: impl Fn(usize) -> Value) -> Value {
    let paths: Map<String, Value> = (0..count)
        .map(|i| {
            let mut operation = json!({"responses": {}});
            let own = own(i);
            if !own.is_null() {
                operation["security"] = own;
            }
            (format!("/p{i}"), json!({"get": operation}))
        })
        .collect();
    json!({
        "openapi": "3.1.0", "info": {"title": "T", "version": "1"},
        "components": {"securitySchemes": schemes}, "security": inherited, "paths": paths
    })
}

/// The steps that comparing two documents and writing every report takes, and
/// the bytes of details and text that come out for one change.
fn cost(old: &Value, new: &Value) -> (usize, usize) {
    let [old, new] = [old, new].map(|spec| {
        crate::parse_openapi_bytes(&serde_json::to_vec(spec).unwrap(), "json", None).unwrap()
    });
    details::WORK.set(0);
    let found = diff(&old, &new).changes;
    assert!(found.len() > 100, "{}", found.len());
    let mut most = 0;
    for change in &found {
        let details = json!(json_kind_and_details(&change.kind).1).to_string();
        let ChangeKind::SecurityChanged { change, .. } = &change.kind else {
            panic!("{change:?}");
        };
        let text = describe_security_change(change, &|text| format!("`{text}`"));
        most = most.max(details.len() + text.len());
    }
    (details::WORK.get(), most)
}

/// `count` schemes `<prefix>0`, `<prefix>1`, ... as `definition` has them.
fn declared(prefix: &str, count: usize, definition: impl Fn(usize) -> Value) -> Value {
    let schemes = (0..count).map(|i| (format!("{prefix}{i}"), definition(i)));
    Value::Object(schemes.collect())
}

/// Any one of `count` schemes.
fn any_of(prefix: &str, count: usize) -> Value {
    (0..count)
        .map(|i| json!({format!("{prefix}{i}"): []}))
        .collect()
}

/// Twice the schemes and twice the operations take about twice the work, not
/// four times, wherever the many schemes are written.
#[test]
fn work_grows_with_the_documents_not_with_their_product() {
    /// The old document's schemes and requirement, the new document's schemes,
    /// and what each of its operations asks for.
    type Shape = fn(usize) -> (Value, Value, Value, fn(usize) -> Value);
    fn bearer(_: usize) -> Value {
        json!({"type": "http", "scheme": "bearer"})
    }
    fn key(i: usize) -> Value {
        json!({"type": "apiKey", "in": "header", "name": format!("K{i}")})
    }
    let shapes: [(&str, Shape); 8] = [
        ("one alternative of many", |n| {
            let own = |i| json!([{format!("s{i}"): []}]);
            (json!({}), any_of("s", n), json!({}), own)
        }),
        ("another one", |n| {
            let own = |i| json!([{format!("t{i}"): []}]);
            (json!({}), any_of("s", n), json!({}), own)
        }),
        ("one scheme of an alternative of many", |n| {
            let all = declared("s", n, |_| json!([]));
            let own = |i| json!([{format!("s{i}"): []}]);
            (json!({}), json!([all]), json!({}), own)
        }),
        ("one scope of many", |n| {
            let scopes: Vec<String> = (0..n).map(|i| format!("s{i}")).collect();
            let own = |i| json!([{"s": [format!("s{i}")]}]);
            (json!({}), json!([{"s": scopes}]), json!({}), own)
        }),
        ("all perhaps renamed", |n| {
            let own = |i| json!([{format!("b{i}"): []}]);
            let [old, new] = ["a", "b"].map(|prefix| declared(prefix, n, bearer));
            (old, any_of("a", n), new, own)
        }),
        ("all renamed", |n| {
            let own = |i| json!([{format!("b{i}"): []}]);
            let [old, new] = ["a", "b"].map(|prefix| declared(prefix, n, key));
            (old, any_of("a", n), new, own)
        }),
        ("all perhaps renamed, one by one", |n| {
            let own = |i| json!([{format!("b{i}"): []}]);
            let [old, new] = ["a", "b"].map(|prefix| {
                declared(prefix, n, |i| {
                    let mut key = key(i);
                    key["x-prefix"] = prefix.into();
                    key
                })
            });
            (old, any_of("a", n), new, own)
        }),
        ("all redefined", |n| {
            let own = |i| json!([{format!("a{i}"): []}]);
            let new = declared("a", n, |i| key(i + 1));
            (declared("a", n, key), any_of("a", n), new, own)
        }),
    ];
    for (name, shape) in shapes {
        let costs = [600, 1_200].map(|count| {
            let (old, inherited, new, own) = shape(count);
            let old = document(old, inherited, count, |_| Value::Null);
            let new = document(new, json!([]), count, own);
            [cost(&old, &new), cost(&new, &old)]
        });
        for (small, large) in costs[0].iter().zip(&costs[1]) {
            assert!(small.0 > 600, "{name}: {small:?}");
            assert!(large.0 < 3 * small.0, "{name}: {small:?} → {large:?}");
            assert!(large.1 < 4_000, "{name}: {large:?}");
        }
    }
}

/// Thousands of references to one large definition are read, and compared, as
/// one.
#[test]
fn references_share_how_their_definition_changed() {
    let side = |url: &str| {
        let flows = json!({"password": {"tokenUrl": url}});
        let mut schemes = declared(
            "s",
            50,
            |_| json!({"$ref": "#/components/securitySchemes/end"}),
        );
        schemes["end"] = json!({"type": "oauth2", "flows": flows});
        let spec = document(schemes, any_of("s", 50), 1, |_| Value::Null);
        crate::parse_openapi_bytes(&serde_json::to_vec(&spec).unwrap(), "json", None).unwrap()
    };
    let (old, new) = (side("a"), side("b"));
    let sides = Sides::new(&old, &new);
    assert_eq!(sides.redefined.len(), 51);
    let end = &sides.redefined["end"];
    assert!(sides.redefined.values().all(|it| Arc::ptr_eq(it, end)));
}

/// Two references to one definition can lead to two in the other document,
/// whichever of the documents that is.
#[test]
fn references_that_part_do_not_share_a_change() {
    let side = |urls: [&str; 2], ends: [&str; 2]| {
        let named = |end: &str| json!({"$ref": format!("#/components/securitySchemes/{end}")});
        let end = |url: &str| json!({"type": "oauth2", "flows": {"password": {"tokenUrl": url}}});
        let schemes = json!({
            "a": named(ends[0]), "b": named(ends[1]), "end": end(urls[0]), "other": end(urls[1])
        });
        let spec = document(schemes, any_of("a", 1), 1, |_| Value::Null);
        crate::parse_openapi_bytes(&serde_json::to_vec(&spec).unwrap(), "json", None).unwrap()
    };
    let one = side(["1", "1"], ["end", "end"]);
    let two = side(["2", "3"], ["end", "other"]);
    for (old, new) in [(&one, &two), (&two, &one)] {
        let sides = Sides::new(old, new);
        let changed = |name: &str| format!("{:?}", sides.redefined[name]);
        assert!(changed("a").contains("\"2\"") && !changed("a").contains("\"3\""));
        assert!(changed("b").contains("\"3\"") && !changed("b").contains("\"2\""));
    }
}

/// A long text is shown around each place where it is unlike another one.
#[test]
fn excerpts_show_where_a_text_differs() {
    let long = |end: &str| format!("https://api.example.com/{}{end}", "a".repeat(80));
    assert_eq!(excerpt("short", &[3]), "short");
    assert_eq!(
        excerpt(&long(".read"), &[105]),
        format!("…{}.read", "a".repeat(19))
    );
    // No place: the start.
    assert!(excerpt(&long(".read"), &[0]).starts_with("https://api.example.com/aaa"));
    // Two places far apart.
    let text = format!(
        "{}X{}Y{}",
        "a".repeat(200),
        "b".repeat(200),
        "c".repeat(200)
    );
    let shown = excerpt(&text, &[401, 200]);
    assert!(shown.contains('X') && shown.contains('Y'), "{shown}");
    assert!(shown.chars().count() <= 100, "{shown}");
    // Every place of a text of wide characters is a boundary of theirs.
    let wide = "ä".repeat(150);
    assert!(excerpt(&format!("{wide}x"), &[300]).ends_with("äx"));
}
