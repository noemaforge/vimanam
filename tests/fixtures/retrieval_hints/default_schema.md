# Schema selection — Selected schemas

> Explicit schema read. Field selectors omit unselected sibling subtrees and their references; named-schema selectors retain complete schemas. Absence here does not mean absence from the spec.

## Root

| Field | Type | Required | Description |
|------|------|---------:|-------------|
| `Root` | object | - | Root metadata |
| `Root.selected` | array<ref Tag> | Yes | Chosen tags |
| `Root.selected[]` | [Tag](#schema-tag) | - | Tag metadata |
| `Root.other` | [Unrelated](#schema-unrelated) | Yes | - |
| `Root.deep` | object | No | - |
| `Root.deep.hop` | [Shared](#schema-shared) | No | - |
| `Root.shallow` | [Shared](#schema-shared) | No | - |
| `Root.a/b~c` | string | No | Escaped name; Enum: "alpha", "beta" |
| `Root.choice` | oneOf | No | - |
| `Root.choice.oneOf[0]` | integer | No | - |
| `Root.choice.oneOf[1]` | [Tag](#schema-tag) | No | Tag metadata |
| `Root.map` | object | No | - |
| `Root.map.*` | [Tag](#schema-tag) | - | Tag metadata |

Retrieve the complete named schema without selection/depth limits:

```sh
vimanam 'tests/fixtures/schema_selection_oas3.json' --schema 'Root' --no-report
```

## Schema Definitions

### Tag {#schema-tag}
| Field | Type | Required | Description |
|------|------|---------:|-------------|
| `Tag` | object | - | Tag metadata |
| `Tag.kind` | string | Yes | Tag kind; Enum: "FIRST", "SECOND" |
| `Tag.child` | [Tail](#schema-tail) | No | - |

### Unrelated {#schema-unrelated}
| Field | Type | Required | Description |
|------|------|---------:|-------------|
| `Unrelated` | object | - | - |
| `Unrelated.secret` | string | No | - |

### Shared {#schema-shared}
| Field | Type | Required | Description |
|------|------|---------:|-------------|
| `Shared` | object | - | - |
| `Shared.tail` | [Tail](#schema-tail) | No | - |

### Tail {#schema-tail}
| Field | Type | Required | Description |
|------|------|---------:|-------------|
| `Tail` | object | - | - |
| `Tail.stop` | boolean | No | - |
| `Tail.cycle` | [Root](#schema-root) | No | Root metadata |

### Root {#schema-root}
| Field | Type | Required | Description |
|------|------|---------:|-------------|
| `Root` | object | - | Root metadata |
| `Root.selected` | array<ref Tag> | Yes | Chosen tags |
| `Root.selected[]` | [Tag](#schema-tag) | - | Tag metadata |
| `Root.other` | [Unrelated](#schema-unrelated) | Yes | - |
| `Root.deep` | object | No | - |
| `Root.deep.hop` | [Shared](#schema-shared) | No | - |
| `Root.shallow` | [Shared](#schema-shared) | No | - |
| `Root.a/b~c` | string | No | Escaped name; Enum: "alpha", "beta" |
| `Root.choice` | oneOf | No | - |
| `Root.choice.oneOf[0]` | integer | No | - |
| `Root.choice.oneOf[1]` | [Tag](#schema-tag) | No | Tag metadata |
| `Root.map` | object | No | - |
| `Root.map.*` | [Tag](#schema-tag) | - | Tag metadata |

