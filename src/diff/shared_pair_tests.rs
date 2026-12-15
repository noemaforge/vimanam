
use super::*;

/// Every use comparing the same schema pair shares one walk (#196): a
/// request and its response, each media type (#154), each endpoint.
/// Without the memo in `Components::compare` this makes one walk per use.
#[test]
fn uses_comparing_one_pair_share_one_walk() {
    let (old, new) = shared_pair::specs(4, 3);
    let resolver = PairResolver::for_docs(&old, &new);
    let diff = diff_with_resolver(&old, &new, EndpointMatching::Exact, &resolver);
    assert_eq!(resolver.walks.get(), 1, "one walk for 24 uses of one pair");

    // Each use still gets the whole comparison, the same records.
    let per_use = |path: &str, response: bool, media: &str| -> Vec<(String, Severity)> {
        diff.changes
            .iter()
            .filter(|change| change.endpoint.path == path)
            .filter_map(|change| match &change.kind {
                ChangeKind::RequestSchemaChanged {
                    change: value,
                    media_type,
                    ..
                } if !response && media_type.as_deref() == Some(media) => {
                    Some((value.pointer.clone(), severity(change)))
                }
                ChangeKind::ResponseSchemaChanged {
                    change: value,
                    media_type,
                    ..
                } if response && media_type.as_deref() == Some(media) => {
                    Some((value.pointer.clone(), severity(change)))
                }
                _ => None,
            })
            .collect()
    };
    let first = per_use("/x0", false, "application/json");
    assert!(first.len() >= 2, "the pair differs: {first:?}");
    for path in ["/x0", "/x1", "/x2", "/x3"] {
        for response in [false, true] {
            for media in ["application/json", "application/xml", "text/plain"] {
                assert_eq!(per_use(path, response, media), first, "{path} {media}");
            }
        }
    }
}

/// Different pairs are still each walked: the memo keys on the pair.
#[test]
fn different_pairs_are_walked_separately() {
    let (old, mut new) = shared_pair::specs(2, 1);
    // One endpoint's new body gains a keyword, so its pair differs.
    let body = new.endpoints[1]
        .parameters
        .iter_mut()
        .find(|parameter| parameter.parameter_in == "body")
        .and_then(|parameter| parameter.schema.as_mut())
        .expect("body schema");
    body.extensions.insert("maxProperties".into(), 3.into());
    let resolver = PairResolver::for_docs(&old, &new);
    let diff = diff_with_resolver(&old, &new, EndpointMatching::Exact, &resolver);
    assert_eq!(resolver.walks.get(), 2);
    assert!(diff.changes.iter().any(|change| matches!(
        &change.kind,
        ChangeKind::RequestSchemaChanged { change, .. } if change.pointer == "/maxProperties"
    )));
}
