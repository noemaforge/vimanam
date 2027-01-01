//! `$ref` handling for `diff` (#152, #181).
//!
//! `diff` compares schemas with references as edges:
//! [`PairResolver::localize`] rewrites an old/new pair so that positions where
//! both sides reference a component become edges (compared once per pair by
//! `diff::components`) and a reference met by an inline object is expanded in
//! place, one hop at a time. Fully inlining every reference (the semantics
//! before #181, still available to tests as [`DocResolver::resolve`]) reported
//! a change under a cross-linked cycle once per reference path, which on
//! Stripe meant millions of rows.
//!
//! - each component `Schema` is converted to a `Value` once per document;
//! - [`PairResolver::values_equal`] proves, without resolving anything, that
//!   two schemas resolve to identical values, so unchanged operations skip
//!   comparison entirely, and [`PairResolver::is_stable`] does the same for a
//!   component paired with itself;
//! - [`DocResolver::resolve_shallow`] resolves only the top few JSON levels for
//!   readers (pagination inference) that never look deeper.
//!
//! Expansions inside a walk are deliberately not memoized: the result is an
//! owned tree, so a cache hit still clones the whole subtree, and on OpenAI's
//! spec that made the diff slower and ~40% larger in memory. Whole walks are
//! (#196): `diff::components::Components` and the v2 deprecation pass keep
//! one result per (old, new) schema pair, so the many uses that compare the
//! same pair (a request and its response, each media type, each endpoint
//! sharing a body) share one walk and one [`EXPANSION_BUDGET`].

mod certify;
mod doc;
mod inspect;
mod overlay;
mod pagination;
mod pair;
mod refname;
mod walk;

// `resolve` is compiled without the `openapi` feature as well, where nothing
// reaches these re-exports (lib.rs allows the dead code for that build).
#[cfg_attr(not(feature = "openapi"), allow(unused_imports))]
pub(crate) use doc::{DocResolver, Reading};
#[cfg_attr(not(feature = "openapi"), allow(unused_imports))]
pub(crate) use inspect::{schema_contains_ref, schema_json, schemas_identical, weight};
#[cfg_attr(not(feature = "openapi"), allow(unused_imports))]
pub(crate) use pair::{PairResolver, RefEdge};
#[cfg(all(test, feature = "openapi"))]
pub(crate) use refname::schema_key_role;
#[cfg_attr(not(feature = "openapi"), allow(unused_imports))]
pub(crate) use refname::{
    component_name, component_ref, is_idle, pointer_segments, pointer_text, reference_name,
};
#[cfg(test)]
use walk::ONE_BUCKET;
#[cfg_attr(not(feature = "openapi"), allow(unused_imports))]
pub(crate) use walk::{ClosedRegions, DiffInlined, Regions, RootUnion};

/// Maximum number of `$ref` expansions on one chain in
/// [`DocResolver::resolve`]. Termination is already guaranteed by the cycle
/// guard (the expansion stack), so this is purely a size guard against a spec
/// whose acyclic reference chains are absurdly long; plain object and array
/// nesting does not count towards it. Deliberately far above the renderer's
/// nesting cap: the diff must see a change however deep it sits.
pub(crate) const MAX_RESOLVE_DEPTH: usize = 64;

/// One-sided expansions one [`PairResolver::localize`] walk may make (#187
/// review). Cutting where an expanded pair recurs bounds each chain, but not
/// the tree of chains: two reference cycles of lengths `a` and `b` facing
/// each other branch until the pair recurs, about `a·b` levels down, so the
/// walk is exponential in that. Past the budget a one-sided reference is
/// compared as written, which reports its `$ref` added or removed there, and
/// every change at and beneath it fails closed ([`FailClosed::ExpansionCut`]:
/// Review becomes Breaking), so a cut is never silent and never hides a
/// Breaking change from `--fail-on-breaking`. The largest walk on the real
/// specs measured needs far fewer (see `formal/README.md`); RefDiff.lean's
/// `expansionBudget` is the same number.
pub(crate) const EXPANSION_BUDGET: usize = 4096;

/// How much expanding the references of one side of one position outside the
/// schema grammar (`if`, `$defs`, a `const`, ...) may add, in JSON values
/// ([`inspect::weight`]). Cutting at a component already on the chain bounds
/// each chain but not their number: a dozen schemas that reference each other
/// have more simple paths between them than fit in memory. Past the limit the
/// position is not compared: unless both sides are provably the same, it is
/// reported as one change that fails closed ([`FailClosed::ExpansionCut`]), so
/// a cut never hides a change. What the spec itself writes at the position does
/// not count. RefDiff.lean's `inlineLimit` is the same number.
pub(crate) const INLINE_LIMIT: usize = 16_384;

