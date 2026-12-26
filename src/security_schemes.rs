//! Reads a document's security schemes, wherever their `$ref`s lead.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::sync::Arc;

use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use crate::diff::encode_json_pointer_token;
use crate::models::{
    OpenApiSpec, SchemeReference, SecurityDefinition, SecurityRequirement, SourceNode,
    SourceSyntax, UnresolvedReason, UnresolvedReference, read_source,
};
use crate::utils::{cut, decode_json_pointer_token, is_note, percent_decoded, scalar_text};

/// Longest text that a `$ref` shows of the scheme it names, in characters: any
/// number of them can name one scheme, whose own line has all of it.
const MAX_REFERENCED_TEXT: usize = 200;

/// Most values copied from outside the maps of schemes. References can name an
/// object and every object inside it, each of which is copied; a definition has
/// a handful of fields.
const MAX_COPIED_VALUES: usize = 50_000;

/// The document's security schemes, `components.securitySchemes` and then
/// Swagger 2's `securityDefinitions`: their definitions, and their lines in
/// the `## Authentication` section. The map that belongs to the document's
/// version decides; the other one only adds names that it does not declare.
///
/// A scheme with a `$ref` to anything in the document shares its definition,
/// and its description unless the reference has one (OAS 3.1.1 §4.8.23). What
/// else stands beside a `$ref` is kept apart. Each reference is followed once,
/// however many schemes lead through it. A `$ref` in the place of `flows` or
/// of one flow is replaced by what it names.
///
/// Both results keep the order of the document, so that output is
/// deterministic.
pub(crate) fn extract_security_schemes(
    spec: &OpenApiSpec,
    source: (&str, SourceSyntax),
) -> (
    IndexMap<String, SecurityDefinition>,
    IndexMap<String, String>,
) {
    let tree = OnceCell::new();
    let mut reader = Reader {
        maps: [
            (COMPONENTS, components(spec)),
            (DEFINITIONS, definitions(spec)),
        ],
        tree: &|| {
            tree.get_or_init(|| read_source(source.0, source.1))
                .as_ref()
        },
        copied: HashMap::new(),
        budget: MAX_COPIED_VALUES,
        targets: HashMap::new(),
        with_flows: HashMap::new(),
    };
    let swagger_2 = matches!(&spec.spec_version, Some(version) if version.starts_with('2'));

    let mut schemes: IndexMap<String, SecurityDefinition> = IndexMap::new();
    let mut lines = IndexMap::new();
    for map in 0..reader.maps.len() {
        let (section, entries) = &reader.maps[map];
        let section = *section;
        let decides = swagger_2 == (section == DEFINITIONS);
        let entries: Vec<(String, Arc<Value>)> = entries
            .iter()
            .filter(|(name, _)| decides || !schemes.contains_key(*name))
            .map(|(name, written)| (name.clone(), written.clone()))
            .collect();
        for (name, written) in entries {
            let target = reader.follow(&written);
            let definition = target.definition.unwrap_or_else(|| written.clone());
            let (definition, no_flows) = reader.with_flows(&definition);
            // Swagger 2's map is not checked when the document is parsed.
            if written.is_object() {
                let text = |key: &str, text: &str| {
                    if written.get(key).is_some() {
                        text.to_string()
                    } else {
                        cut(text, MAX_REFERENCED_TEXT).into_owned()
                    }
                };
                let description = text("description", &target.description.unwrap_or_default());
                let kind = definition.get("type").and_then(scalar_text);
                let kind = text("type", &kind.unwrap_or("unknown".into()));
                lines.insert(name.clone(), format!("{description} ({kind})"));
            }
            let pointer = pointer(section, &name);
            schemes.insert(
                name,
                SecurityDefinition {
                    pointer,
                    definition,
                    reference: target.reference,
                    unresolved: target.unresolved.or(no_flows),
                },
            );
        }
    }
    (schemes, lines)
}

