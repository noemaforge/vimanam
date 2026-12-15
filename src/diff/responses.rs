//! Response comparison by status code, then by media type.

use crate::markdown::response_schema;
use crate::models::{Endpoint, Schema};

use super::components::Components;
use super::media::{MediaStep, media_steps, per_media, response_entries};
use super::operations::schema_changes;
use super::{Change, ChangeKind, EndpointRef, SchemaUse, UseLocation};

/// Compares responses by status code, then the resolved schema of each status
/// present in both.
pub(super) fn diff_responses(
    endpoint: &EndpointRef,
    old_endpoint: &Endpoint,
    new_endpoint: &Endpoint,
    components: &mut Components,
    changes: &mut Vec<Change>,
) {
    for (status, old_response) in &old_endpoint.responses {
        let Some(new_response) = new_endpoint.responses.get(status) else {
            changes.push(Change {
                endpoint: endpoint.clone(),
                kind: ChangeKind::ResponseRemoved {
                    status: status.clone(),
                },
            });
            continue;
        };

        let old_entries = response_entries(old_response);
        let new_entries = response_entries(new_response);
        if !per_media(&old_entries, &new_entries) {
            compare_response(
                endpoint,
                status,
                None,
                response_schema(old_response),
                response_schema(new_response),
                components,
                changes,
            );
            continue;
        }
        for step in media_steps(&old_entries, &new_entries) {
            match step {
                MediaStep::Both(key, old_schema, new_schema) => compare_response(
                    endpoint,
                    status,
                    Some(key),
                    *old_schema,
                    *new_schema,
                    components,
                    changes,
                ),
                MediaStep::Removed(key) => changes.push(Change {
                    endpoint: endpoint.clone(),
                    kind: ChangeKind::ResponseMediaTypeRemoved {
                        status: status.clone(),
                        media_type: key.to_string(),
                    },
                }),
                MediaStep::Added(key) => changes.push(Change {
                    endpoint: endpoint.clone(),
                    kind: ChangeKind::ResponseMediaTypeAdded {
                        status: status.clone(),
                        media_type: key.to_string(),
                    },
                }),
            }
        }
    }

    for status in new_endpoint.responses.keys() {
        if !old_endpoint.responses.contains_key(status) {
            changes.push(Change {
                endpoint: endpoint.clone(),
                kind: ChangeKind::ResponseAdded {
                    status: status.clone(),
                },
            });
        }
    }
}

/// The schema changes of one response status, as one use (with its media
/// type when compared per media type).
fn compare_response(
    endpoint: &EndpointRef,
    status: &str,
    media_type: Option<&str>,
    old_schema: Option<&Schema>,
    new_schema: Option<&Schema>,
    components: &mut Components,
    changes: &mut Vec<Change>,
) {
    let media_type = media_type.map(str::to_string);
    let use_ = SchemaUse {
        endpoint: endpoint.clone(),
        location: UseLocation::Response {
            status: status.to_string(),
            media_type: media_type.clone(),
        },
    };
    for (change, fail_closed) in schema_changes(use_, old_schema, new_schema, components) {
        changes.push(Change {
            endpoint: endpoint.clone(),
            kind: ChangeKind::ResponseSchemaChanged {
                status: status.to_string(),
                media_type: media_type.clone(),
                change,
                fail_closed,
            },
        });
    }
}