/// Values added by inlining that count as one expansion
/// (`inlinedPerExpansion` in RefDiff.lean).
pub(crate) const INLINED_PER_EXPANSION: usize = 64;

/// What one walk may use: [`EXPANSION_BUDGET`] expansions, or as much inlining,
/// or a mix, so that many positions cannot add up to what one position may not
/// reach. Counted exactly: rounding each position down to whole expansions
/// would let small ones add up for free (`walkBudget`, `settleAll_bounded`).
pub(crate) const WALK_BUDGET: usize = EXPANSION_BUDGET * INLINED_PER_EXPANSION;

/// Values that inlining may add in all the walks of one diff together: every
/// schema has its own [`EXPANSION_BUDGET`], so without it a spec with many
/// tangled schemas would still need memory in proportion to their number. The
/// reference model has no such limit; it is far above what a spec reaches
/// whose changes are of any use as a list.
pub(crate) const DIFF_INLINE_LIMIT: usize = 1 << 21;

/// The same for what the report holds on to. A comparison lets go of what it
/// inlined, except for the values of the changes it found, and an `if` that is
/// gone is a change with everything inlined in it.
pub(crate) const DIFF_KEPT_LIMIT: usize = 1 << 18;

#[cfg(test)]
mod tests {
    use super::{DocResolver, MAX_RESOLVE_DEPTH, PairResolver};

    /// The proof as callers use it: `resolve_pair` declines to resolve.
    fn proven_equal(pair: &PairResolver, old: &Schema, new: &Schema) -> bool {
        pair.resolve_pair(old, new).is_none()
    }
    use crate::models::Schema;
    use indexmap::IndexMap;
    use serde_json::{Value, json};

    fn schemas(entries: &[(&str, Value)]) -> IndexMap<String, Schema> {
        entries
            .iter()
            .map(|(name, value)| {
                let schema = serde_json::from_value(value.clone()).expect("valid schema");
                ((*name).to_string(), schema)
            })
            .collect()
    }

    fn schema(value: Value) -> Schema {
        serde_json::from_value(value).expect("valid schema")
    }

    fn reference(name: &str) -> Value {
        json!({"$ref": format!("#/components/schemas/{name}")})
    }

    /// The key a local `$ref` names (#167): a component's bare decoded name
    /// when the remainder is one token, otherwise the decoded pointer text with
    /// its leading `/`, and `None` for a non-local reference. An unescaped `/`
    /// is a token separator, so `#/components/schemas/a/b` is a pointer and
    /// `a~1b` is the only spelling of the component named `a/b`.
    #[test]
    fn reference_name_keys_components_and_local_pointers() {
        use super::reference_name;
        let key = |reference: &str| reference_name(reference);
        assert_eq!(key("#/components/schemas/a").as_deref(), Some("a"));
        assert_eq!(key("#/definitions/a").as_deref(), Some("a"));
        // Escaped tokens decode; the escaped form is the component name.
        assert_eq!(key("#/components/schemas/a~1b").as_deref(), Some("a/b"));
        assert_eq!(key("#/definitions/a~01b").as_deref(), Some("a~1b"));
        // One token with no slash is a name, even when empty.
        assert_eq!(key("#/components/schemas/").as_deref(), Some(""));
        // Anything else local is a decoded pointer with its leading `/`.
        assert_eq!(
            key("#/components/schemas/A/$defs/B").as_deref(),
            Some("/components/schemas/A/$defs/B")
        );
        assert_eq!(key("#/$defs/X").as_deref(), Some("/$defs/X"));
        assert_eq!(key("#/$defs//$defs/").as_deref(), Some("/$defs//$defs/"));
        // Pointer keys are RFC 6901-encoded, so an escaped slash and a nested
        // token never collide (B-8).
        assert_eq!(key("#/$defs/a~1b").as_deref(), Some("/$defs/a~1b"));
        assert_eq!(key("#/$defs/a/b").as_deref(), Some("/$defs/a/b"));
        assert_ne!(key("#/$defs/a~1b"), key("#/$defs/a/b"));
        assert_eq!(key("#/$defs/a~0b").as_deref(), Some("/$defs/a~0b"));
        // The removed leniency: an unescaped slash is a separator.
        assert_eq!(
            key("#/components/schemas/a/b").as_deref(),
            Some("/components/schemas/a/b")
        );
        assert_eq!(key("#/foo").as_deref(), Some("/foo"));
        assert_eq!(
            key("#/components/schemas").as_deref(),
            Some("/components/schemas")
        );
        // A non-local reference names nothing.
        assert_eq!(key("other.json#/X"), None);
        assert_eq!(key("https://example.com/s.json#/X"), None);
        assert_eq!(key(""), None);
    }

