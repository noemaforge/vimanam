# Schema selection
API Version: 1

## Services

- [Roots](#roots)
  * [GetRoot](#roots-get-roots)

## Roots {#roots}
### GetRoot {#roots-get-roots}
**Operation:** GET /roots
**Operation ID:** `GetRoot`

#### Responses
| Code | Type | Description |
|------|------|-------------|
| 200 | application/json | Root response |

#### Request Schema
*No request schema available*

#### Response Schema
| Field | Type | Required | Description |
|------|------|---------:|-------------|
| `(response body)` | [Root](#schema-root) | - | Root metadata |

## Schema Definitions

### Root {#schema-root}
| Field | Type | Required | Description |
|------|------|---------:|-------------|
| `Root` | object | - | Root metadata |
| `Root.selected` | array<ref Tag> | Yes | Chosen tags |
| `Root.selected[]` | ref Tag | - | Tag metadata; Omitted nested expansion at schema depth 3. Retrieve full detail: vimanam 'tests/fixtures/schema_selection_oas3.json' --schema 'Tag' --schema-depth 3 --no-report |
| `Root.other` | [Unrelated](#schema-unrelated) | Yes | - |
| `Root.deep` | object | No | - |
| `Root.deep.hop` | [Shared](#schema-shared) | No | -; Omitted nested expansion at schema depth 3. Retrieve full detail: vimanam 'tests/fixtures/schema_selection_oas3.json' --schema 'Shared' --schema-depth 3 --no-report |
| `Root.shallow` | [Shared](#schema-shared) | No | - |
| `Root.a/b~c` | string | No | Escaped name |
| `Root.choice` | oneOf | No | - |
| `Root.choice.oneOf[0]` | integer | No | - |
| `Root.choice.oneOf[1]` | ref Tag | No | Tag metadata; Omitted nested expansion at schema depth 3. Retrieve full detail: vimanam 'tests/fixtures/schema_selection_oas3.json' --schema 'Tag' --schema-depth 3 --no-report |
| `Root.map` | object | No | - |
| `Root.map.*` | ref Tag | - | Tag metadata; Omitted nested expansion at schema depth 3. Retrieve full detail: vimanam 'tests/fixtures/schema_selection_oas3.json' --schema 'Tag' --schema-depth 3 --no-report |

### Unrelated {#schema-unrelated}
| Field | Type | Required | Description |
|------|------|---------:|-------------|
| `Unrelated` | object | - | -; Omitted nested expansion at schema depth 3. Retrieve full detail: vimanam 'tests/fixtures/schema_selection_oas3.json' --schema 'Unrelated' --schema-depth 3 --no-report |

### Shared {#schema-shared}
| Field | Type | Required | Description |
|------|------|---------:|-------------|
| `Shared` | object | - | -; Omitted nested expansion at schema depth 3. Retrieve full detail: vimanam 'tests/fixtures/schema_selection_oas3.json' --schema 'Shared' --schema-depth 3 --no-report |

