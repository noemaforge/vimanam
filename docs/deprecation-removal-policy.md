# Deprecation-aware removals

`vimanam diff` can rate a previously deprecated removal **Needs review** after a minimum notice period. Existing clients can still depend on a deprecated contract. Review keeps the removal visible and lets the breaking gate pass when every breaking fact qualifies.

```sh
vimanam diff old.yaml new.yaml --fail-on-breaking \
    --deprecation-notice-days 30 \
    --old-snapshot-date 2024-02-01 --evaluation-date 2024-03-02
```

## Deprecation evidence and coverage

| Format | Supported removals and evidence | Other removals retain their original verdicts |
| --- | --- | --- |
| OpenAPI | An operation with literal `deprecated: true` on its old declaration, or a non-body parameter with that flag on its exact old declaration in a surviving operation. A local path-level parameter may supply the declaration if the operation inherits it. | Referenced path items and parameters, request/response schema properties (including 3.1 annotations), requiredness constraints, schema enum values, media types, responses, and named types. |
| GraphQL | A field (including a root operation), argument, input field or enum value with `@deprecated` in old SDL or `isDeprecated: true` on the corresponding old introspection member. | Types, root assignments and other declarations. An annotation on an argument, parent or sibling supplies evidence only for that subject. |
| Protobuf | An RPC, non-required field or enum value with the old native `deprecated` option. A field or value additionally needs its message or enum to survive, its old number to be vacant and reserved, and its old name absent from the surviving container. | Required fields, unreserved or reused numbers, moved labels or fields, and removed types and services, even with the native option set. |

## Notice and failure gate

- The positive integer `--deprecation-notice-days` enables the policy. Supply both dates as Gregorian calendar dates in `YYYY-MM-DD` form. The old snapshot date is the date by which the old spec, including the native deprecation marker, was available to clients. The evaluation date is the date at which you assess the removal. The dates are caller-provided evidence. The threshold includes the exact day the full notice period elapses.
- Either missing date, an interval shorter than the minimum, or reversed dates leaves a removal Breaking. An invalid flag value is a usage error. The clock, file timestamps, commit author and committer dates, `x-sunset`, header examples, HTTP `Sunset`/`Deprecation` declarations and free-text reasons supply no date evidence. The same two explicit dates work with Git-ref and file comparisons.
- An annotation introduced in the comparison supplies no old-side evidence. The reverse comparison assesses the addition under the existing addition rules, including an added required input which can independently be Breaking.
- The flag is optional. Default verdicts, output, IDs and gate behavior are unchanged. The policy is available for Markdown and v2 JSON. Explicit v1 JSON keeps its existing contract and rejects the policy. With the policy enabled, OpenAPI Markdown uses the same effective v2 verdicts as v2 JSON.
- Accept files (`--accept` / `--strict-accept`) compose with the policy: the policy runs first, then acceptance marks changes using their effective post-policy severity (an accepted downgraded removal counts as accepted review, not accepted breaking). `--evaluation-date` is shared by both features; standalone without `--deprecation-notice-days` it is used for accept expiry and leaves all removal-policy verdicts unchanged. Accepted changes are still reported (marked `(accepted)` and listed in `## Accepted changes (N)` in Markdown, with `accepted`/`accept_reason` in JSON), and `--strict-accept` fails with exit 1 after the report is written and flushed. The policy still rejects `--contract 1`.
- Each supported removal uses the exact old subject and uses the adapter's existing directional verdict as its starting point. OpenAPI schema removals retain their request/response classification. Records under `not`, records reached through shared schemas and fail-closed schema records retain their original verdicts. The policy keeps an OpenAPI operation or parameter removal Breaking if the old operation's nonempty ID appears at another new coordinate, including one omitted from the report. It also keeps the verdict when a newly introduced same-method path could be a move, based on whole version segments, template parameter names, or both. These checks apply in exact-path mode. A move reported after extension filtering keeps its original verdicts, including any parameter removals. Parameter location changes are outside the policy. Protobuf wire hazards retain their verdicts. Every record retains its original impact list and ID.

The policy only changes Breaking to Needs review. When the date or identity cannot be established from the supported evidence, the existing verdict applies.

## Accuracy checks on pinned release histories

The existing [OpenAPI benchmark](../scripts/benchmark-diff-accuracy.py) and
[GraphQL and Protobuf benchmark](../scripts/benchmark-diff-accuracy-formats.py)
pin the revisions and reference tools. Issue #211 also compared the
release binary from the parent of the policy commit with the policy build on those
same revisions. The opt-in comparisons used a one-day minimum and supplied
the old and new revision dates explicitly as the snapshot and evaluation dates.

| History | Comparisons | Observed effect |
| --- | --- | --- |
| Stripe OpenAPI | 15 release pairs | Default v2 JSON with omitted surfaces and default Markdown were byte-identical. Gate exits were unchanged. The opt-in run retained all 228 Breaking v2 facts and every ID. |
| GitHub GraphQL via Octokit | 8 consecutive schema diffs and 9 SDL/introspection comparisons | Default and opt-in JSON matched the baseline bytes. |
| OpenTelemetry Protobuf | 8 consecutive tag pairs, covering 81 file-pair diffs | Default and opt-in JSON matched the baseline bytes. |

These histories supplied no eligible removal under the initial policy. The
Lean-generated CLI pairs separately confirm real verdict and exit-code changes
for mature, exactly evidenced removals in each format.