    /// A -> B -> C, plus a self-referential Node and an unrelated Other.
    fn graph(c_type: &str) -> IndexMap<String, Schema> {
        schemas(&[
            (
                "A",
                json!({"type": "object", "properties": {"b": reference("B")}}),
            ),
            ("B", json!({"type": "array", "items": reference("C")})),
            ("C", json!({"type": c_type})),
            (
                "Node",
                json!({"type": "object", "properties": {"next": reference("Node")}}),
            ),
            ("Other", json!({"type": "string"})),
        ])
    }

    #[test]
    fn proof_proves_unchanged_closures_equal() {
        let (old, new) = (graph("string"), graph("string"));
        let pair = PairResolver::new(&old, &new);
        for root in [
            reference("A"),
            reference("Node"),
            json!({"type": "integer"}),
        ] {
            assert!(proven_equal(&pair, &schema(root.clone()), &schema(root)));
        }
        // A reference that resolves on neither side stays literal on both.
        let dangling = schema(reference("Missing"));
        assert!(proven_equal(&pair, &dangling, &dangling));
    }

    #[test]
    fn proof_rejects_a_transitively_changed_reference() {
        let (old, new) = (graph("string"), graph("integer"));
        let pair = PairResolver::new(&old, &new);
        assert!(!proven_equal(
            &pair,
            &schema(reference("A")),
            &schema(reference("A"))
        ));
        assert!(!proven_equal(
            &pair,
            &schema(reference("B")),
            &schema(reference("B"))
        ));
        // Components that cannot reach C are still provably equal.
        assert!(proven_equal(
            &pair,
            &schema(reference("Node")),
            &schema(reference("Node"))
        ));
        assert!(proven_equal(
            &pair,
            &schema(reference("Other")),
            &schema(reference("Other"))
        ));
        // And the proof only ever claims equality the resolver confirms.
        let resolved = |resolver: &DocResolver| resolver.resolve(&schema(reference("A")));
        assert_ne!(resolved(&pair.old), resolved(&pair.new));
    }

    #[test]
    fn proof_rejects_differing_roots_and_one_sided_components() {
        let old = graph("string");
        let mut new = graph("string");
        new.shift_remove("Other");
        let pair = PairResolver::new(&old, &new);
        assert!(!proven_equal(
            &pair,
            &schema(reference("Other")),
            &schema(reference("Other"))
        ));
        assert!(!proven_equal(
            &pair,
            &schema(json!({"type": "string"})),
            &schema(json!({"type": "integer"}))
        ));
    }

    #[test]
    fn proof_propagates_changes_around_cycles() {
        let cycle = |leaf: &str| {
            schemas(&[
                (
                    "P",
                    json!({"type": "object", "properties": {"q": reference("Q")}}),
                ),
                (
                    "Q",
                    json!({"type": "object", "properties": {"p": reference("P"), "leaf": reference("Leaf")}}),
                ),
                ("Leaf", json!({"type": leaf})),
            ])
        };
        let (old, new) = (cycle("string"), cycle("boolean"));
        let pair = PairResolver::new(&old, &new);
        assert!(!proven_equal(
            &pair,
            &schema(reference("P")),
            &schema(reference("P"))
        ));
        let unchanged = cycle("string");
        let pair = PairResolver::new(&old, &unchanged);
        assert!(proven_equal(
            &pair,
            &schema(reference("P")),
            &schema(reference("P"))
        ));
    }

    #[test]
    fn shallow_resolution_matches_full_resolution_above_the_cut() {
        let docs = graph("string");
        let resolver = DocResolver::new(&docs);
        let root = schema(json!({"type": "object", "properties": {"a": reference("A")}}));
        let full = resolver.resolve(&root);
        // Level 0 root, 1 `properties`, 2 the resolved A, 3 A's `properties`,
        // 4 the `b` property: objects from level 4 down stay as written.
        let shallow = resolver.resolve_shallow(&root, 4);
        assert_eq!(
            shallow["properties"]["a"]["type"],
            full["properties"]["a"]["type"]
        );
        assert_eq!(
            shallow["properties"]["a"]["properties"]["b"],
            reference("B")
        );
        assert_eq!(
            full["properties"]["a"]["properties"]["b"]["items"]["type"],
            "string"
        );
        assert_eq!(resolver.resolve_shallow(&root, usize::MAX), full);
    }

    #[test]
    fn bare_and_sibling_refs_resolve_as_merges() {
        let docs = graph("string");
        let resolver = DocResolver::new(&docs);
        let bare = resolver.resolve(&schema(reference("C")));
        assert_eq!(bare, json!({"type": "string"}));
        let mut with_sibling = reference("C");
        with_sibling["nullable"] = json!(true);
        let merged = resolver.resolve(&schema(with_sibling));
        assert_eq!(merged["type"], "string");
        assert_eq!(merged["nullable"], true);
    }

    // ── localize (#181) ──────────────────────────────────────────────────

