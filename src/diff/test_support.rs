use serde_json::Value;

use super::*;

fn endpoint() -> EndpointRef {
    EndpointRef {
        method: "GET".into(),
        path: "/widgets".into(),
        surface: crate::models::OperationSurface::Path,
    }
}

pub(crate) fn change(kind: ChangeKind) -> Change {
    Change {
        endpoint: endpoint(),
        kind,
    }
}

pub(crate) fn added(pointer: &str, value: Value) -> ValueChange {
    ValueChange {
        pointer: pointer.into(),
        kind: ValueChangeKind::Added(value),
    }
}

pub(crate) fn removed(pointer: &str, value: Value) -> ValueChange {
    ValueChange {
        pointer: pointer.into(),
        kind: ValueChangeKind::Removed(value),
    }
}

pub(crate) fn changed(pointer: &str, old: Value, new: Value) -> ValueChange {
    ValueChange {
        pointer: pointer.into(),
        kind: ValueChangeKind::Changed { old, new },
    }
}

pub(crate) fn request(change: ValueChange) -> Severity {
    severity(&self::change(ChangeKind::RequestSchemaChanged {
        media_type: None,
        change,
        fail_closed: None,
    }))
}

pub(crate) fn response(change: ValueChange) -> Severity {
    severity(&self::change(ChangeKind::ResponseSchemaChanged {
        media_type: None,
        status: "200".into(),
        change,
        fail_closed: None,
    }))
}

/// The severity of `change` inside a shared component reached in
/// `direction`.
pub(crate) fn component(direction: Direction, change: ValueChange) -> Severity {
    severity(&self::change(ChangeKind::ComponentSchemaChanged {
        component: ComponentRef {
            old: "Widget".into(),
            new: "Widget".into(),
        },
        direction,
        change,
        negated: false,
        fail_closed: None,
        uses: vec![SchemaUse {
            endpoint: endpoint(),
            location: UseLocation::Response {
                media_type: None,
                status: "200".into(),
            },
        }],
    }))
}

pub(crate) fn parameter(change: ValueChange) -> Severity {
    severity(&self::change(ChangeKind::ParameterSchemaChanged {
        name: "limit".into(),
        location: "query".into(),
        change,
        fail_closed: None,
    }))
}
