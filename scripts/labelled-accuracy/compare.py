"""Independent structural comparison of two raw contract documents.

This is the third source of candidates for the labelled accuracy benchmark, next
to Vimanam and the baseline tool. It shares no code with any of them and gives no
verdict: it lists what differs, so that a change every tool misses still gets a
label. Input is untrusted text. Nothing here executes it.

Each change is a dict:

    coordinate  stable key, unique in the pair
    op          added, removed, changed, renamed, respelled, ...
    before/after, info  what a labeller needs to see

OpenAPI coordinates are `METHOD /path`, plus ` ?in:name` for a parameter, ` >body`
for a request body, ` <status` for a response, or `Component@request` and
`Component@response` for a shared schema, then a JSON pointer.
GraphQL coordinates are schema coordinates plus `#aspect`. Protobuf coordinates
are full names, with `#number` for fields.

It lists differences in the contract, not every difference in the text.
Descriptions, titles, examples, `xml` and `x-*` extensions are left out. The names
of shared OpenAPI components that came or went aren't listed either: each place
that uses one is.
"""

from __future__ import annotations

import json
import re

METHODS = ("get", "put", "post", "delete", "options", "head", "patch", "trace", "query")
ANNOTATIONS = {"description", "title", "example", "examples", "externalDocs", "xml", "$comment", "summary"}
SCHEMA_MAPS = ("properties", "patternProperties", "$defs", "definitions", "dependentSchemas")
SCHEMA_LISTS = ("allOf", "anyOf", "oneOf", "prefixItems")
NO = object()


def esc(token: str) -> str:
    return str(token).replace("~", "~0").replace("/", "~1")


def canon(value) -> str:
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def strip(value, is_map: bool = False):
    """A schema without annotations. Property names are never treated as keywords."""
    if isinstance(value, dict):
        return {
            k: strip(v, not is_map and k in SCHEMA_MAPS)
            for k, v in value.items()
            if is_map or not (k in ANNOTATIONS or k.startswith("x-"))
        }
    if isinstance(value, list):
        return [strip(v) for v in value]
    return value


# ------------------------------------------------------------------ OpenAPI


class Spec:
    def __init__(self, doc: dict):
        self.doc = doc
        self.v2 = "swagger" in doc
        self.schemas = (doc.get("definitions") if self.v2 else (doc.get("components") or {}).get("schemas")) or {}
        self.prefix = "#/definitions/" if self.v2 else "#/components/schemas/"

    def resolve(self, node):
        seen = set()
        while isinstance(node, dict) and isinstance(node.get("$ref"), str):
            ref = node["$ref"]
            if ref in seen or not ref.startswith("#/"):
                return {}
            seen.add(ref)
            cur = self.doc
            for part in ref[2:].split("/"):
                part = part.replace("~1", "/").replace("~0", "~")
                cur = cur.get(part, {}) if isinstance(cur, dict) else {}
            node = cur
        return node if isinstance(node, dict) else {}

    def name(self, ref: str) -> str | None:
        if ref.startswith(self.prefix):
            return ref[len(self.prefix):].replace("~1", "/").replace("~0", "~")
        return None

    def security(self, op) -> list:
        value = op.get("security", self.doc.get("security"))
        return sorted((canon(x) for x in value or []))

    def content(self, node: dict, media: list | None) -> dict:
        if self.v2:
            return {m: node.get("schema") for m in (media or ["*"])} if node.get("schema") is not None else {}
        return {m: (c or {}).get("schema", {}) for m, c in (node.get("content") or {}).items()}

    def operations(self) -> dict:
        out = {}
        for surface in ("paths", "webhooks"):
            for path, item in (self.doc.get(surface) or {}).items():
                item = self.resolve(item)
                for method in METHODS:
                    if isinstance(item.get(method), dict):
                        out[(surface, method.upper(), path)] = self.operation(item, item[method])
        return out

    def operation(self, item: dict, op: dict) -> dict:
        params, body = {}, None
        for raw in list(item.get("parameters") or []) + list(op.get("parameters") or []):
            p = self.resolve(raw)
            if not p:
                continue
            if self.v2 and p.get("in") == "body":
                body = {"required": bool(p.get("required")),
                        "content": self.content(p, op.get("consumes", self.doc.get("consumes"))), "encoding": {}}
                continue
            content = {}
            if self.v2:
                schema = {k: v for k, v in p.items() if k not in ("name", "in", "required", "collectionFormat", "allowEmptyValue")}
            else:
                schema, content = p.get("schema"), self.content(p, None)
                if schema is None:
                    schema = next(iter(content.values()), {})
            attrs = {k: p[k] for k in ("style", "explode", "collectionFormat", "allowReserved", "allowEmptyValue", "deprecated") if k in p}
            if content:
                attrs["content"] = next(iter(content))
            params[(p.get("in"), p.get("name"))] = {"required": bool(p.get("required")), "schema": schema, "attrs": attrs}
        if not self.v2 and op.get("requestBody"):
            rb = self.resolve(op["requestBody"])
            body = {"required": bool(rb.get("required")), "content": self.content(rb, None),
                    "encoding": {m: strip((c or {}).get("encoding") or {}, True) for m, c in (rb.get("content") or {}).items()}}
        responses = {}
        for code, raw in (op.get("responses") or {}).items():
            r = self.resolve(raw)
            headers = {}
            for hname, h in (r.get("headers") or {}).items():
                h = self.resolve(h)
                headers[hname.lower()] = {"required": bool(h.get("required")),
                                          "schema": h.get("schema", {k: v for k, v in h.items() if k != "required"})}
            links = {k: strip(self.resolve(v)) for k, v in (r.get("links") or {}).items()}
            responses[str(code)] = {"content": self.content(r, op.get("produces", self.doc.get("produces"))), "headers": headers, "links": links}
        callbacks = {}
        for cname, callback in (op.get("callbacks") or {}).items():
            for expression, target in self.resolve(callback).items():
                target = {} if str(expression).startswith("x-") else self.resolve(target)
                for method in METHODS:
                    if isinstance(target.get(method), dict):
                        callbacks[(cname, method.upper(), expression)] = self.operation(target, target[method])
        return {
            "params": params, "body": body, "responses": responses, "security": self.security(op),
            "deprecated": bool(op.get("deprecated")), "operationId": op.get("operationId"),
            "tags": sorted(op.get("tags") or []), "servers": canon(op.get("servers", item.get("servers"))),
            "callbacks": callbacks,
        }