    fn localized(
        pair: &PairResolver,
        old: Value,
        new: Value,
    ) -> (Value, Value, Vec<(String, String)>) {
        let mut edges = Vec::new();
        let (old, new) = pair.localize(&old, &new, &mut edges);
        (old, new, edges.into_iter().map(|edge| edge.names).collect())
    }

    #[test]
    fn localize_leaves_ref_free_values_untouched() {
        let (old, new) = (graph("string"), graph("integer"));
        let pair = PairResolver::new(&old, &new);
        let before = json!({"type": "object", "properties": {"z": {"type": "string"}, "a": {"enum": [2, 1]}}});
        let after = json!({"properties": {"a": {"enum": [1]}, "y": {}}, "type": "array"});
        let (left, right, edges) = localized(&pair, before.clone(), after.clone());
        assert!(edges.is_empty());
        // Byte for byte, key order included.
        assert_eq!(left.to_string(), before.to_string());
        assert_eq!(right.to_string(), after.to_string());
    }

    #[test]
    fn localize_turns_ref_pairs_into_edges_and_keeps_siblings() {
        let (old, new) = (graph("string"), graph("integer"));
        let pair = PairResolver::new(&old, &new);
        let mut sibling = reference("B");
        sibling["description"] = json!("annotations do not override the target");
        let (left, right, edges) = localized(
            &pair,
            json!({"properties": {"a": reference("A"), "b": sibling, "o": reference("Other")}}),
            json!({"properties": {"a": reference("A"), "b": reference("B"), "o": reference("Node")}}),
        );
        assert_eq!(
            edges,
            vec![
                ("A".to_string(), "A".to_string()),
                ("B".to_string(), "B".to_string()),
                ("Other".to_string(), "Node".to_string()),
            ]
        );
        assert_eq!(
            left,
            json!({"properties": {"a": {}, "b": {"description": "annotations do not override the target"}, "o": {}}})
        );
        assert_eq!(right, json!({"properties": {"a": {}, "b": {}, "o": {}}}));
        // A changed component is never expanded at the use site.
        assert!(!pair.is_stable("A") && !pair.is_stable("C") && pair.is_stable("Other"));
    }

    #[test]
    fn localize_expands_one_sided_refs_against_inline_schemas() {
        let (old, new) = (graph("string"), graph("string"));
        let pair = PairResolver::new(&old, &new);
        // Old references A; new inlines A's shape with a changed `b`: A is
        // expanded in place, and its own `b` reference meets the inline
        // object, so B is expanded too, down to the C edge.
        let (left, right, edges) = localized(
            &pair,
            reference("A"),
            json!({"type": "object", "properties": {"b": {"type": "array", "items": reference("C"), "minItems": 1}}}),
        );
        assert_eq!(edges, vec![("C".to_string(), "C".to_string())]);
        assert_eq!(
            left,
            json!({"type": "object", "properties": {"b": {"type": "array", "items": {}}}})
        );
        assert_eq!(
            right,
            json!({"type": "object", "properties": {"b": {"type": "array", "items": {}, "minItems": 1}}})
        );
        // A reference with nothing to compare against stays as written.
        let (left, right, edges) = localized(&pair, reference("A"), json!(true));
        assert!(edges.is_empty());
        assert_eq!((left, right), (reference("A"), json!(true)));
    }

    #[test]
    fn localize_overlays_siblings_that_override_the_target() {
        let (old, new) = (graph("string"), graph("integer"));
        let pair = PairResolver::new(&old, &new);
        // `C` changed type, but this use pins `type` itself: the overlay
        // compares the effective `type` here (equal) and masks it on the edge.
        let mut pinned = reference("C");
        pinned["type"] = json!("string");
        let mut edges = Vec::new();
        let (left, right) = pair.localize(&pinned, &pinned, &mut edges);
        assert_eq!(
            (left, right),
            (json!({"type": "string"}), json!({"type": "string"}))
        );
        assert_eq!(
            edges,
            vec![super::RefEdge {
                names: ("C".into(), "C".into()),
                at: None,
                mask: vec!["type".into()],
                visible_bound: false,
                negated: false,
                may_overlap: false,
                siblings_unclear: true,
                root: super::RootUnion::Allowed,
            }]
        );
        // A sibling on one side only compares against the other side's
        // target value of that key (here: absent).
        let mut nullable = reference("A");
        nullable["nullable"] = json!(true);
        let wrapped = |value: Value| json!({"properties": {"a": value}});
        let mut edges = Vec::new();
        let (left, right) = pair.localize(&wrapped(reference("A")), &wrapped(nullable), &mut edges);
        assert_eq!(left, json!({"properties": {"a": {}}}));
        assert_eq!(right, json!({"properties": {"a": {"nullable": true}}}));
        assert_eq!(edges[0].at.as_deref(), Some("properties"));
        assert_eq!(edges[0].mask, vec!["nullable".to_string()]);
    }

