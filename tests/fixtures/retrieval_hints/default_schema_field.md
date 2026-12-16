# Schema selection — Selected schemas

> Explicit schema read. Field selectors omit unselected sibling subtrees and their references; named-schema selectors retain complete schemas up to --schema-depth 1, with deeper branches replaced by retrieval commands. Absence here does not mean absence from the spec.

## Root\#/properties/selected

| Field | Type | Required | Description |
|------|------|---------:|-------------|
| `Root` | object | - | Root metadata |
| `Root.selected` | array<ref Tag> | Yes | Chosen tags; Omitted nested expansion at schema depth 1. Retrieve full detail: vimanam 'tests/fixtures/schema_selection_oas3.json' --schema-field 'Root#/properties/selected' --schema-depth 2 --no-report |

Retrieve the complete named schema without selection/depth limits:

```sh
vimanam 'tests/fixtures/schema_selection_oas3.json' --schema 'Root' --no-report
```