def refs(node, spec: Spec, out: set) -> set:
    if isinstance(node, dict):
        ref = node.get("$ref")
        if isinstance(ref, str) and (name := spec.name(ref)):
            out.add(name)
        for v in node.values():
            refs(v, spec, out)
    elif isinstance(node, list):
        for v in node:
            refs(v, spec, out)
    return out


def simplify(node, keywords=("allOf",)):
    """A composition with one member and nothing else structural is that member."""
    while isinstance(node, dict):
        kw = next((k for k in keywords if isinstance(node.get(k), list) and len(node[k]) == 1), None)
        extra = ("default", "nullable", "deprecated", "readOnly", "writeOnly") + (("discriminator",) if kw != "allOf" else ())
        if kw is None or set(node) - {kw, *extra} or not isinstance(node[kw][0], dict):
            break
        node = {**node[kw][0], **{k: v for k, v in node.items() if k not in (kw, "discriminator")}}
    return node


def in_all_of(node: dict) -> dict:
    """`$ref` with its siblings, written as an `allOf` with one member."""
    return {**{k: v for k, v in node.items() if k != "$ref"}, "allOf": [{"$ref": node["$ref"]}, *node.get("allOf", [])]}


def admitted(node) -> list | None:
    if "const" in node:
        return [canon(node["const"])]
    if isinstance(node.get("enum"), list):
        return sorted({canon(v) for v in node["enum"]})
    return None


def types(node) -> tuple[list, bool]:
    t = node.get("type")
    names = [t] if isinstance(t, str) else list(t or [])
    return sorted(x for x in names if x != "null"), "null" in names or node.get("nullable") is True


