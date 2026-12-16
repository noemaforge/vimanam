# GET /nodes/{nodeId}

[Overview](../index.md)

### Nodes_GetNode {#operation-d286d62b1bbcfe9b2dba620dd8f4403a7d4ac360056bd97e77bb420a64953fa4}
**Operation:** GET /nodes/{nodeId}
**Description:** Get node
**Operation ID:** `Nodes_GetNode`

#### Parameters
| Name | In | Required | Description |
|------|----|---------:|-------------|
| `nodeId` | path | Yes | - |

#### Responses
| Code | Type | Description |
|------|------|-------------|
| 200 | application/json | Node payload |

#### Request Schema
*No request schema available*

#### Response Schema
| Field | Type | Required | Description |
|------|------|---------:|-------------|
| ` (response body) ` | [Node](../schemas/node-24bdd8f8da0ffb5a79f843ff92e932a254db681c4b30816d1edbc5d3fd82e603.md) | - | - |


> This page omits examples under the requested options. Retrieve fuller detail (in a separate directory):

```sh
vimanam 'tests/fixtures/schema_refs_oas3.json' --split endpoint -o ./vimanam-full --detail full --include-schemas --include-examples --include-auth --operation 'GET /nodes/{nodeId}'
```


[Operation directory](index.md) · [Schema directory](../schemas/index.md)

