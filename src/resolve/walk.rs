//! The state of one resolution walk, and the regions a cut walk closed.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Map, Value};

use crate::diff::bounds::End;
use crate::diff::{FailClosed, ValueChange, is_never_object, pointer_of, schema_position};

use super::doc::{DocResolver, Reading};
use super::pair::RefEdge;
use super::{
    DIFF_INLINE_LIMIT, DIFF_KEPT_LIMIT, INLINE_LIMIT, INLINED_PER_EXPANSION, MAX_RESOLVE_DEPTH,
    WALK_BUDGET,
};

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
    /// walk has nothing left. The walk visits objects key by key in key order,
    /// arrays by index, depth first, so where the budget runs out does not
    /// depend on how a spec orders its keys.
    pub(super) fn spend(&mut self) -> bool {
        // What is only shown has an allowance of its own ([`Self::inline_shown`]).
        let used = if self.unread {
            &mut self.shown_expanding
        } else {
            &mut self.used
        };
        if self.chain.len() >= MAX_RESOLVE_DEPTH || *used >= WALK_BUDGET {
            return false;
        }
        *used += INLINED_PER_EXPANSION;
        true
    }

    /// Whether nothing more may be inlined: the walk or the diff has nothing
    /// left.
    pub(super) fn is_spent(&self) -> bool {
        self.used >= WALK_BUDGET || self.diff_inlined.is_some_and(DiffInlined::is_spent)
    }

    /// Each value inlined for its document, or `None` when the walk is spent or
    /// one of them needs more than [`INLINE_LIMIT`]. What inlining added counts
    /// towards the [`WALK_BUDGET`], a refusal as much as the limit.
    pub(super) fn inline<const N: usize>(
        &mut self,
        reading: Reading,
        values: [(&DocResolver, &Value); N],
    ) -> Option<[Value; N]> {
        if self.is_spent() {
            return None;
        }
        let (inlined, used) = inline_each(values, reading, self.deprecations.is_some());
        self.used += used;
        if let Some(total) = self.diff_inlined {
            total.add(used);
        }
        inlined
    }

    /// [`Self::inline`] for a value that is not compared and only shown as part
    /// of a larger one: it has an allowance of its own, as the reference model
    /// does not count it, and is shown as written when that runs out.
    pub(super) fn inline_shown<const N: usize>(
        &mut self,
        reading: Reading,
        values: [(&DocResolver, &Value); N],
    ) -> Option<[Value; N]> {
        if self.shown >= INLINE_LIMIT || self.diff_inlined.is_some_and(DiffInlined::is_spent) {
            return None;
        }
        let (inlined, used) = inline_each(values, reading, self.deprecations.is_some());
        self.shown += used;
        if let Some(total) = self.diff_inlined {
            total.add(used);
        }
        inlined
    }

    /// Notes whether the comparison of this pair of schema objects, already
    /// localized, stops at the pair (`value::diff_nodes`): both sides accept
    /// nothing, or one does at a schema position.
    pub(super) fn enter_pair(&mut self, old: &Map<String, Value>, new: &Map<String, Value>) {
        if self.unread {
            return;
        }
        self.unread = match (is_never_object(old), is_never_object(new)) {
            (false, false) => false,
            (true, true) => true,
            _ => schema_position(&pointer_of(&self.path)),
        };
    }

    /// Reports `change` in place of a comparison that was not made, closed.
    pub(super) fn cut(&mut self, change: ValueChange) {
        self.regions
            .closed
            .push((change.pointer.clone(), FailClosed::ExpansionCut));
        self.members.push(change);
    }

    /// Changes at and beneath the current position fail closed, for
    /// `reason` (RefDiff.lean's `closeAt`).
    pub(super) fn close(&mut self, reason: FailClosed) {
        self.regions.closed.push((pointer_of(&self.path), reason));
    }

    /// What is in force at and beneath the current position is not certain.
    pub(super) fn leave_open(&mut self) {
        self.regions.unclear.push((pointer_of(&self.path), ()));
        self.siblings_unclear = true;
    }

    /// The same for the bounds of one end of the schema at the current position.
    pub(super) fn leave_end_open(&mut self, end: End) {
        let at = pointer_of(&self.path);
        let keywords = end.keywords().iter();
        let regions = keywords.map(|key| (format!("{at}/{key}"), ()));
        self.regions.unclear.extend(regions);
    }
}

/// Each value inlined for its document, or `None` when one needs more than
/// [`INLINE_LIMIT`], and what that counts as.
fn inline_each<const N: usize>(
    values: [(&DocResolver, &Value); N],
    reading: Reading,
    deprecations: bool,
) -> (Option<[Value; N]>, usize) {
    let mut used = 0;
    let mut inlined = [const { Value::Null }; N];
    for (slot, (doc, value)) in inlined.iter_mut().zip(values) {
        let mut left = INLINE_LIMIT;
        match doc.inline(value, reading, &mut left, deprecations) {
            Some(value) => *slot = value,
            None => return (None, INLINE_LIMIT),
        }
        used += INLINE_LIMIT - left;
    }
    (Some(inlined), used)
}