class OpenApi:
    def __init__(self, old: dict, new: dict):
        self.o, self.n = Spec(old), Spec(new)
        self.out: dict[str, dict] = {}

    def emit(self, coordinate, op, before=None, after=None, **info):
        key, i = coordinate, 2
        while key in self.out:
            key, i = f"{coordinate}~{i}", i + 1
        self.out[key] = {"coordinate": key, "op": op, "before": before, "after": after, "info": info}

    def walk(self, o, n, base: str, ptr: str, pairs: set, chain: frozenset = frozenset()):
        if not isinstance(o, dict) or not isinstance(n, dict):
            if canon(o) != canon(n):
                self.emit(base + ptr, "changed", o, n)
            return
        o, n = simplify(o), simplify(n)
        # `$ref: A` next to `allOf: [$ref: A, ...]` is an `allOf` with one member, so only the other members came or went.
        if "$ref" in o and "$ref" not in n and isinstance(n.get("allOf"), list):
            o = in_all_of(o)
        elif "$ref" in n and "$ref" not in o and isinstance(o.get("allOf"), list):
            n = in_all_of(n)
        ro, rn = o.get("$ref"), n.get("$ref")
        if ro and rn:
            a, b = self.o.name(ro), self.n.name(rn)
            if a and b:
                pairs.add((a, b))
            if ro != rn:
                self.emit(f"{base}{ptr}/$ref", "retargeted", a or ro, b or rn, same_shape=self.same_shape(ro, rn))
            o = {k: v for k, v in o.items() if k != "$ref"}
            n = {k: v for k, v in n.items() if k != "$ref"}
            if canon(o) == canon(n):
                return
        elif ro or rn:
            ref = ro or rn
            if ref in chain or len(chain) > 6:
                return
            chain = chain | {ref}
            # The component may live on inside the other side, as when `$ref: A` becomes `anyOf: [$ref: A, null]`.
            kept = (self.o if ro else self.n).name(ref)
            if kept in (refs(n, self.n, set()) if ro else refs(o, self.o, set())):
                pairs.add((kept, kept))
            if ro:
                self.emit(f"{base}{ptr}/$ref", "inlined", ro)
                o = {**strip(self.o.resolve(o)), **{k: v for k, v in o.items() if k != "$ref"}}
            else:
                self.emit(f"{base}{ptr}/$ref", "extracted", None, rn)
                n = {**strip(self.n.resolve(n)), **{k: v for k, v in n.items() if k != "$ref"}}
        if canon(o) == canon(n):
            for name in refs(o, self.o, set()):
                pairs.add((name, name))
            return
        # A schema that gains or loses a union is one restructuring, not a list of keyword edits.
        for kw in ("anyOf", "oneOf"):
            if (kw in o) != (kw in n):
                shape = ("type", "nullable", "format", "enum", "const", "items", "properties", "required", "anyOf", "oneOf", "allOf",
                         "additionalProperties", "pattern", "minLength", "maxLength", "minimum", "maximum", "$ref")
                self.emit(f"{base}{ptr}/{kw}", "restructured", {k: o[k] for k in shape if k in o}, {k: n[k] for k in shape if k in n})
                self.shared(o, n, pairs)
                o = {k: v for k, v in o.items() if k not in shape}
                n = {k: v for k, v in n.items() if k not in shape}
                break
        self.keywords(o, n, base, ptr, pairs, chain)

    def shared(self, o, n, pairs: set):
        """Components named on both sides of an edit that is reported as a whole."""
        pairs.update((name, name) for name in refs(o, self.o, set()) & refs(n, self.n, set()))

    def same_shape(self, ro: str, rn: str) -> bool:
        return canon(strip(self.o.resolve({"$ref": ro}))) == canon(strip(self.n.resolve({"$ref": rn})))

    def keywords(self, o, n, base, ptr, pairs, chain):
        handled = {"type", "nullable", "enum", "const", "required", "properties"}
        (to, no_), (tn, nn) = types(o), types(n)
        if to and tn and not set(to) & set(tn) and {"object", "array"} & (set(to) | set(tn)):
            # One value was replaced by another kind of value. What is inside each is not a separate change.
            self.emit(f"{base}{ptr}/type", "replaced", o, n)
            self.shared(o, n, pairs)
            return
        if to != tn:
            self.emit(f"{base}{ptr}/type", "changed", o.get("type"), n.get("type"))
        if no_ != nn:
            self.emit(f"{base}{ptr}/nullable", "changed", no_, nn)
        ao, an = admitted(o), admitted(n)
        if ao != an:
            if ao is None or an is None:
                self.emit(f"{base}{ptr}/enum", "added" if ao is None else "removed", ao, an)
            else:
                for v in sorted(set(ao) ^ set(an)):
                    self.emit(f"{base}{ptr}/enum/{esc(json.loads(v))}", "removed" if v in ao else "added")
        elif ao is not None and ("const" in o) != ("const" in n):
            self.emit(f"{base}{ptr}/enum", "respelled", ao, an)
        po, pn = o.get("properties") or {}, n.get("properties") or {}
        qo, qn = set(o.get("required") or []), set(n.get("required") or [])
        for name in list(po) + [k for k in pn if k not in po]:
            at = f"{ptr}/properties/{esc(name)}"
            if name not in pn:
                self.emit(base + at, "removed", po[name], required=name in qo)
            elif name not in po:
                self.emit(base + at, "added", None, pn[name], required=name in qn)
                continue
            else:
                self.walk(po[name], pn[name], base, at, pairs, chain)
        for name in sorted(qo ^ qn, key=str):
            if (name in po) == (name in pn):
                self.emit(f"{base}{ptr}/required/{esc(name)}", "removed" if name in qo else "added")
        for kw in sorted((set(o) | set(n)) - handled):
            a, b, at = o.get(kw, NO), n.get(kw, NO), f"{ptr}/{esc(kw)}"
            if a is not NO and b is not NO and canon(a) == canon(b):
                refs(a, self.o, found := set())
                pairs.update((x, x) for x in found)
            elif kw in SCHEMA_LISTS and isinstance(a, list) and isinstance(b, list):
                self.members(a, b, base, at, pairs, chain)
            elif kw in ("items", "additionalProperties", "not", "contains", "propertyNames") and isinstance(a, dict) and isinstance(b, dict):
                self.walk(a, b, base, at, pairs, chain)
            elif kw in SCHEMA_MAPS and isinstance(a, dict) and isinstance(b, dict):
                for name in sorted(set(a) | set(b)):
                    if name in a and name in b:
                        self.walk(a[name], b[name], base, f"{at}/{esc(name)}", pairs, chain)
                    else:
                        self.emit(f"{base}{at}/{esc(name)}", "removed" if name in a else "added", a.get(name), b.get(name))
            else:
                self.emit(base + at, "removed" if b is NO else "added" if a is NO else "changed",
                          None if a is NO else a, None if b is NO else b)

    def members(self, a, b, base, at, pairs, chain):
        left, right = list(enumerate(a)), list(enumerate(b))
        for i, x in list(left):
            j = next((j for j, y in right if canon(y) == canon(x)), None)
            if j is not None:
                pairs.update((r, r) for r in refs(x, self.o, set()))
                left.remove((i, x))
                right.remove((j, b[j]))
        same = lambda x: canon(simplify(x, ("allOf", "anyOf", "oneOf")))
        for i, x in list(left):
            j = next((j for j, y in right if same(y) == same(x)), None)
            if j is not None:
                pairs.update((r, r) for r in refs(x, self.o, set()))
                self.emit(f"{base}{at}/{j}", "respelled", x, b[j])
                left.remove((i, x))
                right.remove((j, b[j]))
        plain = lambda rows: all("$ref" not in x for _, x in rows if isinstance(x, dict))
        if len(left) == len(right) and plain(left) and plain(right):
            for (_, x), (j, y) in zip(left, right):
                self.walk(x, y, base, f"{at}/{j}", pairs, chain)
            return
        self.shared([x for _, x in left], [y for _, y in right], pairs)
        for i, x in left:
            self.emit(f"{base}{at}/{i}", "removed", x)
        for j, y in right:
            self.emit(f"{base}{at}/{j}", "added", None, y)

    def bodies(self, a: dict, b: dict, base: str, pairs: set):
        single = len(a) <= 1 and set(a) == set(b)
        for media in list(a) + [m for m in b if m not in a]:
            at = base if single else f"{base}[{media}]"
            if media not in b:
                self.emit(at, "removed", {"media": media})
            elif media not in a:
                self.emit(at, "added", None, {"media": media})
            elif self.o.v2 and self.n.v2 and media != next(m for m in a if m in b):
                continue  # Swagger 2 has one schema for every media type.
            else:
                self.walk(strip(a[media]), strip(b[media]), base if self.o.v2 else at, "", pairs)

    def compare(self) -> list[dict]:
        for key in ("servers", "host", "basePath", "schemes"):
            strip_docs = lambda v: [s.get("url") if isinstance(s, dict) else s for s in v] if isinstance(v, list) else v
            a, b = strip_docs(self.o.doc.get(key)), strip_docs(self.n.doc.get(key))
            if (a or "/") != (b or "/"):
                self.emit(f"#{key}", "changed", a, b)
        so = self.o.doc.get("securityDefinitions") or (self.o.doc.get("components") or {}).get("securitySchemes") or {}
        sn = self.n.doc.get("securityDefinitions") or (self.n.doc.get("components") or {}).get("securitySchemes") or {}
        for name in sorted(set(so) | set(sn)):
            a, b = strip(so.get(name)), strip(sn.get(name))
            if canon(a) != canon(b):
                self.emit(f"#security/{name}", "changed" if a and b else "removed" if a else "added", a, b)
        old, new = self.o.operations(), self.n.operations()
        label = lambda k: ("webhook " if k[0] == "webhooks" else "") + f"{k[1]} {k[2]}"
        shape = lambda k: (k[0], k[1], re.sub(r"\{[^}]*\}", "{}", k[2]))
        gone, fresh = [k for k in old if k not in new], [k for k in new if k not in old]
        matched = [(k, k) for k in old if k in new]
        by_shape = {shape(k): k for k in fresh}
        for k in gone:
            twin = by_shape.get(shape(k))
            if twin:
                fresh.remove(twin)
                self.emit(label(k), "path-parameter-renamed", k[2], twin[2])
                matched.append((k, twin))
            else:
                self.emit(label(k), "removed", {"operationId": old[k]["operationId"], "deprecated": old[k]["deprecated"]})
        for k in fresh:
            self.emit(label(k), "added", None, {"operationId": new[k]["operationId"]})
        todo: list[tuple[str, str, str]] = []
        for k, twin in matched:
            use = {"request": set(), "response": set()}
            self.operation(label(k), old[k], new[twin], k[2] != twin[2], use)
            if k[0] == "webhooks":
                use = {"request": use["response"], "response": use["request"]}
            for direction, found in use.items():
                todo.extend((a, b, direction) for a, b in sorted(found))
        seen = set()
        while todo:
            a, b, direction = todo.pop(0)
            if (a, b, direction) in seen:
                continue
            seen.add((a, b, direction))
            if a not in self.o.schemas or b not in self.n.schemas:
                continue
            pairs: set = set()
            self.walk(strip(self.o.schemas[a]), strip(self.n.schemas[b]), f"{b}@{direction}", "", pairs)
            todo.extend((x, y, direction) for x, y in sorted(pairs))
        reached = {a for a, _, _ in seen} | {b for _, b, _ in seen}
        for name in sorted(set(self.o.schemas) & set(self.n.schemas) - reached):
            self.walk(strip(self.o.schemas[name]), strip(self.n.schemas[name]), f"{name}@unused", "", set())
        self.uses(old, new)
        return list(self.out.values())

    def operation(self, at, a, b, renamed, use):
        for key in ("operationId", "tags", "deprecated", "security", "servers"):
            if a[key] != b[key]:
                self.emit(f"{at}#{key}", "changed", a[key], b[key])
        po, pn = dict(a["params"]), dict(b["params"])
        if renamed:
            po = {k: v for k, v in po.items() if k[0] != "path"}
            pn = {k: v for k, v in pn.items() if k[0] != "path"}
        ca, cb = a["callbacks"], b["callbacks"]
        for key in list(ca) + [k for k in cb if k not in ca]:
            c = f"{at} ~{key[0]} {key[1]} {key[2]}"
            if key not in cb or key not in ca:
                self.emit(c, "removed" if key in ca else "added")
            else:  # The server makes this call, so the consumer reads the request and writes the response.
                self.operation(c, ca[key], cb[key], False, {"request": use["response"], "response": use["request"]})
        for key in list(po) + [k for k in pn if k not in po]:
            c = f"{at} ?{key[0]}:{key[1]}"
            if key not in pn:
                self.emit(c, "removed", po[key]["schema"], required=po[key]["required"])
            elif key not in po:
                self.emit(c, "added", None, pn[key]["schema"], required=pn[key]["required"])
            else:
                x, y = po[key], pn[key]
                if x["required"] != y["required"]:
                    self.emit(f"{c}/required", "changed", x["required"], y["required"])
                for attr in sorted(set(x["attrs"]) | set(y["attrs"])):
                    if x["attrs"].get(attr) != y["attrs"].get(attr):
                        self.emit(f"{c}#{attr}", "changed", x["attrs"].get(attr), y["attrs"].get(attr))
                self.walk(strip(x["schema"]), strip(y["schema"]), c, "", use["request"])
        c, x, y = f"{at} >body", a["body"], b["body"]
        if x and not y:
            self.emit(c, "removed", required=x["required"])
        elif y and not x:
            self.emit(c, "added", None, {"content": y["content"]}, required=y["required"])
        elif x and y:
            if x["required"] != y["required"]:
                self.emit(f"{c}/required", "changed", x["required"], y["required"])
            self.bodies(x["content"], y["content"], c, use["request"])
            for media in x["encoding"]:
                if media in y["encoding"]:
                    self.named(f"{c}[{media}]#encoding", x["encoding"][media], y["encoding"][media])
        ro, rn = a["responses"], b["responses"]
        for code in list(ro) + [k for k in rn if k not in ro]:
            c = f"{at} <{code}"
            if code not in rn:
                self.emit(c, "removed", codes=[sorted(ro), sorted(rn)])
            elif code not in ro:
                self.emit(c, "added", codes=[sorted(ro), sorted(rn)])
            else:
                self.bodies(ro[code]["content"], rn[code]["content"], c, use["response"])
                self.named(f"{c}#link", ro[code]["links"], rn[code]["links"])
                ho, hn = ro[code]["headers"], rn[code]["headers"]
                for h in sorted(set(ho) | set(hn)):
                    if h not in hn or h not in ho:
                        self.emit(f"{c}{{{h}}}", "removed" if h in ho else "added", ho.get(h), hn.get(h))
                    else:
                        if ho[h]["required"] != hn[h]["required"]:
                            self.emit(f"{c}{{{h}}}/required", "changed", ho[h]["required"], hn[h]["required"])
                        self.walk(strip(ho[h]["schema"]), strip(hn[h]["schema"]), f"{c}{{{h}}}", "", use["response"])

    def named(self, at: str, a: dict, b: dict):
        """Entries of a map that aren't schemas, such as links and multipart encodings."""
        for name in sorted(set(a) | set(b)):
            if canon(a.get(name)) != canon(b.get(name)):
                self.emit(f"{at}:{name}", "changed" if name in a and name in b else "removed" if name in a else "added", a.get(name), b.get(name))

    def uses(self, old, new):
        """Attach how many operations reach each changed component, for the labeller."""
        reach: dict[str, dict] = {}
        for spec, ops in ((self.o, old), (self.n, new)):
            edges = {name: refs(s, spec, set()) for name, s in spec.schemas.items()}
            for key, op in ops.items():
                for direction, roots in (("request", [op["params"][k]["schema"] for k in op["params"]] + [(op["body"] or {}).get("content")]),
                                         ("response", [op["responses"]])):
                    if key[0] == "webhooks":
                        direction = "response" if direction == "request" else "request"
                    todo, seen = list(refs(roots, spec, set())), set()
                    while todo:
                        name = todo.pop()
                        if name not in seen:
                            seen.add(name)
                            todo.extend(edges.get(name, ()))
                    for name in seen:
                        reach.setdefault(f"{name}@{direction}", {})[f"{key[1]} {key[2]}"] = 1
        for coordinate, row in self.out.items():
            m = re.match(r"^([^ /#]+@(?:request|response))", coordinate)
            if m and m[1] in reach:
                ops = list(reach[m[1]])
                row["info"]["operations"] = len(ops)
                row["info"]["for_example"] = ops[:2]