/// Adds the names that `security` uses and `schemes` does not have, when the
/// document has a `$ref` in the place of `components` or of a map of schemes.
/// That is not OpenAPI, and nothing else reads it either, but the comparison
/// has to say that it does not know them.
pub(crate) fn add_schemes_elsewhere<'a>(
    schemes: &mut IndexMap<String, SecurityDefinition>,
    spec: &OpenApiSpec,
    security: impl Iterator<Item = &'a SecurityRequirement>,
) {
    let components = spec.components.as_ref();
    let components = components.and_then(|components| components.extensions.get("$ref"));
    let definitions = spec.extensions.get("securityDefinitions");
    let places = [
        (COMPONENTS, components),
        (DEFINITIONS, definitions.and_then(|map| map.get("$ref"))),
    ];
    let Some((section, written)) = places
        .into_iter()
        .find_map(|(section, reference)| Some((section, reference.filter(|it| it.is_string())?)))
    else {
        return;
    };
    let reference = written.as_str().unwrap_or_default();
    let unresolved = UnresolvedReference::new(reference, UnresolvedReason::NotAScheme);
    let definition = Arc::new(json!({"$ref": written}));
    for (name, _) in security.flat_map(|alternative| alternative.iter()) {
        if !schemes.contains_key(name) {
            let scheme = SecurityDefinition {
                pointer: pointer(section, name),
                definition: definition.clone(),
                reference: None,
                unresolved: Some(unresolved.clone()),
            };
            schemes.insert(name.clone(), scheme);
        }
    }
}

/// The JSON pointer of scheme `name`.
fn pointer(section: &str, name: &str) -> String {
    let section = section.trim_start_matches('#');
    format!("{section}{}", encode_json_pointer_token(name))
}

const COMPONENTS: &str = "#/components/securitySchemes/";
const DEFINITIONS: &str = "#/securityDefinitions/";

type Entries = IndexMap<String, Arc<Value>>;

fn components(spec: &OpenApiSpec) -> Entries {
    let components = spec.components.as_ref();
    let schemes = components.and_then(|components| components.security_schemes.as_ref());
    let schemes = schemes.into_iter().flatten();
    schemes
        .map(|(name, written)| (name.clone(), Arc::new(written.clone().into())))
        .collect()
}

fn definitions(spec: &OpenApiSpec) -> Entries {
    let definitions = spec.extensions.get("securityDefinitions");
    let definitions = definitions.and_then(Value::as_object);
    let definitions = definitions.into_iter().flatten();
    definitions
        .map(|(name, written)| (name.clone(), Arc::new(written.clone())))
        .collect()
}

/// What an entry, or anything it leads through, leads to.
#[derive(Clone, Default)]
struct Target {
    /// The end of the chain; `None` when it has none.
    definition: Option<Arc<Value>>,
    /// The references on the way.
    reference: Option<Arc<SchemeReference>>,
    /// The nearest description on the way.
    description: Option<Arc<str>>,
    /// Why the end is another reference, or there is none.
    unresolved: Option<Arc<UnresolvedReference>>,
}

