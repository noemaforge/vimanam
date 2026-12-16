//! Request-body comparison: the synthetic `in: body` parameters, one per media
//! type.

use crate::models::{Endpoint, Parameter};

use super::components::Components;
use super::media::{MediaStep, body_entries, media_steps, per_media};
use super::operations::{is_body, schema_changes};
use super::{Change, ChangeKind, EndpointRef, SchemaUse, UseLocation};

/// Compares the request bodies: the parser represents a body as a synthetic
/// `in: body` parameter, one per media type, compared media type by media
/// type or by their first ones (see the module docs, "Media types").
pub(super) fn diff_request_body(
    endpoint: &EndpointRef,
    old_endpoint: &Endpoint,
    new_endpoint: &Endpoint,
    components: &mut Components,
    changes: &mut Vec<Change>,
) {
    let old_body = old_endpoint.parameters.iter().find(|p| is_body(p));
    let new_body = new_endpoint.parameters.iter().find(|p| is_body(p));

    match (old_body, new_body) {
        (None, None) => {}
        (Some(old_body), None) => changes.push(Change {
            endpoint: endpoint.clone(),
            kind: ChangeKind::ParameterRemoved {
                name: old_body.name.clone(),
                location: old_body.parameter_in.clone(),
            },
        }),
        (None, Some(new_body)) => changes.push(Change {
            endpoint: endpoint.clone(),
            kind: ChangeKind::ParameterAdded {
                name: new_body.name.clone(),
                location: new_body.parameter_in.clone(),
                required: new_body.required.unwrap_or(false),
            },
        }),
        (Some(old_body), Some(new_body)) => {
            let old_required = old_body.required.unwrap_or(false);
            let new_required = new_body.required.unwrap_or(false);
            if old_required != new_required {
                changes.push(Change {
                    endpoint: endpoint.clone(),
                    kind: ChangeKind::ParameterRequiredChanged {
                        name: new_body.name.clone(),
                        location: new_body.parameter_in.clone(),
                        now_required: new_required,
                    },
                });
            }

            let old_entries = body_entries(old_endpoint);
            let new_entries = body_entries(new_endpoint);
            if !per_media(&old_entries, &new_entries) {
                compare_body(endpoint, old_body, new_body, None, components, changes);
                return;
            }
            for step in media_steps(&old_entries, &new_entries) {
                match step {
                    MediaStep::Both(key, old_param, new_param) => compare_body(
                        endpoint,
                        old_param,
                        new_param,
                        Some(key),
                        components,
                        changes,
                    ),
                    MediaStep::Removed(key) => changes.push(Change {
                        endpoint: endpoint.clone(),
                        kind: ChangeKind::RequestMediaTypeRemoved {
                            media_type: key.to_string(),
                        },
                    }),
                    MediaStep::Added(key) => changes.push(Change {
                        endpoint: endpoint.clone(),
                        kind: ChangeKind::RequestMediaTypeAdded {
                            media_type: key.to_string(),
                        },
                    }),
                }
            }
        }
    }
}

/// The schema changes between two body parameters, as one use (with its
/// media type when compared per media type).
fn compare_body(
    endpoint: &EndpointRef,
    old_body: &Parameter,
    new_body: &Parameter,
    media_type: Option<&str>,
    components: &mut Components,
    changes: &mut Vec<Change>,
) {
    let media_type = media_type.map(str::to_string);
    let use_ = SchemaUse {
        endpoint: endpoint.clone(),
        location: UseLocation::RequestBody {
            name: new_body.name.clone(),
            media_type: media_type.clone(),
        },
    };
    for (change, fail_closed) in schema_changes(
        use_,
        old_body.schema.as_ref(),
        new_body.schema.as_ref(),
        components,
    ) {
        changes.push(Change {
            endpoint: endpoint.clone(),
            kind: ChangeKind::RequestSchemaChanged {
                media_type: media_type.clone(),
                change,
                fail_closed,
            },
        });
    }
}