def openapi(old: dict, new: dict) -> list[dict]:
    return OpenApi(old, new).compare()


# ------------------------------------------------------------------ GraphQL

BUILT_IN = {"String", "Int", "Float", "Boolean", "ID"}
BUILT_IN_DIRECTIVES = {"skip", "include", "deprecated", "specifiedBy", "oneOf"}
SDL = re.compile(r'"""(?:\\"""|[^"]|"(?!""))*"""|"(?:\\.|[^"\\\n])*"|#[^\n]*|\.\.\.|[A-Za-z_]\w*|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|[!$&()\[\]{}:=@|]')


class Sdl:
    def __init__(self, text: str):
        self.t = [x for x in SDL.findall(text) if not x.startswith("#")]
        self.i = 0

    def peek(self):
        return self.t[self.i] if self.i < len(self.t) else ""

    def next(self, want: str | None = None):
        tok = self.peek()
        if want is not None and tok != want:
            raise ValueError(f"SDL: expected {want!r}, got {tok!r} at token {self.i}")
        self.i += 1
        return tok

    def eat(self, tok: str) -> bool:
        if self.peek() == tok:
            self.i += 1
            return True
        return False

    def doc(self):
        while self.peek().startswith('"'):
            self.i += 1

    def type(self) -> str:
        if self.eat("["):
            out = f"[{self.type()}]"
            self.next("]")
        else:
            out = self.next()
        return out + "!" if self.eat("!") else out

    def value(self):
        tok = self.next()
        if tok == "[":
            out = []
            while not self.eat("]"):
                out.append(self.value())
            return "[" + ", ".join(out) + "]"
        if tok == "{":
            out = []
            while not self.eat("}"):
                key = self.next()
                self.next(":")
                out.append(f"{key}: {self.value()}")
            return "{" + ", ".join(sorted(out)) + "}"
        return tok

    def applied(self) -> dict:
        out = {}
        while self.eat("@"):
            name, args = self.next(), {}
            if self.eat("("):
                while not self.eat(")"):
                    key = self.next()
                    self.next(":")
                    args[key] = self.value()
            out[name] = args
        return out

    def inputs(self, close: str) -> dict:
        out = {}
        while not self.eat(close):
            self.doc()
            name = self.next()
            self.next(":")
            t, default = self.type(), None
            if self.eat("="):
                default = self.value()
            out[name] = {"type": t, "default": default, "deprecated": "deprecated" in self.applied()}
        return out

    def parse(self) -> dict:
        m = {"types": {}, "directives": {}, "roots": {"query": "Query", "mutation": "Mutation", "subscription": "Subscription"}}
        while self.peek():
            self.doc()
            word = self.next()
            if word == "extend":
                word = self.next()
            if word == "schema":
                self.applied()
                m["roots"] = {}
                self.next("{")
                while not self.eat("}"):
                    self.doc()
                    key = self.next()
                    self.next(":")
                    m["roots"][key] = self.next()
                continue
            if word == "directive":
                self.next("@")
                name = self.next()
                args = self.inputs(")") if self.eat("(") else {}
                repeatable = self.eat("repeatable")
                self.next("on")
                self.eat("|")
                where = [self.next()]
                while self.eat("|"):
                    where.append(self.next())
                m["directives"][name] = {"args": args, "locations": sorted(where), "repeatable": repeatable}
                continue
            name = self.next()
            t = m["types"].setdefault(name, {"kind": word, "fields": {}, "values": {}, "interfaces": [], "members": [], "oneOf": False, "specifiedBy": None})
            if self.eat("implements"):
                self.eat("&")
                t["interfaces"].append(self.next())
                while self.eat("&"):
                    t["interfaces"].append(self.next())
            applied = self.applied()
            t["oneOf"] |= "oneOf" in applied
            t["specifiedBy"] = applied.get("specifiedBy", {}).get("url", t["specifiedBy"])
            if word == "union" and self.eat("="):
                self.eat("|")
                t["members"].append(self.next())
                while self.eat("|"):
                    t["members"].append(self.next())
            elif self.eat("{"):
                if word == "input":
                    t["fields"].update({k: {**v, "args": {}} for k, v in self.inputs("}").items()})
                    continue
                while not self.eat("}"):
                    self.doc()
                    member = self.next()
                    if word == "enum":
                        t["values"][member] = {"deprecated": "deprecated" in self.applied()}
                        continue
                    args = self.inputs(")") if self.eat("(") else {}
                    self.next(":")
                    ftype = self.type()
                    t["fields"][member] = {"type": ftype, "default": None, "args": args, "deprecated": "deprecated" in self.applied()}
        return m