    #[test]
    fn localize_stops_on_cycles_and_keeps_dangling_refs_literal() {
        let docs = schemas(&[("Loop", reference("Loop"))]);
        let pair = PairResolver::new(&docs, &docs);
        // Expanding Loop yields Loop again at the same path, an alias loop
        // expansion makes no progress on: its value is the fixpoint, the
        // siblings without `$ref` (none here).
        let (left, right, edges) = localized(&pair, reference("Loop"), json!({"type": "object"}));
        assert!(edges.is_empty());
        assert_eq!(left, json!({}));
        assert_eq!(right, json!({"type": "object"}));
        // Neither target exists: compared as written, so a retarget shows.
        let (left, right, edges) = localized(&pair, reference("Gone"), reference("Missing"));
        assert!(edges.is_empty());
        assert_eq!((left, right), (reference("Gone"), reference("Missing")));
    }

    #[test]
    fn closed_regions_cover_whole_tokens_and_keep_the_first_closed() {
        check_closed_regions();
    }

    /// The same lookups with every region in one hash bucket, as if every
    /// pointer collided: a hit counts only when the region's pointer is the
    /// prefix looked up.
    #[test]
    fn closed_regions_confirm_hash_hits_by_pointer() {
        super::ONE_BUCKET.with(|one| one.set(true));
        let result = std::panic::catch_unwind(check_closed_regions);
        super::ONE_BUCKET.with(|one| one.set(false));
        result.expect("lookups with every region in one bucket");
    }

    fn check_closed_regions() {
        use super::ClosedRegions;
        use crate::diff::FailClosed::{ExpansionCut, UnparsedDefinition};

        let none: ClosedRegions = ClosedRegions::new(Vec::new());
        assert_eq!(none.at("/a"), None);

        let regions = ClosedRegions::new(vec![
            ("/a/b".into(), UnparsedDefinition),
            ("/a".into(), ExpansionCut),
            // Closing a pointer again keeps its first reason.
            ("/a/b".into(), ExpansionCut),
            ("/x~1y".into(), ExpansionCut),
        ]);
        // At and beneath a region, by whole tokens only.
        assert_eq!(regions.at("/a"), Some(ExpansionCut));
        assert_eq!(regions.at("/ab"), None);
        assert_eq!(regions.at("/a/c"), Some(ExpansionCut));
        // `/a/b` and `/a` both cover it; `/a/b` was closed first.
        assert_eq!(regions.at("/a/b"), Some(UnparsedDefinition));
        assert_eq!(regions.at("/a/b/c/d"), Some(UnparsedDefinition));
        assert_eq!(regions.at("/a/bc"), Some(ExpansionCut));
        assert_eq!(regions.at("/x~1y/z"), Some(ExpansionCut));
        assert_eq!(regions.at("/x"), None);
        assert_eq!(regions.at(""), None);
        // The root region covers everything.
        let root = ClosedRegions::new(vec![
            ("/q".into(), UnparsedDefinition),
            (String::new(), ExpansionCut),
        ]);
        assert_eq!(root.at(""), Some(ExpansionCut));
        assert_eq!(root.at("/q/r"), Some(UnparsedDefinition));
        assert_eq!(root.at("/r"), Some(ExpansionCut));
    }

    /// A lookup is linear in the pointer (#196): hashing every ancestor
    /// prefix afresh made it quadratic, which on a cut walk's thousands of
    /// pointers 64 references deep dominated the diff. 200 lookups of a
    /// 20,000-segment (130 KB) pointer hash 26 MB linearly; quadratically
    /// each lookup hashes 1.3 GB, so the quadratic lookup trips the bound
    /// within a few lookups.
    #[test]
    fn closed_regions_lookup_is_linear_in_the_pointer() {
        use super::ClosedRegions;
        use crate::diff::FailClosed::ExpansionCut;

        let deep: String = "/properties/p".repeat(10_000);
        let regions = ClosedRegions::new(vec![(format!("{deep}/x"), ExpansionCut)]);
        let started = std::time::Instant::now();
        for _ in 0..200 {
            assert_eq!(regions.at(&deep), None);
            assert!(
                started.elapsed() < std::time::Duration::from_secs(20),
                "{:?}",
                started.elapsed()
            );
        }
        assert_eq!(regions.at(&format!("{deep}/x/y")), Some(ExpansionCut));
    }

