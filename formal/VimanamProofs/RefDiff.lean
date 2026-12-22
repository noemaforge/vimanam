/-
# Reference semantics of the `$ref`-aware schema diff (#181)

An executable reference model of what `vimanam diff` is meant to report for
schemas that use `$ref`, written as the specification #181 lacks. It is an
oracle: `lake exe refdiff` evaluates it on spec pairs and
`scripts/formal/refdiff-harness.py` compares it with the Rust. The walk itself is
`partial` (executable, not usable in proofs) and its sanity checks are `#guard`s.
What it does outside the schema grammar is total and proved
(`RefDiffInline.lean`, `RefDiffInlineProofs.lean`, `RefDiffInlineWalk.lean`). formal/README.md, "Reference semantics of `$ref`
diffs", states the same rules in prose.

## The two views

* **Per path** (`perPath`): what fully inlining both sides and diffing the
  resolved trees by JSON pointer reports at one use, which is main's
  semantics, minus main's artifacts: cycle cuts are keyed by component *name*
  pair in lockstep (not by ref spelling, side by side), there is no 64-hop
  cap, and a cut contributes nothing (main compares the two literal `$ref`
  objects there).
* **Grouped** (`grouped`): the same changes regrouped by *owner*, the deepest
  component pair `(X_old, Y_new)` whose expansion produced the change (or the
  use site itself), with the pointer relative to the owner, the usage
  direction, and the set of uses that reach it. This is #181's intended
  output.

Both are computed from one local walk (`go`) that compares two schemas the
way `diff_values` does, except at a `$ref`:

1. **Both sides reference a declared component** (`X`, `Y`): a *hop*. The
   `$ref` keys are not compared. Every key that a sibling sets on either side
   (`mask`) is compared here, at the current owner, as the effective value:
   the sibling if that side has one, else the target's value (siblings win,
   as `utils::resolve_schema_value` merged them). Everything else belongs to
   the pair `(X, Y)`, compared once, at relative pointers.
2. **One side references a declared component, the other is an inline
   object**: the reference is expanded in place, one hop (target with
   siblings merged over it), and the walk continues at the same owner. Two
   sides can keep expanding each other forever (each facing the other's
   inline content); the walk is a function of the value pair it compares, so
   it stops where a pair it produced by expansion recurs deeper on the chain,
   and reports nothing there. A pair that recurs at the same pointer is an
   alias loop (`X = {"$ref": X, "type": "array"}`): its value is the fixpoint,
   the merged siblings without `$ref`.
3. **Anything else**, including a reference to an undeclared component and a
   reference facing a non-object or nothing, is compared as written.