def introspection(doc: dict) -> dict:
    schema = (doc.get("data") or doc)["__schema"]

    def ref(t):
        if t["kind"] == "NON_NULL":
            return ref(t["ofType"]) + "!"
        return f"[{ref(t['ofType'])}]" if t["kind"] == "LIST" else t["name"]

    def inputs(rows):
        return {a["name"]: {"type": ref(a["type"]), "default": a.get("defaultValue"), "deprecated": bool(a.get("isDeprecated"))} for a in rows or []}

    kinds = {"OBJECT": "type", "INTERFACE": "interface", "UNION": "union", "ENUM": "enum", "INPUT_OBJECT": "input", "SCALAR": "scalar"}
    m = {"types": {}, "directives": {}, "roots": {}}
    for word in ("query", "mutation", "subscription"):
        if schema.get(f"{word}Type"):
            m["roots"][word] = schema[f"{word}Type"]["name"]
    for t in schema["types"]:
        fields = {f["name"]: {"type": ref(f["type"]), "default": None, "args": inputs(f.get("args")), "deprecated": bool(f.get("isDeprecated"))}
                  for f in t.get("fields") or []}
        fields.update({k: {**v, "args": {}} for k, v in inputs(t.get("inputFields")).items()})
        kind = kinds[t["kind"]]
        m["types"][t["name"]] = {
            "kind": kind, "fields": fields, "oneOf": bool(t.get("isOneOf")),
            "specifiedBy": json.dumps(t["specifiedByURL"]) if t.get("specifiedByURL") else None,
            "values": {v["name"]: {"deprecated": bool(v.get("isDeprecated"))} for v in t.get("enumValues") or []},
            "interfaces": [i["name"] for i in t.get("interfaces") or []],
            "members": [p["name"] for p in t.get("possibleTypes") or []] if kind == "union" else [],
        }
    for d in schema.get("directives") or []:
        m["directives"][d["name"]] = {"args": inputs(d.get("args")), "locations": sorted(d["locations"]), "repeatable": bool(d.get("isRepeatable"))}
    return m