    #[test]
    fn localize_cuts_one_sided_expansion_on_a_recurring_pair_not_a_name() {
        // #187: `B` is recursive through `data`; the new side unrolls it
        // once. Expansion continues past the second `B` (a name already
        // expanded) because the compared pair is new, and both sides meet as
        // references below, which is an edge, not a literal `$ref`.
        let b = json!({"type": "object", "properties": {"data": reference("B")}});
        let docs = schemas(&[("B", b)]);
        let pair = PairResolver::new(&docs, &docs);
        let unrolled = json!({"type": "object", "properties": {"data":
            {"type": "object", "properties": {"data": reference("B")}}}});
        let (left, right, edges) = localized(&pair, reference("B"), unrolled.clone());
        assert_eq!(left, right);
        assert_eq!(edges.len(), 1);
    }

    #[test]
    fn closed_regions_cover_their_subtree_only() {
        use super::ClosedRegions;
        use crate::diff::FailClosed;
        let first = ClosedRegions::new(vec![(
            "/properties/a".to_string(),
            FailClosed::ExpansionCut,
        )]);
        assert_eq!(first.at("/properties/a"), Some(FailClosed::ExpansionCut));
        assert_eq!(
            first.at("/properties/a/type"),
            Some(FailClosed::ExpansionCut)
        );
        assert_eq!(first.at("/properties/ab"), None);
        assert_eq!(first.at("/properties"), None);
        assert_eq!(first.at(""), None);
        // The root covers everything; of several regions over a change, the
        // one closed first wins, wherever it sits.
        let both = ClosedRegions::new(vec![
            ("/properties/a".to_string(), FailClosed::ExpansionCut),
            ("".to_string(), FailClosed::UnparsedDefinition),
        ]);
        assert_eq!(
            both.at("/properties/ab"),
            Some(FailClosed::UnparsedDefinition)
        );
        assert_eq!(both.at("/properties/a/x"), Some(FailClosed::ExpansionCut));
        let root_first = ClosedRegions::new(vec![
            ("".to_string(), FailClosed::UnparsedDefinition),
            ("/properties/a".to_string(), FailClosed::ExpansionCut),
        ]);
        assert_eq!(
            root_first.at("/properties/a/x"),
            Some(FailClosed::UnparsedDefinition)
        );
        assert_eq!(<ClosedRegions>::new(Vec::new()).at("/x"), None);
    }

    #[test]
    fn localize_bounds_one_sided_expansion_chains() {
        // A chain longer than the cap, met by an inline schema at the bottom:
        // past MAX_RESOLVE_DEPTH expansions the reference is compared as
        // written, so the work stays bounded.
        let entries: Vec<(String, Value)> = (0..=MAX_RESOLVE_DEPTH + 1)
            .map(|i| (format!("L{i}"), reference(&format!("L{}", i + 1))))
            .collect();
        let entries: Vec<(&str, Value)> = entries
            .iter()
            .map(|(n, v)| (n.as_str(), v.clone()))
            .collect();
        let docs = schemas(&entries);
        let pair = PairResolver::new(&docs, &docs);
        let (left, _, edges) = localized(&pair, reference("L0"), json!({"type": "string"}));
        assert!(edges.is_empty());
        assert_eq!(left, reference(&format!("L{MAX_RESOLVE_DEPTH}")));
    }

    #[test]
    fn localize_leaves_refs_under_annotations_alone() {
        let (old, new) = (graph("string"), graph("integer"));
        let pair = PairResolver::new(&old, &new);
        let value =
            json!({"type": "object", "example": reference("A"), "x-sample": reference("A")});
        let (left, right, edges) = localized(&pair, value.clone(), value.clone());
        assert!(edges.is_empty());
        assert_eq!((left, right), (value.clone(), value));
    }

    /// #186: outside the schema grammar a reference is not an edge; each side
    /// is inlined in full (cycles cut by name), as resolution would.
    #[test]
    fn values_equal_treats_1_and_1_0_as_one() {
        let schemas = schemas(&[]);
        let pair = PairResolver::new(&schemas, &schemas);
        assert!(pair.values_equal(&json!({"enum": [1]}), &json!({"enum": [1.0]})));
        assert!(pair.values_equal(
            &json!({"const": 1, "default": [1]}),
            &json!({"const": 1.0, "default": [1.0]})
        ));
    }