Rules 1 and 2 apply only at schema positions of the `diff_values` grammar
(`Node.schema`). Where the walk leaves the grammar (`Node.opaq`, `Node.set`:
`default`, `const`, `enum` members, `if`, `$defs`, ...), a
reference is not a schema use the table can rate (#186): both sides are
inlined in full (`Side.inline`, components as deserialised, until one is on
the chain already (`stops`) or `maxResolveDepth` are) and compared as plain JSON (`rawCmp`)
at the current owner, where `locate` makes every change Review, as diffing
did before #182. Inlining is limited (`settle`): a position is skipped when the
two sides are certain to be the same once inlined, and is one change that fails
closed (`cutAt`) when a side needs more than `inlineLimit` or the walk has used
its `walkBudget`. A `required`/`enum` set keeps its members as written
(`setCmp`): a member written the same on both sides that holds a reference
is inlined and compared inside the member, Review; a member rewritten to the
same canonical content (retargeted, inlined, extracted) is one Review change
of the member; any other member is added or removed with the set's verdict.

A hop is a *state* `(X, Y, mask, neg)`. The pair's content is visible at a
state except under the masked top-level keys (overlay masking: a key a
sibling overrides at the hop comes from the sibling, not from the
component), and pairs nested in the content are reached under the same rule.
A nested hop at the pair's root (an alias, `X = {"$ref": Z}`) inherits the
outer mask. `neg` records that the hop sits under a `not` keyword in its
owner (or its owner was so reached); verdicts there are Review, as
`under_not` makes them for inline schemas.

## Abstractions and boundary

* JSON objects keep the order they were given; the CLI front end
  (`OracleExport/RefDiffMain.lean`) reads documents in spec order, as
  `serde_json` with `preserve_order` does. Media types (#154) are matched by
  `mediaKey`, so which uses exist does not depend on order; order fixes only
  the order of uses and records, and, when a side names no media type (a
  Swagger 2 side), which of the other side's media types is "the first that
  has a schema".
* Components are `components.schemas`, then unclaimed `definitions`, then the
  local pointer targets the document references (#167), in either kind of
  document (`side`). A reference names a component when it is
  `#/components/schemas/NAME` or `#/definitions/NAME` followed by one token
  (decoded); any other same-document `#/…` reference is a pointer, keyed by
  its RFC 6901-encoded text with the leading `/`, as in
  `resolve::reference_name` (`refKey?`), so `#/$defs/a~1b` and `#/$defs/a/b`
  are distinct keys. A boolean is a schema, at a component root too, and is
  left as written.
* Numbers compare by `Lean.Json`'s rendering, not `serde_json`'s identity
  (`1` vs `1.0`, integers past `u64`): not specified.
* Endpoints match on `(METHOD, path)` only (moves are not paired, as in
  v1 output), over the Paths Object and then the Webhooks Object (#167): a
  webhook's `path` is the identity string `webhooks/NAME`, and every key of
  `webhooks` is a webhook, `x-…` included. A use is a non-body parameter (by
  `(name, in)`, then a location change), the request body, or a response
  status present on both sides, with the schemas `diff/mod.rs` takes for them
  (`uses`); a body or response with several media types is one use per media
  type both sides declare (`perMedia`, #154), and a media type one side lacks
  is a `MediaRec` with the media-type rows of `Severity.lean`. Schemas are
  read as `models::Schema` deserialisation leaves them (`schemaNorm`).
* A webhook's direction is inverted (#167): its body and parameters are
  provider-written and so response-directional, its responses
  request-directional (`endpointUses`). The media-type rows are the same in
  both columns, so a `MediaRec` needs no surface.
* References are hops only at schema positions of the `diff_values` grammar
  (`Node`); elsewhere (`default`, `if`, `$defs`, ...) they are
  inlined (#186, see above).
* Not modelled: parameter, request-body and response `$ref`s, non-object
  component targets beyond "compare as written", Swagger 2
  `consumes`/`produces`, and everything outside schema comparison
  (structural endpoint changes) except the media types a matched body or
  response gains or loses (`mediaChanges`, #154).

## Layout

The model is split into parts, each in `namespace Vimanam.RefDiff`, so the
fully qualified names are unchanged: `RefDiffJson.lean` (`J` and the pointer
token codec), `RefDiffSchema.lean` (`schemaNorm`, `parsesAsSchema`, `canon`),
`RefDiffRefs.lean` (`refKey?`, `Side`, `side`, `merge`, `inline`),
`RefDiffWalk.lean` (`Ch`, `Hop`, `Out`, `go` and its helpers),
`RefDiffUses.lean` (endpoints, parameters, bodies, media types),
`RefDiffViews.lean` (`Rec`, `grouped`, `perPathUse`, the removal overlay) and
`RefDiffGuards.lean` (every `#guard`). This file imports them and defines
nothing.
-/
import VimanamProofs.RefDiffJson
import VimanamProofs.RefDiffSchema
import VimanamProofs.RefDiffRefs
import VimanamProofs.RefDiffWalk
import VimanamProofs.RefDiffUses
import VimanamProofs.RefDiffViews
import VimanamProofs.RefDiffGuards