def graphql_model(text: str) -> dict:
    m = introspection(json.loads(text)) if text.lstrip().startswith("{") and '"__schema"' in text[:200000] else Sdl(text).parse()
    m["types"] = {k: v for k, v in m["types"].items() if not k.startswith("__") and k not in BUILT_IN}
    m["directives"] = {k: v for k, v in m["directives"].items() if k not in BUILT_IN_DIRECTIVES}
    return m


def usage(m: dict) -> dict[str, set]:
    """Whether each type is used in an input position, an output position, or both."""
    out: dict[str, set] = {}
    bare = lambda t: re.sub(r"[\[\]!]", "", t)
    for t in m["types"].values():
        for f in t["fields"].values():
            out.setdefault(bare(f["type"]), set()).add("input" if t["kind"] == "input" else "output")
            for a in f["args"].values():
                out.setdefault(bare(a["type"]), set()).add("input")
    for d in m["directives"].values():
        for a in d["args"].values():
            out.setdefault(bare(a["type"]), set()).add("input")
    return out


def graphql(old: str, new: str) -> list[dict]:
    a, b = graphql_model(old), graphql_model(new)
    ua, ub = usage(a), usage(b)
    rows: list[dict] = []

    def emit(coordinate, op, before=None, after=None, **info):
        rows.append({"coordinate": coordinate, "op": op, "before": before, "after": after, "info": info})

    def inputs(at, x, y):
        for name in list(x) + [k for k in y if k not in x]:
            c = f"{at}({name}:)"
            if name not in y or name not in x:
                side = x.get(name) or y.get(name)
                emit(c, "removed" if name in x else "added", x.get(name), y.get(name),
                     required=side["type"].endswith("!") and side["default"] is None)
            else:
                aspects(c, x[name], y[name])

    def aspects(c, x, y):
        for key in ("type", "default", "deprecated"):
            if x[key] != y[key]:
                emit(f"{c}#{key}", "changed", x[key], y[key])

    for word in sorted(set(a["roots"]) | set(b["roots"])):
        if a["roots"].get(word) != b["roots"].get(word) and (word in a["roots"]) and a["roots"][word] in a["types"]:
            emit(f"schema#{word}", "changed", a["roots"].get(word), b["roots"].get(word))
    for name in list(a["types"]) + [k for k in b["types"] if k not in a["types"]]:
        x, y = a["types"].get(name), b["types"].get(name)
        used = sorted(ua.get(name, set()) | ub.get(name, set()))
        if not x or not y:
            t = x or y
            emit(name, "removed" if x else "added", x and x["kind"], y and y["kind"], used=used, members=len(t["fields"]) + len(t["values"]) + len(t["members"]))
            continue
        if x["kind"] != y["kind"]:
            emit(f"{name}#kind", "changed", x["kind"], y["kind"])
            continue
        for key in ("oneOf", "specifiedBy"):
            if x[key] != y[key]:
                emit(f"{name}#{key}", "changed", x[key], y[key])
        for key, mark in (("interfaces", "&"), ("members", "|")):
            for item in sorted(set(x[key]) ^ set(y[key])):
                emit(f"{name}{mark}{item}", "removed" if item in x[key] else "added", used=used)
        for v in list(x["values"]) + [k for k in y["values"] if k not in x["values"]]:
            if v not in x["values"] or v not in y["values"]:
                emit(f"{name}.{v}", "removed" if v in x["values"] else "added", used=used)
            elif x["values"][v] != y["values"][v]:
                emit(f"{name}.{v}#deprecated", "changed", x["values"][v]["deprecated"], y["values"][v]["deprecated"])
        for f in list(x["fields"]) + [k for k in y["fields"] if k not in x["fields"]]:
            c, p, q = f"{name}.{f}", x["fields"].get(f), y["fields"].get(f)
            if not p or not q:
                side = p or q
                emit(c, "removed" if p else "added", p and p["type"], q and q["type"], kind=x["kind"],
                     required=x["kind"] == "input" and side["type"].endswith("!") and side["default"] is None,
                     was_deprecated=bool(p and p["deprecated"]))
                continue
            aspects(c, p, q)
            inputs(c, p["args"], q["args"])
    for name in sorted(set(a["directives"]) | set(b["directives"])):
        x, y, c = a["directives"].get(name), b["directives"].get(name), f"@{name}"
        if not x or not y:
            emit(c, "removed" if x else "added", x, y)
            continue
        for key in ("locations", "repeatable"):
            if x[key] != y[key]:
                emit(f"{c}#{key}", "changed", x[key], y[key])
        inputs(c, x["args"], y["args"])
    return rows


# ------------------------------------------------------------------ Protobuf

PROTO = re.compile(r'//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\\n])*"|\'(?:\\.|[^\'\\\n])*\'|[A-Za-z_][\w.]*|\.[A-Za-z_][\w.]*|-?(?:0[xX][0-9a-fA-F]+|\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)|\S', re.S)