struct Reader<'r, 's> {
    maps: [(&'static str, Entries); 2],
    /// The document as written, parsed when a reference leads out of the maps.
    tree: &'r dyn Fn() -> Option<&'r SourceNode<'s>>,
    /// Copies of what references name outside the maps, by its address; `None`
    /// for what is too large.
    copied: HashMap<*const SourceNode<'s>, Option<Arc<Value>>>,
    budget: usize,
    /// By the address of what leads there, so that a chain is walked once.
    targets: HashMap<*const Value, Target>,
    /// The definitions with their flows, by address.
    with_flows: HashMap<*const Value, WithFlows>,
}

/// A definition whose flows are written out, and the first `$ref` that could
/// not be.
type WithFlows = (Arc<Value>, Option<Arc<UnresolvedReference>>);

impl Reader<'_, '_> {
    fn follow(&mut self, written: &Arc<Value>) -> Target {
        let mut path: Vec<Arc<Value>> = Vec::new();
        let mut at = written.clone();
        let mut target = loop {
            if let Some(target) = self.targets.get(&Arc::as_ptr(&at)) {
                break target.clone();
            }
            let Some(reference) = reference_in(&at) else {
                let target = Target {
                    description: description(&at),
                    definition: Some(at.clone()),
                    ..Target::default()
                };
                self.targets.insert(Arc::as_ptr(&at), target.clone());
                break target;
            };
            let unresolved = |reason| Some(UnresolvedReference::new(reference, reason));
            match self.find(reference) {
                Ok(next) => {
                    // What a circle comes back to.
                    let circle = Target {
                        unresolved: unresolved(UnresolvedReason::Circular),
                        ..Target::default()
                    };
                    self.targets.insert(Arc::as_ptr(&at), circle);
                    path.push(at);
                    at = next;
                }
                Err(reason) => {
                    let target = Target {
                        description: description(&at),
                        definition: Some(at.clone()),
                        unresolved: unresolved(reason),
                        ..Target::default()
                    };
                    self.targets.insert(Arc::as_ptr(&at), target.clone());
                    break target;
                }
            }
        };
        for step in path.into_iter().rev() {
            if target.definition.is_some() {
                let mut beside = step.as_object().cloned().unwrap_or_default();
                beside.shift_remove("$ref");
                target.reference = Some(Arc::new(SchemeReference {
                    beside,
                    next: target.reference,
                }));
            }
            target.description = description(&step).or(target.description);
            self.targets.insert(Arc::as_ptr(&step), target.clone());
        }
        target
    }

    fn with_flows(&mut self, definition: &Arc<Value>) -> WithFlows {
        if let Some(known) = self.with_flows.get(&Arc::as_ptr(definition)) {
            return known.clone();
        }
        let flows = definition.get("flows").and_then(Value::as_object);
        let referenced = flows.is_some_and(|flows| {
            flows.get("$ref").is_some_and(Value::is_string)
                || flows
                    .iter()
                    .any(|(name, flow)| !is_note(name) && reference_in(flow).is_some())
        });
        let mut written_out = definition.clone();
        let mut unresolved = None;
        if referenced {
            let mut copy = (**definition).clone();
            let flows = &mut copy["flows"];
            unresolved = self.write_out(flows).err();
            let flows = flows.as_object_mut().into_iter().flatten();
            for (_, flow) in flows.filter(|(name, _)| !is_note(name)) {
                unresolved = unresolved.or(self.write_out(flow).err());
            }
            written_out = Arc::new(copy);
        }
        // The definition may be a reference itself, which cannot be followed.
        if reference_in(definition).is_none() {
            unresolved = unresolved.or_else(|| {
                let reference = nested_reference(&written_out)?;
                Some(UnresolvedReference::new(
                    reference,
                    UnresolvedReason::NotAScheme,
                ))
            });
        }
        let found = (written_out, unresolved);
        self.with_flows
            .insert(Arc::as_ptr(definition), found.clone());
        found
    }

    /// Replaces a `$ref` in `written` by the fields of what it names. Those
    /// beside a reference on the way count, the nearest first.
    fn write_out(&mut self, written: &mut Value) -> Result<(), Arc<UnresolvedReference>> {
        let Some(reference) = reference_in(written) else {
            return Ok(());
        };
        let failed = |reason| UnresolvedReference::new(reference, reason);
        let named = self.find(reference).map_err(failed)?;
        let target = self.follow(&named);
        if let Some(unresolved) = target.unresolved {
            return Err(unresolved);
        }
        let end = target.definition.as_deref().and_then(Value::as_object);
        let mut layers = vec![end.ok_or_else(|| failed(UnresolvedReason::Missing))?];
        let mut link = target.reference.as_deref();
        while let Some(reference) = link {
            layers.insert(1, &reference.beside);
            link = reference.next.as_deref();
        }
        layers.extend(written.as_object());
        let mut fields = Map::new();
        for layer in layers {
            self.budget = self
                .budget
                .checked_sub(1 + layer.values().map(values_in).sum::<usize>())
                .ok_or_else(|| failed(UnresolvedReason::TooLarge))?;
            let layer = layer.iter().filter(|(key, _)| *key != "$ref");
            fields.extend(layer.map(|(key, value)| (key.clone(), value.clone())));
        }
        *written = fields.into();
        Ok(())
    }

    /// The object that a `$ref` names.
    fn find(&mut self, reference: &str) -> Result<Arc<Value>, UnresolvedReason> {
        if !reference.starts_with('#') {
            return Err(UnresolvedReason::OtherDocument);
        }
        let entry = |reference: &str| {
            let (section, entries) = self
                .maps
                .iter()
                .find(|(section, _)| reference.starts_with(section))?;
            let name = &reference[section.len()..];
            (!name.contains('/'))
                .then(|| entries.get(&*decode_json_pointer_token(name)).cloned())
                .flatten()
        };
        let found = entry(reference).or_else(|| entry(&percent_decoded(reference)?));
        let found = match found {
            Some(entry) => entry,
            None => {
                let node = (self.tree)().and_then(|tree| tree.lookup_component(reference));
                let node = node.ok_or(UnresolvedReason::Missing)?;
                let budget = &mut self.budget;
                let copy = self.copied.entry(node).or_insert_with(|| {
                    let mut left = *budget;
                    let copy = node.to_value(&mut left)?;
                    *budget = left;
                    Some(Arc::new(copy))
                });
                copy.clone().ok_or(UnresolvedReason::TooLarge)?
            }
        };
        if found.is_object() {
            Ok(found)
        } else {
            Err(UnresolvedReason::NotAScheme)
        }
    }
}

fn reference_in(written: &Value) -> Option<&str> {
    written.get("$ref")?.as_str()
}

/// A `$ref` in the place of anything else that a definition says of a caller.
fn nested_reference(value: &Value) -> Option<&str> {
    match value {
        Value::Array(items) => items.iter().find_map(nested_reference),
        Value::Object(fields) => reference_in(value).or_else(|| {
            let mut fields = fields.iter().filter(|(key, _)| !is_note(key));
            fields.find_map(|(_, value)| nested_reference(value))
        }),
        _ => None,
    }
}

fn values_in(value: &Value) -> usize {
    1 + match value {
        Value::Array(items) => items.iter().map(values_in).sum(),
        Value::Object(fields) => fields.values().map(values_in).sum(),
        _ => 0,
    }
}

fn description(written: &Value) -> Option<Arc<str>> {
    let text = scalar_text(written.get("description")?);
    Some(text.unwrap_or_default().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(spec: &Value) -> crate::ApiDocumentation {
        crate::parse_openapi_bytes(&serde_json::to_vec(spec).unwrap(), "json", None).unwrap()
    }

    fn document(schemes: Value, more: Value) -> Value {
        let mut spec = json!({
            "openapi": "3.1.0", "info": {"title": "T", "version": "1"}, "paths": {},
            "components": {"securitySchemes": schemes},
        });
        for (key, value) in more.as_object().unwrap() {
            spec[key] = value.clone();
        }
        spec
    }

    /// The fields beside the references, nearest first.
    fn beside(definition: &SecurityDefinition) -> Vec<Map<String, Value>> {
        std::iter::successors(definition.reference.as_deref(), |link| link.next.as_deref())
            .map(|link| link.beside.clone())
            .collect()
    }

    #[test]
    fn a_reference_can_lead_anywhere_in_the_document() {
        let end = json!({"type": "http", "scheme": "bearer", "description": "end"});
        let spec = document(
            json!({
                "extension": {"$ref": "#/x-auth/a~1b/0", "x-first": 1},
                "encoded": {"$ref": "#/x-auth/a%2Fb/0"},
                "percent": {"$ref": "#/x-auth/a%7E1b/0"},
                "chain": {"$ref": "#/x-chain/one", "x-first": 1},
                "back": {"$ref": "#/x-chain/back"},
                "direct": end,
                "inner": {"$ref": "#/components/securitySchemes/direct/x-inner"},
            }),
            json!({
                "x-auth": {"a/b": [end]},
                "x-chain": {
                    "one": {"$ref": "#/x-chain/two", "x-second": 2, "description": "one"},
                    "two": {"$ref": "#/x-auth/a~1b/0", "x-third": 3},
                    "back": {"$ref": "#/components/securitySchemes/direct"},
                },
            }),
        );
        let doc = read(&spec);
        for name in ["extension", "percent", "chain", "back", "direct"] {
            let read = &doc.security_definitions[name];
            assert_eq!(*read.definition, end, "{name}");
            assert_eq!(read.unresolved, None, "{name}");
        }
        let chain = &doc.security_definitions["chain"];
        assert_eq!(
            json!(beside(chain)),
            json!([{"x-first": 1}, {"x-second": 2, "description": "one"}, {"x-third": 3}])
        );
        assert_eq!(chain.pointer, "/components/securitySchemes/chain");
        assert_eq!(doc.security_schemes["chain"], "one (http)");
        assert_eq!(doc.security_schemes["extension"], "end (http)");
        // One copy, however it is written.
        let definition = |name: &str| Arc::as_ptr(&doc.security_definitions[name].definition);
        assert_eq!(definition("extension"), definition("percent"));
        assert_eq!(definition("extension"), definition("chain"));
        // A fragment is decoded before it is split at each `/` (RFC 6901 §6).
        for name in ["encoded", "inner"] {
            let unresolved = doc.security_definitions[name].unresolved.as_ref();
            assert_eq!(unresolved.unwrap().reason, UnresolvedReason::Missing);
        }
    }

    #[cfg(feature = "yaml")]
    #[test]
    fn yaml_references_are_followed_too() {
        let spec = "openapi: 3.1.0\ninfo: {title: T, version: '1'}\npaths: {}\n\
                    components: {securitySchemes: {u: {$ref: '#/x-sec/x'}}}\n\
                    x-sec: {x: {type: apiKey, in: query, name: 5}}\n";
        let doc = crate::parse_openapi_bytes(spec.as_bytes(), "yaml", None).unwrap();
        assert_eq!(
            *doc.security_definitions["u"].definition,
            json!({"type": "apiKey", "in": "query", "name": 5})
        );
    }

    #[test]
    fn what_cannot_be_resolved_says_why() {
        let spec = document(
            json!({
                "other": {"$ref": "auth.json#/key"},
                "missing": {"$ref": "#/x-none"},
                "whole": {"$ref": "#"},
                "anchor": {"$ref": "#key"},
                "text": {"$ref": "#/info/title"},
                "itself": {"$ref": "#/components/securitySchemes/itself"},
                "circle": {"$ref": "#/x-circle"},
                "into": {"$ref": "#/components/securitySchemes/circle"},
                "behind": {"$ref": "#/components/securitySchemes/other", "x-a": 1},
            }),
            json!({"x-circle": {"$ref": "#/components/securitySchemes/circle"}}),
        );
        let doc = read(&spec);
        let written = &spec["components"]["securitySchemes"];
        for (name, reference, reason, definition) in [
            (
                "other",
                "auth.json#/key",
                UnresolvedReason::OtherDocument,
                "other",
            ),
            ("missing", "#/x-none", UnresolvedReason::Missing, "missing"),
            ("whole", "#", UnresolvedReason::Missing, "whole"),
            ("anchor", "#key", UnresolvedReason::Missing, "anchor"),
            ("text", "#/info/title", UnresolvedReason::NotAScheme, "text"),
            (
                "itself",
                "#/components/securitySchemes/itself",
                UnresolvedReason::Circular,
                "itself",
            ),
            ("circle", "#/x-circle", UnresolvedReason::Circular, "circle"),
            ("into", "#/x-circle", UnresolvedReason::Circular, "into"),
            (
                "behind",
                "auth.json#/key",
                UnresolvedReason::OtherDocument,
                "other",
            ),
        ] {
            let read = &doc.security_definitions[name];
            let unresolved = read.unresolved.as_ref().unwrap();
            assert_eq!(
                (&*unresolved.reference, unresolved.reason),
                (reference, reason)
            );
            assert_eq!(*read.definition, written[definition], "{name}");
        }
        assert_eq!(
            json!(beside(&doc.security_definitions["behind"])),
            json!([{"x-a": 1}])
        );
    }

    #[test]
    fn references_in_flows_are_replaced() {
        let oauth = |flows: Value| json!({"type": "oauth2", "flows": flows});
        let spec = document(
            json!({
                "flows": oauth(json!({"$ref": "#/x-flows"})),
                "flow": oauth(json!({"password": {"$ref": "#/x-flow", "scopes": {"r": ""}}})),
                "behind": {"$ref": "#/components/securitySchemes/flow"},
                "other": oauth(json!({"password": {"$ref": "auth.json"}})),
                "missing": oauth(json!({"$ref": "#/x-none"})),
                "circle": oauth(json!({"$ref": "#/x-circle"})),
                "through": oauth(json!({"password": {"$ref": "#/x-through", "refreshUrl": "1"}})),
                "nested": {"type": "apiKey", "in": "query", "name": {"$ref": "#/x-end"}},
                "note": {"type": "mutualTLS", "x-note": {"$ref": "#/x-none"}},
                "flow note": oauth(json!({"password": {"$ref": "#/x-end"}, "x-flow": {"$ref": "a"}})),
            }),
            json!({
                "x-flows": {"password": {"$ref": "#/x-flow"}, "implicit": {}},
                "x-flow": {"$ref": "#/x-end"},
                "x-end": {"tokenUrl": "t", "scopes": {}},
                "x-circle": {"$ref": "#/x-circle"},
                "x-through": {"$ref": "#/x-further", "tokenUrl": "2", "refreshUrl": "2"},
                "x-further": {"$ref": "#/x-end", "tokenUrl": "3", "authorizationUrl": "3"},
            }),
        );
        let doc = read(&spec);
        let flows = |name: &str| doc.security_definitions[name].definition["flows"].clone();
        assert_eq!(
            flows("flows"),
            json!({"password": {"tokenUrl": "t", "scopes": {}}, "implicit": {}})
        );
        let flow = json!({"password": {"tokenUrl": "t", "scopes": {"r": ""}}});
        assert_eq!([flows("flow"), flows("behind")], [flow.clone(), flow]);
        // The nearest value of each field.
        assert_eq!(
            flows("through"),
            json!({"password": {
                "tokenUrl": "2", "scopes": {}, "authorizationUrl": "3", "refreshUrl": "1"
            }})
        );
        for name in ["note", "flow note"] {
            assert!(
                doc.security_definitions[name].unresolved.is_none(),
                "{name}"
            );
        }
        for (name, reason) in [
            ("nested", UnresolvedReason::NotAScheme),
            ("other", UnresolvedReason::OtherDocument),
            ("missing", UnresolvedReason::Missing),
            ("circle", UnresolvedReason::Circular),
        ] {
            let read = &doc.security_definitions[name];
            assert_eq!(read.unresolved.as_ref().unwrap().reason, reason, "{name}");
            assert_eq!(
                *read.definition,
                spec["components"]["securitySchemes"][name]
            );
        }
    }

    #[test]
    fn schemes_elsewhere_are_not_known() {
        let mut spec = document(
            json!({}),
            json!({"security": [{"a": []}, {"a": [], "b": []}]}),
        );
        spec["paths"] = json!({"/x": {"get": {"security": [{"c": []}]}}});
        assert!(read(&spec).security_definitions.is_empty());
        spec["components"] = json!({"$ref": "#/x-components"});
        let doc = read(&spec);
        let mut names: Vec<_> = doc.security_definitions.keys().collect();
        names.sort();
        assert_eq!(names, ["a", "b", "c"]);
        let read = &doc.security_definitions["c"];
        assert_eq!(read.pointer, "/components/securitySchemes/c");
        assert_eq!(
            read.unresolved.as_ref().unwrap().reference,
            "#/x-components"
        );
        assert!(doc.security_schemes.is_empty());
    }

    #[test]
    fn a_scheme_is_an_object() {
        for written in [json!("x"), json!(null), json!([])] {
            let spec = document(json!({"a": written}), json!({}));
            let bytes = serde_json::to_vec(&spec).unwrap();
            assert!(crate::parse_openapi_bytes(&bytes, "json", None).is_err());
        }
    }

    #[test]
    fn the_map_of_the_version_decides() {
        let [key, bearer] = [json!({"type": "apiKey"}), json!({"type": "http"})];
        let mut spec = document(
            json!({"both": key, "components": key}),
            json!({"securityDefinitions": {"both": bearer, "definitions": bearer}}),
        );
        let doc = read(&spec);
        let lines: Vec<_> = doc.security_schemes.iter().collect();
        assert_eq!(
            json!(lines),
            json!([
                ["both", " (apiKey)"],
                ["components", " (apiKey)"],
                ["definitions", " (http)"]
            ])
        );
        assert_eq!(
            doc.security_definitions["both"].pointer,
            "/components/securitySchemes/both"
        );
        spec.as_object_mut().unwrap().remove("openapi");
        spec["swagger"] = json!("2.0");
        let doc = read(&spec);
        assert_eq!(doc.security_schemes["both"], " (http)");
        assert_eq!(doc.security_schemes["components"], " (apiKey)");
        assert_eq!(
            doc.security_definitions["both"].pointer,
            "/securityDefinitions/both"
        );
    }

    #[test]
    fn long_chains_and_nested_targets_stay_cheap() {
        // Every link leads through all that follow.
        let links = 10_000;
        let schemes: Map<String, Value> = (0..links)
            .map(|at| (format!("u{at}"), json!({"$ref": format!("#/x-sec/c{at}")})))
            .collect();
        let mut chain: Map<String, Value> = (0..links - 1)
            .map(|at| {
                let next = format!("#/x-sec/c{}", at + 1);
                (format!("c{at}"), json!({"$ref": next, "x-at": at}))
            })
            .collect();
        chain.insert(format!("c{}", links - 1), json!({"type": "mutualTLS"}));
        let doc = read(&document(schemes.into(), json!({"x-sec": chain})));
        assert_eq!(beside(&doc.security_definitions["u0"]).len(), links);
        drop(doc);

        // 100 objects inside each other, the innermost one large.
        let mut nested = json!({"type": "mutualTLS", "x-list": vec![0; 10_000]});
        for _ in 0..100 {
            nested = json!({"type": "mutualTLS", "a": nested});
        }
        let schemes: Map<String, Value> = (0..100)
            .map(|depth| {
                let pointer = format!("#/x-sec{}", "/a".repeat(depth));
                (format!("u{depth}"), json!({"$ref": pointer}))
            })
            .collect();
        let doc = read(&document(schemes.into(), json!({"x-sec": nested})));
        let too_large = |definition: &SecurityDefinition| {
            let unresolved = definition.unresolved.as_ref();
            unresolved.is_some_and(|it| it.reason == UnresolvedReason::TooLarge)
        };
        let refused = doc.security_definitions.values().filter(|it| too_large(it));
        assert_eq!(refused.count(), 96);
    }
}
