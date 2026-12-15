//! The state of one resolution walk, and the regions a cut walk closed.

use std::collections::HashMap;
use std::rc::Rc;

use serde_json::Value;

use crate::diff::{FailClosed, ValueChange, pointer_of};

use super::pair::RefEdge;
use super::{EXPANSION_BUDGET, MAX_RESOLVE_DEPTH};

/// The mutable state of one resolution walk.
#[cfg(test)]
pub(super) struct Walk {
    /// The references being expanded, outermost first.
    pub(super) stack: Vec<String>,
    /// Objects at this many JSON levels below the root are left as written
    /// (`usize::MAX` for a full resolution).
    pub(super) max_levels: usize,
}

impl LocalWalk<'_> {
    /// Whether a one-sided expansion may be made here, counting it if so:
    /// refused once [`MAX_RESOLVE_DEPTH`] expansions are on the chain or the
    /// walk has made [`EXPANSION_BUDGET`] of them. The walk visits objects key
    /// by key in key order, arrays by index, depth first, so where the budget
    /// runs out does not depend on how a spec orders its keys.
    pub(super) fn spend(&mut self) -> bool {
        if self.chain.len() >= MAX_RESOLVE_DEPTH || self.expansions >= EXPANSION_BUDGET {
            return false;
        }
        self.expansions += 1;
        true
    }

    /// Changes at and beneath the current position fail closed, for
    /// `reason` (RefDiff.lean's `closeAt`).
    pub(super) fn close(&mut self, reason: FailClosed) {
        self.closed.push((pointer_of(&self.path), reason));
    }
}

/// The regions one walk closed, indexed by pointer, so that finding the
/// region over a change looks up only the change pointer's ancestors.
///
/// Each ancestor is looked up by a hash of its bytes carried along the
/// pointer, so one lookup is linear in the pointer's length rather than
/// hashing every prefix afresh, which on the deep pointers of a cut walk was
/// quadratic (#196). A hash hit is confirmed by comparing the region's
/// pointer, so a collision never attributes a region to a change.
pub(crate) struct ClosedRegions {
    /// Prefix hash of a region pointer -> the regions with that hash:
    /// (pointer, the order it was first closed in, its reason).
    by_hash: HashMap<u64, Vec<(String, usize, FailClosed)>>,
}

/// FNV-1a over bytes, resumable: `prefix_hash(state, b)` continues the hash
/// of the bytes before `b`.
const PREFIX_HASH_SEED: u64 = 0xcbf2_9ce4_8422_2325;

#[cfg(test)]
thread_local! {
    /// Puts every region in one bucket ([`bucket_of`]), so tests reach the
    /// pointer comparison that confirms a hash hit.
    pub(super) static ONE_BUCKET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The bucket a region whose pointer hashes to `state` is kept in.
fn bucket_of(state: u64) -> u64 {
    #[cfg(test)]
    if ONE_BUCKET.with(std::cell::Cell::get) {
        return 0;
    }
    state
}

fn prefix_hash(mut state: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        state ^= u64::from(*byte);
        state = state.wrapping_mul(0x0000_0100_0000_01b3);
    }
    state
}

impl ClosedRegions {
    /// The regions a walk recorded, in the order it closed them.
    pub(crate) fn new(closed: Vec<(String, FailClosed)>) -> Self {
        let mut by_hash: HashMap<u64, Vec<(String, usize, FailClosed)>> = HashMap::new();
        for (order, (pointer, reason)) in closed.into_iter().enumerate() {
            let bucket = by_hash
                .entry(bucket_of(prefix_hash(PREFIX_HASH_SEED, pointer.as_bytes())))
                .or_default();
            // The first close of a pointer is the one that counts.
            if !bucket.iter().any(|(known, ..)| *known == pointer) {
                bucket.push((pointer, order, reason));
            }
        }
        ClosedRegions { by_hash }
    }

    /// The reason a change at `pointer` fails closed: of the regions at or
    /// above it (whole tokens: `/a` covers `/a/b`, not `/ab`), the one
    /// closed first.
    pub(crate) fn at(&self, pointer: &str) -> Option<FailClosed> {
        if self.by_hash.is_empty() {
            return None;
        }
        // The root, then each prefix ending before a `/`, then the pointer.
        let ends = std::iter::once(0)
            .chain(
                pointer
                    .match_indices('/')
                    .map(|(index, _)| index)
                    .filter(|&i| i > 0),
            )
            .chain(std::iter::once(pointer.len()));
        let (mut state, mut hashed) = (PREFIX_HASH_SEED, 0);
        let mut first: Option<(usize, FailClosed)> = None;
        for end in ends {
            state = prefix_hash(state, &pointer.as_bytes()[hashed..end]);
            hashed = end;
            let Some(bucket) = self.by_hash.get(&bucket_of(state)) else {
                continue;
            };
            let prefix = &pointer[..end];
            if let Some((_, order, reason)) = bucket.iter().find(|(known, ..)| known == prefix)
                && first.is_none_or(|(best, _)| *order < best)
            {
                first = Some((*order, *reason));
            }
        }
        first.map(|(_, reason)| reason)
    }
}

/// One entry of [`LocalWalk::chain`].
pub(super) struct Expansion {
    pub(super) path: Vec<String>,
    pub(super) old: Rc<Value>,
    pub(super) new: Rc<Value>,
}

/// The mutable state of one [`PairResolver::localize`] walk.
pub(super) struct LocalWalk<'w> {
    /// The value pairs one-sided expansions produced on the current chain,
    /// each with the path it was produced at (#187). The walk is a function
    /// of the pair it compares, so meeting one again means the rest repeats.
    pub(super) chain: Vec<Expansion>,
    /// One-sided expansions made so far ([`EXPANSION_BUDGET`]).
    pub(super) expansions: usize,
    /// Where changes fail closed at and beneath, as JSON pointers from the
    /// walked schema, and why (RefDiff.lean's `Out.closed`).
    pub(super) closed: &'w mut Vec<(String, FailClosed)>,
    /// JSON depth below the walked schema, and the top-level key the walk is
    /// under (see [`RefEdge::at`]).
    pub(super) depth: usize,
    pub(super) top: Option<String>,
    /// Whether the walk is at or beneath a schema `not` keyword.
    pub(super) negated: bool,
    pub(super) edges: &'w mut Vec<RefEdge>,
    /// The decoded tokens from the walked schema to the current node.
    pub(super) path: Vec<String>,
    /// Changes inside `required`/`enum` members that hold references (see
    /// [`Role::Set`]), at pointers from the walked schema.
    pub(super) members: &'w mut Vec<ValueChange>,
    /// Keep a same-on-both-sides `$ref` marker in each localized ref pair.
    /// Comparison needs the marker so a synthetic empty overlay cannot be
    /// read as an assertion class (`{"not": {"$ref": ...}}` is a constraint,
    /// not *never*); resolution/contract callers keep the `$ref`-free form.
    pub(super) mark_refs: bool,
}