/// The regions one walk closed, indexed by pointer, so that finding the
/// region over a change looks up only the change pointer's ancestors.
///
/// Each ancestor is looked up by a hash of its bytes carried along the
/// pointer, so one lookup is linear in the pointer's length rather than
/// hashing every prefix afresh, which on the deep pointers of a cut walk was
/// quadratic (#196). A hash hit is confirmed by comparing the region's
/// pointer, so a collision never attributes a region to a change.
pub(crate) struct ClosedRegions<R = FailClosed> {
    /// Prefix hash of a region pointer -> the regions with that hash:
    /// (pointer, the order it was first closed in, its reason).
    by_hash: HashMap<u64, Vec<(String, usize, R)>>,
}

/// What a walk found out about whole parts of the pair it compared.
#[derive(Default)]
pub(crate) struct Regions {
    /// Where changes fail closed at and beneath, as JSON pointers from the
    /// walked schema, and why (RefDiff.lean's `Out.closed`).
    pub(crate) closed: Vec<(String, FailClosed)>,
    /// Where it is not certain which schema is in force
    /// ([`crate::diff::Evidence::siblings_unclear`]).
    pub(crate) unclear: Vec<(String, ())>,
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

impl<R: Copy> ClosedRegions<R> {
    /// The regions a walk recorded, in the order it closed them.
    pub(crate) fn new(closed: Vec<(String, R)>) -> Self {
        let mut by_hash: HashMap<u64, Vec<(String, usize, R)>> = HashMap::new();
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
    pub(crate) fn at(&self, pointer: &str) -> Option<R> {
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
        let mut first: Option<(usize, R)> = None;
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

/// What the walks of one diff have inlined together. Once spent, a walk decides
/// as one with nothing left does, which `settle_sound` covers: it holds for any
/// remainder.
#[derive(Default)]
pub(crate) struct DiffInlined {
    /// Everything inlined ([`DIFF_INLINE_LIMIT`]).
    inlined: Cell<usize>,
    /// What the report holds on to ([`DIFF_KEPT_LIMIT`]).
    kept: Cell<usize>,
}

impl DiffInlined {
    fn add(&self, used: usize) {
        self.inlined.set(self.inlined.get() + used);
    }

    /// How much has been inlined so far.
    pub(crate) fn total(&self) -> usize {
        self.inlined.get()
    }

    /// Counts changes of a comparison that inlined something, which go into the
    /// report; one comparison that several uses share counts for each of them.
    pub(crate) fn keep(&self, weight: usize) {
        self.kept.set(self.kept.get() + weight);
    }

    /// How much of that has been counted so far.
    pub(crate) fn kept(&self) -> usize {
        self.kept.get()
    }

    /// Leaves nothing.
    pub(crate) fn exhaust(&self) {
        self.kept.set(DIFF_KEPT_LIMIT);
    }

    pub(crate) fn is_spent(&self) -> bool {
        self.inlined.get() >= DIFF_INLINE_LIMIT || self.kept.get() >= DIFF_KEPT_LIMIT
    }
}

/// How a walk treats the walked schema itself when it became, or was, one member
/// of a union.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum RootUnion {
    /// It is compared with that member if it is such a pair, which has not been
    /// met.
    #[default]
    Allowed,
    /// It is not: the walk is for a use that sees the schema through sibling
    /// keywords beside the reference.
    Refused,
    /// It is, and was.
    Collapsed,
}

/// The mutable state of one [`PairResolver::localize`] walk.
pub(super) struct LocalWalk<'w> {
    /// The value pairs one-sided expansions produced on the current chain,
    /// each with the path it was produced at (#187). The walk is a function
    /// of the pair it compares, so meeting one again means the rest repeats.
    pub(super) chain: Vec<Expansion>,
    /// What the walk has used of its [`WALK_BUDGET`].
    pub(super) used: usize,
    pub(super) regions: &'w mut Regions,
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
    /// For a walk that looks for changed `deprecated` keywords and nothing else:
    /// where schemas can be (see [`PairResolver::localize_for_deprecations`]).
    pub(super) deprecations: Option<fn(&str) -> bool>,
    /// What the diff's walks have inlined so far; `None` for a walk that is not
    /// part of one.
    pub(super) diff_inlined: Option<&'w DiffInlined>,
    /// What [`LocalWalk::inline_shown`] has inlined so far.
    pub(super) shown: usize,
    /// The same for the one-sided expansions made there.
    pub(super) shown_expanding: usize,
    /// Whether a schema pair around the current position has a side that
    /// accepts nothing: the comparison stops there, so nothing here is read.
    pub(super) unread: bool,
    /// Whether the walk is beneath something canonicalisation does not reach
    /// ([`crate::utils::KeywordForm::reaches_into`]): plain data, as written.
    pub(super) as_written: bool,
    /// Whether the walk is in a member of a `oneOf` that may overlap another
    /// (see [`RefEdge::may_overlap`]).
    pub(super) may_overlap: bool,
    /// Whether the walk is beneath siblings of a reference that leave open what is in
    /// force (see [`RefEdge::siblings_unclear`]).
    pub(super) siblings_unclear: bool,
    /// The bounds of the pair that is walked next as each side writes them, siblings
    /// first, where a reference with such siblings was expanded.
    pub(super) written: Option<[Map<String, Value>; 2]>,
    /// What becomes of a walked schema that is a union on one side
    /// ([`crate::diff::align::align_collapsed`]).
    pub(super) root: RootUnion,
    /// Whether the walk is beneath a pair of references one side of which was
    /// given a keyword of its target: what it meets there may be written nowhere
    /// at this position, so nothing in the documents bounds it.
    pub(super) filled: bool,
}