class Proto:
    def __init__(self, text: str, path: str):
        self.t = [x for x in PROTO.findall(text) if not x.startswith(("//", "/*"))]
        self.i, self.path = 0, path
        self.m = {"file": path, "package": "", "syntax": "proto2", "options": {}, "imports": set(),
                  "messages": {}, "enums": {}, "services": {}}

    def peek(self):
        return self.t[self.i] if self.i < len(self.t) else ""

    def next(self):
        self.i += 1
        return self.t[self.i - 1]

    def until(self, *stop) -> list[str]:
        """Tokens up to a stop token at depth zero; the stop token is consumed."""
        out, depth = [], 0
        while True:
            tok = self.next()
            if depth == 0 and tok in stop:
                return out
            depth += tok in "{[(<" if len(tok) == 1 else 0
            depth -= tok in "}])>" if len(tok) == 1 else 0
            out.append(tok)

    def parse(self) -> dict:
        while self.peek():
            word = self.next()
            if word in ("syntax", "edition"):
                self.next()
                self.m["syntax"] = self.next().strip("\"'")
            elif word == "package":
                self.m["package"] = self.next()
            elif word == "import":
                self.m["imports"].add(" ".join(self.until(";")))
            elif word == "option":
                self.option(self.m["options"])
            elif word in ("message", "enum", "service", "extend"):
                getattr(self, word)(self.m["package"])
        return self.m

    def option(self, into: dict):
        self.record(self.until(";"), into)

    @staticmethod
    def record(toks: list, into: dict):
        """A repeated option is given once per value, so later ones join the first."""
        eq = toks.index("=")
        key, value = "".join(toks[:eq]), " ".join(toks[eq + 1:])
        into[key] = f"{into[key]} {value}" if key in into else value

    def options(self) -> dict:
        if self.peek() != "[":
            return {}
        self.next()
        out, toks, item, depth = {}, self.until("]"), [], 0
        for tok in toks + [","]:
            if tok == "," and depth == 0:
                if "=" in item:
                    self.record(item, out)
                item = []
                continue
            depth += tok in ("{", "[") and 1
            depth -= tok in ("}", "]") and 1
            item.append(tok)
        return out

    def message(self, scope: str, name: str | None = None):
        full = f"{scope}.{name or self.next()}".lstrip(".")
        if name is None:
            self.next()
        m = self.m["messages"][full] = {"fields": {}, "options": {}, "reserved": set(), "extensions": set()}
        self.body(full, m, None)

    def body(self, full: str, m: dict, oneof: str | None):
        while True:
            word = self.next()
            if word == "}":
                return
            if word == ";":
                continue
            if word == "option":
                self.option(m["options"])
            elif word == "reserved" and self.peek() != "=" and not (self.t[self.i + 1] == "="):
                text = " ".join(self.until(";"))
                m["reserved"].update(x.strip() for x in text.split(","))
            elif word == "extensions" and self.peek()[:1].isdigit():
                m["extensions"].add(" ".join(self.until(";", "[")))
                if self.t[self.i - 1] == "[":
                    self.until("]")
                    self.until(";")
            elif word == "oneof" and self.t[self.i + 1] == "{":
                name = self.next()
                self.next()
                self.body(full, m, name)
            elif word in ("message", "enum") and self.t[self.i + 1] == "{":
                getattr(self, word)(full)
            elif word == "extend":
                self.extend(full)
            else:
                self.field(full, m, word, oneof)

    def field(self, full: str, m: dict, word: str, oneof: str | None, extends: str = ""):
        label = ""
        if word in ("optional", "required", "repeated") and self.t[self.i + 1] != "=":
            label, word = word, self.next()
        if word == "map" and self.peek() == "<":
            self.next()
            word = "map<" + "".join(self.until(">")) + ">"
        name = self.next()
        self.next()
        number, options = int(self.next(), 0), {}
        if word == "group":
            self.next()
            self.message(full, name)
        else:
            options = self.options()
            self.next()
        m["fields"][number] = {"name": name, "type": word, "label": label, "oneof": oneof, "options": options}

    def extend(self, scope: str):
        target = self.next()
        self.next()
        m = self.m["messages"].setdefault(f"{scope}.[{target}]".lstrip("."), {"fields": {}, "options": {}, "reserved": set(), "extensions": set()})
        self.body(scope, m, None)

    def enum(self, scope: str):
        full = f"{scope}.{self.next()}".lstrip(".")
        self.next()
        e = self.m["enums"][full] = {"values": {}, "options": {}, "reserved": set()}
        while (word := self.next()) != "}":
            if word == ";":
                continue
            if word == "option" and self.peek() != "=":
                self.option(e["options"])
            elif word == "reserved" and self.peek() != "=":
                e["reserved"].update(x.strip() for x in " ".join(self.until(";")).split(","))
            else:
                self.next()
                number = int(self.next(), 0)
                e["values"][word] = {"number": number, "options": self.options()}
                self.next()

    def service(self, scope: str):
        full = f"{scope}.{self.next()}".lstrip(".")
        self.next()
        s = self.m["services"][full] = {"methods": {}, "options": {}}
        while (word := self.next()) != "}":
            if word == "option":
                self.option(s["options"])
            elif word == "rpc":
                name, sides = self.next(), []
                for i in range(2):
                    if i:
                        self.next()  # returns
                    self.next()
                    toks = self.until(")")
                    sides.append(("stream " if len(toks) > 1 else "") + toks[-1])
                options: dict = {}
                if self.next() == "{":
                    while (w := self.next()) != "}":
                        if w == "option":
                            self.option(options)
                s["methods"][name] = {"request": sides[0], "response": sides[1], "options": options}


