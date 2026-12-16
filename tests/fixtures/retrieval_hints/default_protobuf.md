# Protocol Buffers / gRPC

Native Protocol Buffers contract. RPC selectors use fully qualified method names; schemas use fully qualified type names.

API Version: 

## Services

- [grpc.health.v1.Health](#grpc-health-v1-health)
  * [grpc.health.v1.Health.Check](#grpc-health-v1-health-rpc-grpc-health-v1-health-check)
  * [grpc.health.v1.Health.Watch](#grpc-health-v1-health-rpc-grpc-health-v1-health-watch)

## grpc.health.v1.Health {#grpc-health-v1-health}

gRPC service
### grpc.health.v1.Health.Check {#grpc-health-v1-health-rpc-grpc-health-v1-health-check}
**Operation:** RPC grpc.health.v1.Health.Check
**Description:** If the requested service is unknown, the call will fail with status
NOT_FOUND.

unary; input `grpc.health.v1.HealthCheckRequest` → result `grpc.health.v1.HealthCheckResponse`
**Operation ID:** `grpc.health.v1.Health.Check`

#### Input
| Name | In | Required | Description |
|------|----|---------:|-------------|
| `grpc.health.v1.HealthCheckRequest` | message | Yes | RPC input message |

#### Result
| Result | Type | Description |
|------|------|-------------|
| result | application/json | grpc.health.v1.HealthCheckResponse |

#### Request Schema
| Field | Type | Required | Description |
|------|------|---------:|-------------|
| `(request body)` | ref grpc.health.v1.HealthCheckRequest | - | Protocol Buffers message; Omitted nested expansion at schema depth 0. Retrieve full detail: vimanam 'tests/fixtures/protobuf/health-v1.20.0.proto' -I 'tests/fixtures/protobuf' --schema 'grpc.health.v1.HealthCheckRequest' --schema-depth 1 --no-report |

#### Response Schema
| Field | Type | Required | Description |
|------|------|---------:|-------------|
| `(response body)` | ref grpc.health.v1.HealthCheckResponse | - | Protocol Buffers message; Omitted nested expansion at schema depth 0. Retrieve full detail: vimanam 'tests/fixtures/protobuf/health-v1.20.0.proto' -I 'tests/fixtures/protobuf' --schema 'grpc.health.v1.HealthCheckResponse' --schema-depth 1 --no-report |

### grpc.health.v1.Health.Watch {#grpc-health-v1-health-rpc-grpc-health-v1-health-watch}
**Operation:** RPC grpc.health.v1.Health.Watch
**Description:** Performs a watch for the serving status of the requested service.
The server will immediately send back a message indicating the current
serving status.  It will then subsequently send a new message whenever
the service's serving status changes.

If the requested service is unknown when the call is received, the
server will send a message setting the serving status to
SERVICE_UNKNOWN but will *not* terminate the call.  If at some
future point, the serving status of the service becomes known, the
server will send a new message with the service's serving status.

If the call terminates with status UNIMPLEMENTED, then clients
should assume this method is not supported and should not retry the
call.  If the call terminates with any other status (including OK),
clients should retry the call with appropriate exponential backoff.

server streaming; input `grpc.health.v1.HealthCheckRequest` → result `grpc.health.v1.HealthCheckResponse`
**Operation ID:** `grpc.health.v1.Health.Watch`

#### Input
| Name | In | Required | Description |
|------|----|---------:|-------------|
| `grpc.health.v1.HealthCheckRequest` | message | Yes | RPC input message |

#### Result
| Result | Type | Description |
|------|------|-------------|
| result | application/json | grpc.health.v1.HealthCheckResponse |

#### Request Schema
| Field | Type | Required | Description |
|------|------|---------:|-------------|
| `(request body)` | ref grpc.health.v1.HealthCheckRequest | - | Protocol Buffers message; Omitted nested expansion at schema depth 0. Retrieve full detail: vimanam 'tests/fixtures/protobuf/health-v1.20.0.proto' -I 'tests/fixtures/protobuf' --schema 'grpc.health.v1.HealthCheckRequest' --schema-depth 1 --no-report |

#### Response Schema
| Field | Type | Required | Description |
|------|------|---------:|-------------|
| `(response body)` | ref grpc.health.v1.HealthCheckResponse | - | Protocol Buffers message; Omitted nested expansion at schema depth 0. Retrieve full detail: vimanam 'tests/fixtures/protobuf/health-v1.20.0.proto' -I 'tests/fixtures/protobuf' --schema 'grpc.health.v1.HealthCheckResponse' --schema-depth 1 --no-report |