    #[test]
    fn localize_inlines_refs_outside_the_schema_grammar() {
        let (old, new) = (graph("string"), graph("integer"));
        let pair = PairResolver::new(&old, &new);
        let value = json!({
            "type": "object",
            "properties": {"a": reference("A")},
            "default": reference("C"),
            "if": reference("B"),
            "prefixItems": [reference("C")],
            "$defs": {"d": {"not": reference("C")}},
            "enum": [reference("C")],
            "const": reference("Node"),
        });
        let mut members = Vec::new();
        let mut raw_edges = Vec::new();
        pair.localize_with_members(
            &value,
            &value,
            &mut raw_edges,
            &mut members,
            &mut Vec::new(),
        );
        assert_eq!(
            members
                .iter()
                .map(|change| change.pointer.as_str())
                .collect::<Vec<_>>(),
            [r##"/enum/{"$ref":"#~1components~1schemas~1C"}/type"##]
        );
        let (left, right, edges) = localized(&pair, value.clone(), value);
        // The `prefixItems` element and `properties` uses are edges (#167).
        assert_eq!(
            edges,
            [
                ("C".to_string(), "C".to_string()),
                ("A".to_string(), "A".to_string())
            ]
        );
        for (side, ty) in [(&left, "string"), (&right, "integer")] {
            assert_eq!(side["properties"]["a"], json!({}));
            assert_eq!(side["default"], json!({"type": ty}));
            assert_eq!(side["if"], json!({"type": "array", "items": {"type": ty}}));
            assert_eq!(side["prefixItems"], json!([{}]));
            assert_eq!(side["$defs"]["d"]["not"], json!({"type": ty}));
            // Set members stay as written; their change is reported inside.
            assert_eq!(side["enum"], json!([reference("C")]));
            // `Node` is unchanged on both sides: equal, so left as written.
            assert_eq!(side["const"], reference("Node"));
        }
        // Equal values over unchanged components are left as written.
        let same = json!({"default": reference("Other")});
        let (left, right, edges) = localized(&pair, same.clone(), same.clone());
        assert!(edges.is_empty());
        assert_eq!((left, right), (same.clone(), same));
    }

    #[test]
    fn depth_cap_still_applies_through_the_cache() {
        let entries: Vec<(String, Value)> = (0..=MAX_RESOLVE_DEPTH)
            .map(|index| (format!("L{index}"), reference(&format!("L{}", index + 1))))
            .collect();
        let borrowed: Vec<(&str, Value)> = entries
            .iter()
            .map(|(name, value)| (name.as_str(), value.clone()))
            .collect();
        let docs = schemas(&borrowed);
        let resolver = DocResolver::new(&docs);
        let resolved = resolver.resolve(&schema(reference("L0")));
        assert_eq!(resolved, reference(&format!("L{MAX_RESOLVE_DEPTH}")));
    }

    #[test]
    fn schemas_identical_and_contains_ref_cover_reordered_properties_and_extensions() {
        use super::{schema_contains_ref, schemas_identical};
        let a = schema(json!({
            "type": "object",
            "properties": {"a": {"type": "string"}, "b": {"type": "integer"}},
            "additionalProperties": {"type": "boolean"},
            "allOf": [{"type": "object"}]
        }));
        let b = schema(json!({
            "type": "object",
            "properties": {"b": {"type": "integer"}, "a": {"type": "string"}},
            "additionalProperties": {"type": "boolean"},
            "allOf": [{"type": "object"}]
        }));
        assert!(schemas_identical(&a, &b));
        assert!(!schema_contains_ref(&a));

        // Synthetic struct with a known key stuffed into `extensions`:
        // `schemas_identical` returns false so callers fall back to serialized equality.
        let mut synthetic = Schema::default();
        synthetic.extensions.insert("type".into(), json!("string"));
        let typed = schema(json!({"type": "string"}));
        assert!(!schemas_identical(&synthetic, &typed));
        let empty = IndexMap::new();
        let pair = PairResolver::new(&empty, &empty);
        assert!(pair.schemas_equal(&synthetic, &typed));
        assert!(pair.serialize_if_unequal(&synthetic, &typed).is_none());

        // `$ref` inside extensions or enum values is detected without allocation.
        let ext_ref = schema(json!({"if": reference("A")}));
        let enum_ref = schema(json!({"enum": [reference("A")]}));
        assert!(schema_contains_ref(&ext_ref));
        assert!(schema_contains_ref(&enum_ref));
    }

    #[test]
    fn direct_self_edges_matches_localize_and_falls_back_on_value_refs() {
        let (old, new) = (graph("string"), graph("integer"));
        let pair = PairResolver::new(&old, &new);
        let a_val = pair.old.component_value_rc("A");
        let mut fast_edges = Vec::new();
        assert!(pair.direct_self_edges(&a_val, &mut fast_edges));
        let mut local_edges = Vec::new();
        let (left, right) = pair.localize(&a_val, &a_val, &mut local_edges);
        assert_eq!(left, right);
        let expected: Vec<String> = local_edges
            .into_iter()
            .filter(|e| e.names.0 != e.names.1 || !pair.is_stable(&e.names.0))
            .map(|e| e.names.0)
            .collect();
        assert_eq!(fast_edges, expected);

        // An unstable `$ref` inside `Role::Value` (`default`) or `Role::Set` (`enum`) forces fallback.
        let with_value_ref = json!({"type": "object", "default": reference("C")});
        let mut edges = Vec::new();
        assert!(!pair.direct_self_edges(&with_value_ref, &mut edges));
        let with_set_ref = json!({"type": "object", "enum": [reference("C")]});
        assert!(!pair.direct_self_edges(&with_set_ref, &mut edges));
    }
    fn doc_with_pointers(
        schemas: &[(&str, Value)],
        pointers: &[(&str, Value)],
    ) -> crate::models::ApiDocumentation {
        crate::models::ApiDocumentation {
            title: "Test".into(),
            version: "1".into(),
            description: None,
            summary: None,
            license: None,
            json_schema_dialect: None,
            services: Vec::new(),
            endpoints: Vec::new(),
            servers: Vec::new(),
            security_schemes: IndexMap::new(),
            security_definitions: IndexMap::new(),
            security: None,
            schemas: schemas
                .iter()
                .map(|(name, value)| ((*name).to_string(), schema(value.clone())))
                .collect(),
            unparsed_schemas: IndexMap::new(),
            pointer_targets: pointers
                .iter()
                .map(|(name, value)| ((*name).to_string(), schema(value.clone())))
                .collect(),
            examples: IndexMap::new(),
            declared_services: indexmap::IndexSet::new(),
            source: Default::default(),
        }
    }

    #[test]
    fn pointer_pairs() {
        use super::PairResolver;
        let old = doc_with_pointers(&[], &[("/$defs/P", json!({"type": "string"}))]);
        let new = doc_with_pointers(&[], &[("/$defs/P", json!({"type": "integer"}))]);
        let pair = PairResolver::for_docs(&old, &new);
        assert!(pair.old.is_pointer("/$defs/P"));
        assert!(!pair.old.is_pointer("P"));
        assert!(!pair.is_stable("/$defs/P"));
        let value = json!({"$ref": "#/$defs/P"});
        let mut edges = Vec::new();
        let (left, right) = pair.localize(&value, &value, &mut edges);
        assert_eq!(edges.len(), 1);
        assert_eq!(
            edges[0].names,
            ("/$defs/P".to_string(), "/$defs/P".to_string())
        );
        assert_eq!(left, json!({}));
        assert_eq!(right, json!({}));
        // An unchanged pointer target is stable and produces no edge change.
        let same = PairResolver::for_docs(&old, &old);
        assert!(same.is_stable("/$defs/P"));
    }

    #[test]
    fn pointer_target_is_a_declared_edge() {
        use super::DocResolver;
        let doc = doc_with_pointers(&[], &[("/$defs/P", json!({"type": "string"}))]);
        let resolver = DocResolver::for_doc(&doc);
        assert!(resolver.declares("/$defs/P"));
        assert!(resolver.is_pointer("/$defs/P"));
        assert!(!resolver.is_unparsed("/$defs/P"));
        assert_eq!(
            crate::utils::resolve_schema_reference("#/$defs/P", &doc)
                .map(|schema| schema.schema_type.clone()),
            Some(Some("string".to_string()))
        );
        // A reference to a declared pointer target is an edge, not an inline.
        let pair = super::PairResolver::for_docs(&doc, &doc);
        let value = json!({"properties": {"a": {"$ref": "#/$defs/P"}}});
        let mut edges = Vec::new();
        let (left, right) = pair.localize(&value, &value, &mut edges);
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].names.0, "/$defs/P");
        assert_eq!(left, json!({"properties": {"a": {}}}));
        assert_eq!(right, left);
    }

    #[cfg(feature = "openapi")]
    #[test]
    fn what_a_reference_left_in_place_says_stays_short() {
        // As many of them as keywords that the outermost one added.
        const MANY: usize = 1000;
        let again: serde_json::Map<String, serde_json::Value> = (0..MANY)
            .map(|n| (format!("p{n}"), json!({"$ref": "#/components/schemas/A"})))
            .collect();
        let doc = crate::parse_openapi_bytes(
            json!({
                "openapi": "3.1.0", "info": {"title": "t", "version": "1"}, "paths": {},
                "components": {"schemas": {"A": {"properties": again}}}
            })
            .to_string()
            .as_bytes(),
            "json",
            None,
        )
        .unwrap();
        let resolver = DocResolver::for_doc(&doc);
        let mut value = json!({"$ref": "#/components/schemas/A"});
        for n in 0..MANY {
            value[format!("k{n}")] = json!(1);
        }
        let places = resolver
            .places(&value, super::Reading::Schema, "old", false)
            .unwrap();
        assert!(places.to_string().len() < 200 * MANY);
        // Which keywords those are counts all the same.
        value["other"] = value["k0"].take();
        value.as_object_mut().unwrap().shift_remove("k0");
        let others = resolver
            .places(&value, super::Reading::Schema, "old", false)
            .unwrap();
        assert_ne!(places["properties"], others["properties"]);
    }
}