def protobuf(old: dict[str, str], new: dict[str, str]) -> list[dict]:
    """Compare two sets of `.proto` files, each a map from import path to text."""
    rows: list[dict] = []

    def emit(coordinate, op, before=None, after=None, **info):
        rows.append({"coordinate": coordinate, "op": op, "before": before, "after": after, "info": info})

    def options(at, x, y):
        for key in sorted(set(x) | set(y)):
            if x.get(key) != y.get(key):
                emit(f"{at}#option:{key}", "changed" if key in x and key in y else "removed" if key in x else "added", x.get(key), y.get(key))

    def reserved(at, x, y):
        for key in ("reserved", "extensions"):
            if (was := x.get(key, set())) != (now := y.get(key, set())):
                emit(f"{at}#{key}", "changed", sorted(was - now), sorted(now - was))

    a = {p: Proto(t, p).parse() for p, t in old.items()}
    b = {p: Proto(t, p).parse() for p, t in new.items()}
    renames: tuple[dict, dict] = ({}, {})
    for path in set(a) & set(b):
        # A renamed package is one change. The definitions inside are then compared under their new names.
        was, now = a[path]["package"], b[path]["package"]
        if was != now:
            renames[0][was] = now
            for kind in ("messages", "enums", "services"):
                a[path][kind] = {now + n[len(was):] if n.startswith(was + ".") else n: v for n, v in a[path][kind].items()}
    for path in sorted(set(a) | set(b)):
        if path not in a or path not in b:
            emit(f"file:{path}", "removed" if path in a else "added")
            continue
        x, y = a[path], b[path]
        for key in ("package", "syntax"):
            if x[key] != y[key]:
                emit(f"file:{path}#{key}", "changed", x[key], y[key])
        for name in sorted(x["imports"] ^ y["imports"]):
            if name.startswith("public "):  # What it brings in can be used through this file.
                emit(f"file:{path}#import {name}", "removed" if name in x["imports"] else "added")
        options(f"file:{path}", x["options"], y["options"])

    def merged(side, key):
        out = {}
        for path in sorted(side):
            for name, v in side[path][key].items():
                if name.endswith("]"):  # Several files may extend one message, so each field keeps its file.
                    group = out.setdefault(name, {"fields": {}, "options": {}, "reserved": set(), "extensions": set(), "file": "", "files": []})
                    group["fields"].update({number: {**f, "file": path} for number, f in v["fields"].items()})
                    group["files"].append(path)
                else:
                    out[name] = {**v, "file": path}
        return out

    def resolver(kinds, side):
        """What a type name in some scope refers to: the innermost definition that matches, as `protoc` has it."""
        known = {n for k in ("messages", "enums") for n in kinds[k][side]}

        def one(scope: str, name: str) -> str:
            head, _, rest = name.rpartition(" ")
            if m := re.fullmatch(r"map<(.*),(.*)>", rest):
                return f"map<{one(scope, m[1])},{one(scope, m[2])}>"
            for was, now in renames[side].items():
                if rest.lstrip(".").startswith(was + "."):
                    rest = "." + now + rest.lstrip(".")[len(was):]
            if rest.startswith("."):
                rest = rest[1:]
            else:
                parts = scope.split(".")
                rest = next((full for n in range(len(parts), -1, -1) if (full := ".".join([*parts[:n], rest])) in known), rest)
            return f"{head} {rest}".strip()
        return one

    outer = lambda name, known: any(name.startswith(k + ".") for k in known)
    kinds = {k: (merged(a, k), merged(b, k)) for k in ("messages", "enums", "services")}
    was_type, now_type = resolver(kinds, 0), resolver(kinds, 1)

    def differs(scope: str, x: str, y: str) -> bool:
        return was_type(scope, x) != now_type(scope, y)

    gone = {n for x, y in kinds.values() for n in x if n not in y}
    fresh = {n for x, y in kinds.values() for n in y if n not in x}
    for kind, (x, y) in kinds.items():
        for name in list(x) + [k for k in y if k not in x]:
            if name not in y or name not in x:
                side = gone if name in x else fresh
                if not outer(name, side):
                    definition = x.get(name) or y[name]
                    emit(name, "removed" if name in x else "added", kind[:-1], file=definition["file"] or ", ".join(definition["files"]))
                continue
            p, q = x[name], y[name]
            if p["file"] != q["file"]:
                emit(f"{name}#file", "changed", p["file"], q["file"])
            options(name, p["options"], q["options"])
            if kind == "services":
                for m in list(p["methods"]) + [k for k in q["methods"] if k not in p["methods"]]:
                    c, u, v = f"{name}/{m}", p["methods"].get(m), q["methods"].get(m)
                    if not u or not v:
                        emit(c, "removed" if u else "added", u and [u["request"], u["response"]], v and [v["request"], v["response"]])
                        continue
                    for key in ("request", "response"):
                        if differs(name, u[key], v[key]):
                            emit(f"{c}#{key}", "changed", u[key], v[key])
                    options(c, u["options"], v["options"])
                continue
            reserved(name, p, q)
            if kind == "enums":
                for v in list(p["values"]) + [k for k in q["values"] if k not in p["values"]]:
                    c, s, t = f"{name}.{v}", p["values"].get(v), q["values"].get(v)
                    if s and t:
                        if s["number"] != t["number"]:
                            emit(f"{c}#number", "changed", s["number"], t["number"])
                        options(c, s["options"], t["options"])
                    elif s:
                        twin = next((k for k, r in q["values"].items() if r["number"] == s["number"] and k not in p["values"]), None)
                        emit(c, "renamed" if twin else "removed", [v, s["number"]], twin and [twin, s["number"]])
                    elif not any(r["number"] == t["number"] and k not in q["values"] for k, r in p["values"].items()):
                        emit(c, "added", None, t["number"])
                continue
            for number in sorted(set(p["fields"]) | set(q["fields"])):
                c, s, t = f"{name}#{number}", p["fields"].get(number), q["fields"].get(number)
                if not s or not t:
                    f = s or t
                    other = (q if s else p)["fields"]
                    twin = next((k for k, r in other.items() if r["name"] == f["name"]), None)
                    if t and twin is not None and twin not in q["fields"]:
                        continue  # Reported once, at the old number.
                    emit(c, ("removed" if s else "added") if twin is None else "renumbered", s, t,
                         **({"name": f["name"]} if twin is None else {"name": f["name"], "other_number": twin}))
                    continue
                retyped = differs(name, s["type"], t["type"])
                if s["name"] != t["name"] and retyped:
                    emit(c, "replaced", s, t)
                    continue
                for key in ("name", "type", "label", "oneof", "file"):
                    if retyped if key == "type" else s.get(key) != t.get(key):
                        emit(f"{c}/{key}", "changed", s.get(key), t.get(key), name=t["name"])
                options(c, s["options"], t["options"])
    return rows
