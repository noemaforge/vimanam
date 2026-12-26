"""Match tool findings to labelled changes, and turn the matches into metrics.

A labelled change has a coordinate (see compare.py). A tool names the same change
in its own way, often in several records. Each function here takes one finding and
returns the coordinates it is about. None of them reads a severity, so matching
can't favour a verdict.
"""

from __future__ import annotations

import math
import re
from collections import defaultdict

RANK = {"non-breaking": 0, "needs-review": 1, "breaking": 2}
SHAPE = {"type", "nullable", "format", "enum", "const", "items", "properties", "required", "anyOf", "oneOf", "allOf",
         "additionalProperties", "pattern", "minLength", "maxLength", "minimum", "maximum", "$ref"}


def esc(token) -> str:
    return str(token).replace("~", "~0").replace("/", "~1")


class Index:
    """The labelled coordinates of one pair."""

    def __init__(self, entries: list[dict]):
        self.entries = {e["coordinate"]: e for e in entries}
        self.twins = defaultdict(list)
        for c in self.entries:
            self.twins[re.sub(r"~\d+$", "", c) if re.search(r"/\d+~\d+$", c) else c].append(c)

    def label(self, coordinate: str) -> str:
        return self.entries[coordinate]["label"]

    def strictest(self, coordinates: list[str]) -> list[str]:
        scored = [c for c in coordinates if self.label(c) in RANK]
        top = max((RANK[self.label(c)] for c in scored), default=None)
        return [c for c in scored if RANK[self.label(c)] == top]

    def attach(self, base: str, pointer: str) -> list[str]:
        """The labels for `pointer`: the same place, else the edit around it, else the edits inside it."""
        pointer = re.sub(r"/const$", "/enum", pointer)
        parts = pointer.split("/")
        for n in range(len(parts), 0, -1):
            here = "/".join(parts[:n])
            if self.twins.get(base + here):
                return self.twins[base + here]
            if n >= 3 and parts[n - 2] == "required":
                moved = "/".join(parts[:n - 2] + ["properties", parts[n - 1]])
                if base + moved in self.entries:
                    return [base + moved]
            rest = parts[n] if n < len(parts) else None
            for kw in ("type", "anyOf", "oneOf"):
                e = self.entries.get(f"{base}{here}/{kw}")
                if e and (e["op"] == "replaced" or e["op"] == "restructured" and (rest is None or rest in SHAPE)):
                    return [e["coordinate"]]
            if rest is not None and f"{base}{here}/$ref" in self.entries:
                return [f"{base}{here}/$ref"]
            if rest in ("type", "nullable"):
                found = [c for kw in ("nullable", "type") for c in self.twins.get(f"{base}{here}/{kw}", [])]
                if found:
                    return found
        whole_operation = not pointer and re.fullmatch(r"(webhook )?[A-Z]+ /\S*", base)
        if inside := [c for c in self.entries if c.startswith((base + " ", base + "#") if whole_operation else base + pointer + "/")]:
            return inside
        # A union member that only moved: the edit is the member that came or went.
        if m := re.match(r"(.*/(?:anyOf|oneOf))/\d+(?:/|$)", pointer):
            return [c for c in self.entries if re.fullmatch(re.escape(base + m[1]) + r"/\d+(~\d+)?", c)]
        return []

    def retargets(self, old: str, new: str, direction: str) -> list[str]:
        return [c for c, e in self.entries.items() if e.get("names") == [old, new]
                and direction == ("response" if "@response" in c or " <" in c else "request")]

    def moved_union(self, direction: str) -> list[str]:
        """The one union member that came or went in this pair, if there is exactly one."""
        found = [c for c, e in self.entries.items() if re.search(rf"@{direction}.*/(anyOf|oneOf)/\d+$", c) and e["op"] in ("added", "removed")]
        return found if len(found) == 1 else []

    def under(self, prefix: str) -> list[str]:
        return [c for c in self.entries if c.startswith(prefix)]


# ----------------------------------------------------------------- Vimanam

def openapi_base(index: Index, n: dict, d: dict) -> list[str]:
    op = f"{n['method']} {n['path']}"
    if not any(c == op or c.startswith((op + " ", op + "#")) for c in index.entries) and index.under(f"webhook {op}"):
        op = f"webhook {op}"
    if n.get("parameter_in") == "body":
        where = f"{op} >body"
    elif n.get("parameter_in"):
        where = f"{op} ?{n['parameter_in']}:{d.get('name')}"
    elif n.get("status"):
        where = f"{op} <{n['status']}"
    else:
        return [op]
    media = d.get("media_type")
    if media and index.under(f"{where}[{media}]"):
        return [f"{where}[{media}]"]
    return [where] + sorted({m[0] for c in index.entries if (m := re.match(re.escape(where) + r"\[[^\]]+\]", c))})


ASPECT = {"operation_id_changed": "#operationId", "security_changed": "#security", "deprecated_changed": "#deprecated",
          "deprecation_changed": "#deprecated", "tags_changed": "#tags"}


def vimanam_openapi(index: Index, change: dict, names: dict) -> list[str]:
    n, d, kind = change["native"], change.get("details") or {}, change["native_kind"]
    schema = d.get("schema_change") or {}
    if d.get("component"):
        was = d.get("old_component")
        if was and not (paired := index.retargets(was, d["component"], d["direction"])):
            return index.moved_union(d["direction"])
        if was and schema.get("pointer") == "/$ref":
            return paired
        return index.attach(f"{d['component']}@{d['direction']}", schema.get("pointer", ""))
    if n.get("pointer", "").startswith("/types/"):
        name, _, rest = n["pointer"][len("/types/"):].partition("/")
        name = name.replace("~1", "/").replace("~0", "~")
        name, found = names.get(name, name), []
        whole = "structural" in d
        for direction in ("request", "response", "unused"):
            base = f"{name}@{direction}"
            found += index.under(base + "/") if whole else index.attach(base, "/" + rest if rest else "") if rest else []
        return index.strictest(found)
    if n.get("pointer", "").startswith("/services/"):
        return []
    if schema == {} and d.get("structural") == "services" and "method" in n and n["method"]:
        return [c for c in [f"{n['method']} {n['path']}#tags"] if c in index.entries]
    if kind in ASPECT:
        return [c for c in [f"{n['method']} {n['path']}{ASPECT[kind]}"] if c in index.entries]
    pointer = schema.get("pointer") or ""
    if kind == "parameter_required_changed":
        pointer = "/required"
    for base in openapi_base(index, n, d):
        if found := index.attach(base, pointer):
            return found
    return []


def graphql_coordinate(index: Index, coordinate: str, aspects=()) -> list[str]:
    for c in [coordinate + a for a in aspects] + [coordinate]:
        if c in index.entries:
            return [c]
    for owner in (coordinate.split("(")[0], coordinate.split(".")[0]):
        if owner in index.entries and owner != coordinate:
            return [owner]
    return []


def vimanam_graphql(index: Index, change: dict) -> list[str]:
    c, d, kind = change["native"]["coordinate"], change.get("details") or {}, change["native_kind"]
    if d.get("union_member"):
        return graphql_coordinate(index, f"{c}|{d['union_member']}")
    if d.get("interface"):
        return graphql_coordinate(index, f"{c}&{d['interface']}")
    if "DEPRECATION" in kind:
        return [x for x in [c + "#deprecated"] if x in index.entries]
    if "DEFAULT" in kind:
        return graphql_coordinate(index, c, ("#default",))
    return graphql_coordinate(index, c, ("#type", "#default"))


FIELD_ASPECT = {"FIELD_SAME_NAME": "/name", "FIELD_SAME_JSON_NAME": "/name", "FIELD_SAME_TYPE": "/type",
                "FIELD_WIRE_COMPATIBLE_TYPE": "/type", "FIELD_SAME_CARDINALITY": "/label", "FIELD_WIRE_COMPATIBLE_CARDINALITY": "/label",
                "FIELD_SAME_PRESENCE": "/label", "FIELD_SAME_ONEOF": "/oneof", "/default": "/type"}


def protobuf_field(index: Index, message: str, number, aspect: str = "") -> list[str]:
    at = f"{message}#{number}"
    if at in index.entries:
        return [at]
    if at + aspect in index.entries:
        return [at + aspect]
    return [c for c in index.under(at + "/") if "#option" not in c]


def protobuf_element(index: Index, name: str) -> list[str]:
    values = {re.sub(r"\.[^.]+(\.[^.]+)$", r"\1", c): c for c in index.entries if re.search(r"\.[A-Z][A-Z0-9_]*$", c)}
    method = re.sub(r"\.([^.]+)$", r"/\1", name)
    for c in (name, method, values.get(name)):
        if c in index.entries:
            return [c]
    owner = name
    while "." in owner:
        owner = owner.rsplit(".", 1)[0]
        if owner in index.entries:
            return [owner]
    return []


def entry_type(field: str) -> str:
    """The message that `protoc` makes up for the entries of a map field."""
    return "".join(w[:1].upper() + w[1:] for w in field.split("_")) + "Entry"


class Rename:
    """Records about a file whose package was renamed. One rule, the same for every tool.

    Every full name in the file changes with the package, so a tool that compares full
    names reports each element of the old package as deleted. Such a record names an
    element and says that it is gone. If the element is still there under the new package,
    the record is about the package line, and doesn't count for whatever else changed on
    that element. If it is not there, the record counts for the edit that took it away.

    A message, enum, service, method, oneof or map entry type is still there when the new
    package has one of that name. A field is still there when the new message has a field
    of that name, or has the same type under that number. An enum value is still there
    when the new enum has that name or that number. Records about new elements follow the same
    rule the other way round: one counts for an edit only when the old package had no such element.
    """

    def __init__(self, old: dict, new: dict):
        """`old` and `new` map each path to the definitions that compare.Proto reads from it."""
        self.packages = {old[p]["package"]: new[p]["package"] for p in old if p in new and old[p]["package"] != new[p]["package"]}
        self.old, self.new = self.flat(old), self.flat(new)

    @staticmethod
    def flat(files: dict) -> dict:
        messages = {n: m["fields"] for f in files.values() for n, m in f["messages"].items()}
        enums = {n: e["values"] for f in files.values() for n, e in f["enums"].items()}
        names = {*messages, *enums, *(n for f in files.values() for n in f["services"]),
                 *(f"{n}.{m}" for f in files.values() for n, s in f["services"].items() for m in s["methods"]),
                 *(f"{n}.{f['oneof']}" for n, fields in messages.items() for f in fields.values() if f["oneof"])}
        entries = {f"{n}.{entry_type(f['name'])}": (n, number) for n, fields in messages.items()
                   for number, f in fields.items() if f["type"].startswith("map<")}
        return {"messages": messages, "enums": enums, "names": names | set(entries), "entries": entries}

    def moved(self, name: str) -> str | None:
        """The name under the new package, or None for a name that isn't in a renamed package."""
        for was, now in self.packages.items():
            if name == was or name.startswith(was + "."):
                return now + name[len(was):]
        return None

    def package(self, index: Index) -> list[str]:
        return [c for c in index.entries if c.endswith("#package")]

    def gone(self, index: Index, name: str, number=None, value: bool = False) -> list[str]:
        """What a record is about that says `name`, in the old package, was deleted."""
        now = self.moved(name)
        owner, _, last = now.rpartition(".")
        if value:  # C++ scopes a value to the enum's parent, and Vimanam writes it that way.
            enums = [e for e in self.old["enums"] if (e == name.rpartition(".")[0] or e.rpartition(".")[0] == name.rpartition(".")[0]) and last in self.old["enums"][e]]
            for enum in map(self.moved, enums[:1]):
                values = self.new["enums"].get(enum)
                if values is None:
                    return protobuf_element(index, enum) or self.package(index)
                if last in values or any(v["number"] == number for v in values.values()):
                    return self.package(index)
                return [c for c in [f"{enum}.{last}"] if c in index.entries] or self.package(index)
        elif number is not None:
            if owner in self.new["messages"]:
                at = f"{owner}#{number}"
                still = any(f["name"] == last for f in self.new["messages"][owner].values())
                return [at] if not still and at in index.entries and index.entries[at]["op"] in ("removed", "replaced") else self.package(index)
            return self.gone(index, name.rpartition(".")[0])
        elif now in self.new["names"] or name in self.packages:
            return self.package(index)
        elif name in self.old["entries"]:
            message, field = self.old["entries"][name]
            return protobuf_field(index, self.moved(message), field, "/name") or self.package(index)
        return protobuf_element(index, now) or self.package(index)

    def fresh(self, index: Index, name: str, number=None) -> list[str]:
        """What a record is about that says `name`, in the new package, was added."""
        owner, _, last = name.rpartition(".")
        if name in self.new["entries"]:
            owner, number = self.new["entries"][name]
            last = self.new["messages"][owner][number]["name"]
        found = [f"{owner}#{number}"] if number is not None else []
        if not found or found[0] not in index.entries:
            found = protobuf_element(index, name)
        op = index.entries[found[0]]["op"] if found else ""
        before = {f["name"] for n, fields in self.old["messages"].items() if self.moved(n) == owner for f in fields.values()}
        return found if op == "added" or op == "replaced" and last not in before else self.package(index)


def vimanam_protobuf(index: Index, change: dict, rename: Rename | None = None) -> list[str]:
    n, d, kind = change["native"], change.get("details") or {}, change["native_kind"]
    name, number, value = n["full_name"], n.get("number"), change["kind"].startswith("enum_value")
    if rename and change["kind"].endswith("_removed") and rename.moved(name):
        return rename.gone(index, name, number, value)
    if rename and change["kind"].endswith("_added") and any(f"{name}.".startswith(p + ".") for p in rename.packages.values()):
        return rename.fresh(index, name, None if value else number)
    if kind == "FILE_SAME_PACKAGE":
        return [c for c in index.entries if c.endswith("#package")]
    message, _, _ = name.rpartition(".")
    if number is not None and not value:
        if str(d.get("pointer", "")).startswith("/options"):
            if found := index.under(f"{message}#{number}#option"):
                return found
        aspect = FIELD_ASPECT.get(kind) or ("/type" if "default" in str(d.get("pointer")) else "/label")
        return protobuf_field(index, message, number, aspect) or protobuf_element(index, message)
    if value and not protobuf_element(index, name):
        # Vimanam scopes a value to the enum's parent, as C++ does.
        op = change["kind"].rsplit("_", 1)[1]
        owners = [c for c, e in index.entries.items() if e["op"] == op and re.fullmatch(re.escape(message) + r"\.[A-Z]\w*[a-z]\w*", c)]
        if len(owners) == 1:
            return owners
    return protobuf_element(index, name)


def vimanam(index: Index, fmt: str, change: dict, context: dict) -> list[str]:
    if fmt == "openapi":
        return vimanam_openapi(index, change, context["names"])
    return vimanam_graphql(index, change) if fmt == "graphql" else vimanam_protobuf(index, change, context.get("rename"))


def context(changes: list[dict], rename: Rename | None = None) -> dict:
    """Old names of components, from the records that state a rename."""
    names = {}
    for c in changes:
        d = c.get("details") or {}
        if d.get("old_component"):
            names[d["old_component"]] = d["component"]
    return {"names": names, "rename": rename}


# --------------------------------------------------------------- baselines

class Walker:
    """Follow oasdiff's property paths through the raw documents to a coordinate."""

    def __init__(self, old: dict, new: dict):
        self.docs = (new, old)
        self.memo: dict = {}

    def component(self, doc, name):
        return ((doc.get("definitions") or {}) if "swagger" in doc else (doc.get("components") or {}).get("schemas") or {}).get(name)

    def value_at(self, coordinate):
        """The new document's schema at `Component@direction/pointer`."""
        name, _, rest = coordinate.partition("@")
        node = self.component(self.docs[0], name)
        for part in rest.split("/")[1:]:
            key = part.replace("~1", "/").replace("~0", "~")
            node = node.get(key) if isinstance(node, dict) else node[int(key)] if isinstance(node, list) and key.isdigit() and int(key) < len(node) else None
        return node

    def resolve(self, doc, node, at):
        for _ in range(32):
            if not isinstance(node, dict):
                break
            for kw in ("allOf",):
                if isinstance(node.get(kw), list) and len(node[kw]) == 1 and "properties" not in node:
                    node = node[kw][0]
            if not isinstance(node.get("$ref"), str):
                break
            ref = node["$ref"]
            name = ref.split("/")[-1].replace("~1", "/").replace("~0", "~")
            if "/schemas/" in ref or "/definitions/" in ref:
                node, at = self.component(doc, name), (name, "")
            else:
                cur = doc
                for part in ref[2:].split("/"):
                    cur = (cur or {}).get(part.replace("~1", "/").replace("~0", "~")) if isinstance(cur, dict) else None
                node = cur
        return node, at

    def root(self, doc, method, path, status, media=None, parameter=None):
        item = (doc.get("paths") or {}).get(path) or {}
        op = item.get(method.lower())
        if not op:
            return None
        if parameter:
            for p in list(op.get("parameters") or []) + list(item.get("parameters") or []):
                p, _ = self.resolve(doc, p, None)
                if p and (p.get("in"), p.get("name")) == parameter:
                    return p.get("schema", p)
            return None
        if status:
            holder, _ = self.resolve(doc, (op.get("responses") or {}).get(status), None)
        else:
            holder, _ = self.resolve(doc, op.get("requestBody") or next((p for p in op.get("parameters") or [] if p.get("in") == "body"), None), None)
        if not holder:
            return None
        if "content" in holder:
            contents = holder["content"] or {}
            return (contents.get(media) or next(iter(contents.values()), {})).get("schema")
        return holder.get("schema")

    def walk(self, doc, node, segments, base):
        at = (base, "")
        node, at = self.resolve(doc, node, at)
        for seg in segments:
            if not isinstance(node, dict):
                return None
            m = re.match(r"^(allOf|anyOf|oneOf)\[(.*)\]$", seg)
            if m:
                members = node.get(m[1])
                if not isinstance(members, list):
                    return None
                num = re.match(r"subschema #(\d+)", m[2])
                i = int(num[1]) - 1 if num else next((i for i, x in enumerate(members) if isinstance(x, dict) and x.get("$ref") == m[2]), None)
                if i is None or i >= len(members):
                    return None
                nxt, step = members[i], f"/{m[1]}/{i}"
            elif seg in (node.get("properties") or {}):
                nxt, step = node["properties"][seg], f"/properties/{esc(seg)}"
            elif seg in ("items", "additionalProperties", "not") and seg in node:
                nxt, step = node[seg], f"/{seg}"
            else:
                return None
            node, at = self.resolve(doc, nxt, (at[0], at[1] + step))
        return node, at

    def locate(self, method, path, status, segments, last_removed, parameter=None, media=None):
        """(component or None, pointer) of a property path, following the new document first."""
        key = (method, path, status, tuple(segments), last_removed, parameter, media)
        if key not in self.memo:
            result = None
            head = segments[:-1] if last_removed and segments else segments
            for doc in self.docs:
                root = self.root(doc, method, path, status, media, parameter)
                if root is None:
                    continue
                if found := self.walk(doc, root, head, None):
                    name, pointer = found[1]
                    if last_removed and segments:
                        pointer += f"/properties/{esc(segments[-1])}"
                    result = (name, pointer)
                    break
            self.memo[key] = result
        return self.memo[key]


SEGMENT = re.compile(r"(?:[^/\[]|\[[^\]]*\])+")
KEYWORD = [("became-nullable", "/nullable"), ("became-not-nullable", "/nullable"), ("list-of-types", "/nullable"), ("pattern", "/pattern"),
           ("max-length", "/maxLength"), ("min-length", "/minLength"), ("property-max", "/maximum"), ("property-min", "/minimum"),
           ("parameter-max", "/maximum"), ("parameter-min", "/minimum"), ("default", "/default"), ("write-only", "/writeOnly"), ("read-only", "/readOnly"),
           ("any-of", "/anyOf"), ("one-of", "/oneOf"), ("const", "/enum"), ("additional-properties", "/additionalProperties"), ("type-", "/type")]


def oasdiff(index: Index, item: dict, walker: Walker) -> list[str]:
    kind, text = item["id"], item["text"]
    if "path" not in item:
        return []
    method, path = item["operation"], item["path"]
    op = f"{method} {path}"
    if kind.startswith(("api-path-", "api-removed", "endpoint-added", "endpoint-removed")):
        return [op] if op in index.entries else []
    if "security" in kind:
        return [c for c in [op + "#security"] if c in index.entries]
    if "operation-id" in kind:
        return [c for c in [op + "#operationId"] if c in index.entries]
    if "tag" in kind:
        return [c for c in [op + "#tags"] if c in index.entries]
    ticks = re.findall(r"`([^`]*)`", text)
    if m := re.search(r"status-(added|removed)", kind):
        return index.attach(f"{op} <{ticks[0]}", "")
    if "response-media-type" in kind:
        code = re.search(r"status `(\w+)`", text)
        return index.under(f"{op} <{code[1] if code else ''}") if code else []
    if "request-parameter" in kind and "new-" not in kind or "request parameter" in text:
        m = re.search(r"`(query|path|header|cookie|body)` request parameter `([^`]+)`", text) or re.search(r"`(query|path|header|cookie)` parameter `([^`]+)`", text)
        if m and m[1] == "body" and "parameter-property" not in kind:
            return index.attach(f"{op} >body", "")
        if m and m[1] != "body":
            c = f"{op} ?{m[1]}:{m[2]}"
            if kind.startswith("new-") or kind == "request-parameter-removed":
                return index.attach(c, "")
            if "enum-value" in kind:
                found = index.attach(c, f"/enum/{esc(ticks[0])}") or index.attach(c, "")
                return found or [e for e in index.under("") if e.endswith(f"@request/enum/{esc(ticks[0])}")]
            if "type-changed" in kind and "`format`" in text:
                return index.attach(c, "/format")
            if "became-" in kind and ("optional" in kind or "required" in kind):
                return index.attach(c, "/required")
            suffix = next((s for k, s in KEYWORD if k in kind), "")
            return index.attach(c, suffix)
    status = re.search(r"(?:status |with the |response )`(\w+)`(?: status)?", text) if "response" in kind else None
    status = next((t for t in reversed(ticks) if re.fullmatch(r"[1-5]\d\d|[1-5]XX|default", t)), None) if "response" in kind else None
    if "response" in kind and not status:
        return []
    if kind.startswith(("request-body-became-required", "request-body-became-optional")):
        return index.attach(f"{op} >body", "/required")
    where = f"{op} <{status}" if status else f"{op} >body"
    if re.match(r"request-body-(added|removed)", kind):
        return index.attach(where, "")
    if m := re.match(r"the `([^`]*)` (request|response) property const value `([^`]*)`", text):
        # The message leaves out where the property is, so look for that value.
        tail = f"/properties/{esc(m[1])}/enum" if m[1] else "/enum"
        found = []
        for c in index.under(""):
            if f"@{m[2]}" in c and c.endswith(tail):
                at = walker.value_at(c[:-len("/enum")])
                if isinstance(at, dict) and (at.get("const") == m[3] or m[3] in (at.get("enum") or [])):
                    found.append(c)
        return found
    # What is left is about a schema: find the property path in the text.
    is_body = "-body-" in kind
    value = None
    if "enum-value" in kind:
        value, prop = ticks[0], ticks[1] if len(ticks) > 1 else ""
    elif "pattern-added" in kind or "any-of" in kind or "one-of" in kind:
        prop = ticks[1] if len(ticks) > 1 else ""
    elif "pattern-changed" in kind:
        prop = next((t for t in ticks if walker.locate(method, path, status, SEGMENT.findall(t), False)), "")
    elif "max-length" in kind or "-min-" in kind or "-max-" in kind or kind.startswith(("new-", "request-", "response-")):
        prop = ticks[0] if ticks else ""
    else:
        prop = ""
    if is_body and "property" not in kind:
        prop = ""
    segments = SEGMENT.findall(prop)
    added = re.search(r"property-added|new-(?:optional|required)-request", kind)
    removed = re.search(r"property-removed", kind)
    found = walker.locate(method, path, status, segments, bool(added or removed))
    if not found:
        return []
    component, pointer = found
    if not segments:
        # A statement about the body as a whole is about the body before the component that it names,
        # and never about every edit inside that component.
        suffix = next((x for k, x in KEYWORD if k in kind), "/type")
        if own := index.attach(where, suffix):
            return own
        if component and value is None:
            return index.attach(f"{component}@{'response' if status else 'request'}", suffix)
    here = "/type" if not segments else f"/properties/{esc(segments[0])}"
    return oasdiff_schema(index, kind, component, pointer, where, status, bool(added or removed), value) or index.attach(where, here)


def oasdiff_schema(index: Index, kind: str, component, pointer: str, where: str, status, came_or_went: bool, value) -> list[str]:
    base = f"{component}@{'response' if status else 'request'}" if component else where
    if came_or_went:
        return index.attach(base, pointer)
    if value is not None:
        return index.attach(base, f"{pointer}/enum/{esc(value)}") or index.attach(base, pointer + "/enum")
    if "became-optional" in kind or "became-required" in kind:
        parent, _, name = pointer.rpartition("/properties/")
        return index.attach(base, f"{parent}/required/{name}")
    if "type-changed" in kind or "type-generalized" in kind or "type-specialized" in kind:
        return index.attach(base, pointer + "/type") or index.attach(base, pointer + "/format")
    suffix = next((s for k, s in KEYWORD if k in kind), "")
    return index.attach(base, pointer + suffix) or (index.attach(base, pointer) if suffix in ("/anyOf", "/oneOf", "/nullable") else [])


NAME = r"[A-Za-z_][A-Za-z0-9_]*"
INSPECTOR = [
    (rf"^Argument ({NAME})\.({NAME})\(({NAME}):\).*(added|removed)", "{0}.{1}({2}:)", ()),
    (rf"^Argument ({NAME}): .* (?:added to|removed from) field ({NAME})\.({NAME})", "{1}.{2}({0}:)", ()),
    (rf"^Type for argument ({NAME}) on field ({NAME})\.({NAME}) changed", "{1}.{2}({0}:)", ("#type",)),
    (rf"^(?:Field argument|Argument) ({NAME})\.({NAME})\(({NAME}):?\) changed type", "{0}.{1}({2}:)", ("#type",)),
    (rf"^Argument ({NAME})\.({NAME})\(({NAME}):\) is deprecated", "{0}.{1}({2}:)", ("#deprecated",)),
    (rf"^Default value .* argument ({NAME}) on field ({NAME})\.({NAME})", "{1}.{2}({0}:)", ("#default",)),
    (rf"^Enum value ({NAME})\.({NAME}) (?:\(.*\) )?was (?:added|removed)", "{0}.{1}", ()),
    (rf"^Enum value ({NAME}) (?:\(.*\) )?was (?:added to|removed from) enum ({NAME})", "{1}.{0}", ()),
    (rf"^Enum value ({NAME})\.({NAME}) was deprecated", "{0}.{1}", ("#deprecated",)),
    (rf"^Member ({NAME}) was (?:added to|removed from) Union type ({NAME})", "{1}|{0}", ()),
    (rf"^({NAME}) (?:object type )?implements? ({NAME})", "{0}&{1}", ()),
    (rf"^(?:Object field|Interface field|Input field|Field) ({NAME})\.({NAME}) changed type", "{0}.{1}", ("#type",)),
    (rf"^(?:Object field|Interface field|Input field|Field) ({NAME})\.({NAME}) is deprecated", "{0}.{1}", ("#deprecated",)),
    (rf"^(?:Object field|Interface field|Input field|Field) ({NAME})\.({NAME}) (?:of type \S+ )?(?:\(with default value\) )?was (?:added|removed)", "{0}.{1}", ()),
    (rf"^Field ({NAME}) (?:\(deprecated\) )?was (?:added to|removed from) (?:object|interface) type ({NAME})", "{1}.{0}", ()),
    (rf"^Input field ({NAME}) (?:of type \S+ )?(?:with default value .* )?was (?:added to|removed from) input object type ({NAME})", "{1}.{0}", ()),
    (rf"^Type ({NAME}) was (?:added|removed)", "{0}", ()),
    (rf"^Directive @?({NAME}) was (?:added|removed)", "@{0}", ()),
]
def inspector(index: Index, message: str) -> list[str]:
    if re.search(r"^Description |\b(has )?description\b", message[:200]):
        return []  # descriptions are out of scope
    for pattern, shape, aspects in INSPECTOR:
        if m := re.search(pattern, message):
            return graphql_coordinate(index, shape.format(*m.groups()), aspects)
    return []


def buf_across_rename(index: Index, text: str, rename: Rename, was: str) -> list[str]:
    """The old element that a deletion names. buf leaves the package out of the name."""
    if m := re.search(r'field "(\d+)"(?: with name "([^"]+)")? on message "([^"]+)"', text, re.I):
        message, number = f"{was}.{m[3]}", int(m[1])
        name = m[2] or rename.old["messages"].get(message, {}).get(number, {}).get("name", "")
        return rename.gone(index, f"{message}.{name}", number)
    if m := re.search(r'enum value "(\d+)"(?: with name "([^"]+)")? on enum "([^"]+)"', text, re.I):
        enum, number = f"{was}.{m[3]}", int(m[1])
        name = m[2] or next((n for n, v in rename.old["enums"].get(enum, {}).items() if v["number"] == number), "")
        return rename.gone(index, f"{enum}.{name}", number, value=True)
    if m := re.search(r'RPC "([^"]+)" on service "([^"]+)"', text, re.I):
        return rename.gone(index, f"{was}.{m[2]}.{m[1]}")
    if m := re.search(r'oneof "([^"]+)" on message "([^"]+)"', text, re.I):
        return rename.gone(index, f"{was}.{m[2]}.{m[1]}")
    m = re.search(r'(?:message|enum|service) "([^"]+)"', text)
    return rename.gone(index, f"{was}.{m[1]}") if m else []


def buf(index: Index, item: dict, package: str, map_fields: dict, rename: Rename | None = None, was: str = "") -> list[str]:
    """`map_fields` gives the number of each old map field by its entry type, `Message.FieldEntry`.

    `package` is the file's package on the new side and `was` on the old side.
    """
    text, kind = item["message"], item["type"]
    if kind == "FILE_SAME_PACKAGE":
        return [c for c in index.entries if c.endswith("#package")]
    if rename and "_NO_DELETE" in kind and rename.moved(was):
        return buf_across_rename(index, text, rename, was)
    m = re.search(r'field "(\d+)".* on message "([^"]+)"', text, re.I)
    if m:
        return protobuf_field(index, f"{package}.{m[2]}", m[1], FIELD_ASPECT.get(kind, ""))
    m = re.search(r'(?:message|enum|service) "([^"]+)"', text)
    if m:
        name = f"{package}.{m[1]}"
        found = protobuf_element(index, name)
        if m[1] in map_fields:
            message, _, _ = name.rpartition(".")
            found = protobuf_field(index, message, map_fields[m[1]]) or found
        return found
    m = re.search(r'enum value "(\d+)"(?: with name "([^"]+)")? on enum "([^"]+)"', text, re.I)
    if m:
        return [c for c in [f"{package}.{m[3]}.{m[2]}"] if c in index.entries]
    m = re.search(r'RPC "([^"]+)" on service "([^"]+)"', text, re.I)
    return [c for c in [f"{package}.{m[2]}/{m[1]}"] if c in index.entries] if m else []


# ----------------------------------------------------------------- metrics

def wilson(hits: int, total: int) -> list[float] | None:
    """95% Wilson score interval in percent."""
    if not total:
        return None
    z, p = 1.959964, hits / total
    centre, half = p + z * z / (2 * total), z * math.sqrt(p * (1 - p) / total + z * z / (4 * total * total))
    low, high = (centre - half) / (1 + z * z / total), (centre + half) / (1 + z * z / total)
    return [round(100 * max(0.0, low), 1), round(100 * min(1.0, high), 1)]


def ratio(hits: int, total: int) -> dict:
    return {"hits": hits, "of": total, "percent": round(100 * hits / total, 1) if total else None, "interval_95": wilson(hits, total)}


def score(rows: list[tuple[str, str | None]]) -> dict:
    """Metrics for (label, verdict) rows. A verdict of None means the tool said nothing.

    Needs-review labels count neither for nor against: they are counted on their
    own, and `precision_strict` shows the figure if each one called breaking were
    an error.
    """
    n = defaultdict(int)
    for label, verdict in rows:
        n[(label, verdict)] += 1
    tp, fp = n[("breaking", "breaking")], n[("non-breaking", "breaking")]
    review_called = n[("needs-review", "breaking")]
    real = sum(v for (label, _), v in n.items() if label == "breaking")
    surfaced = n[("breaking", "needs-review")]
    sent = {k: n[(k, "needs-review")] for k in ("breaking", "needs-review", "non-breaking")}
    return {
        "labels": {k: sum(v for (label, _), v in n.items() if label == k) for k in ("breaking", "needs-review", "non-breaking")},
        "true_positives": tp,
        "false_positives": fp,
        "needs_review_called_breaking": review_called,
        "missed": real - tp,
        "missed_but_sent_to_review": surfaced,
        "missed_and_called_non_breaking": n[("breaking", "non-breaking")],
        "missed_silently": n[("breaking", None)],
        "precision": ratio(tp, tp + fp),
        "precision_strict": ratio(tp, tp + fp + review_called),
        "recall": ratio(tp, real),
        "surfaced": ratio(tp + surfaced, real),
        "sent_to_review": {"labels": sent, "real_breaks": ratio(surfaced, sum(sent.values()))},
    }


def edit_kind(fmt: str, coordinate: str, op: str) -> str:
    """A name for the kind of edit, such as `response property removed`, from the coordinate alone."""
    def last(text: str) -> str:
        parts = re.sub(r"~\d+$", "", text).split("/")
        named = {"properties": "property", "required": "required property", "enum": "enum value", "anyOf": "union member", "oneOf": "union member", "allOf": "allOf member"}
        if len(parts) > 2 and parts[-2] in named and not (parts[-2] in ("required", "enum") and parts[-1] in SHAPE and parts[-3] == "properties"):
            return named[parts[-2]]
        return "reference" if parts[-1] == "$ref" else parts[-1]

    if fmt == "openapi":
        if m := re.fullmatch(r"([^ ]+)@(request|response|unused)(/.*)?", coordinate):
            return f"{m[2]} {last(m[3]) if m[3] else 'schema'} {op}"
        if coordinate.startswith("#"):
            return f"document {coordinate[1:]} {op}"
        # `[webhook ]METHOD /path`, then one place in the operation, `#aspect` or nothing.
        m = re.match(r"(webhook )?[A-Z]+ [^ ]*?(?: ([?<>~])(.*)|#(\w+))?$", coordinate)
        if not m or not m[2]:
            return f"operation {m[4] + ' ' if m and m[4] else ''}{op}"
        mark, rest = m[2], re.sub(r"\[[^\]]+\]", "[]", m[3])
        side = {"?": "parameter", "<": "response", ">": "request", "~": "callback"}[mark]
        if m[1]:  # the consumer reads what a webhook sends
            side = {"response": "request", "request": "response"}.get(side, side)
        if mark == "~":
            return f"callback {op}"
        if aspect := re.search(r"#(\w+)(?::.*)?$", rest):
            return f"{side} {aspect[1]} {op}"
        if rest.endswith("[]"):
            return f"{side} media type {op}"
        if mark == "<" and rest.endswith("}") and "{" in rest:
            return f"response header {op}"
        head, slash, pointer = rest.partition("/")
        whole = {"?": "", "<": " status", ">": " body"}[mark]
        return f"{side} {last('/' + pointer)} {op}" if slash else f"{side}{whole} {op}"
    base, _, aspect = coordinate.partition("#")
    if fmt == "graphql":
        what = ("argument" if base.endswith(":)") else "directive" if base.startswith("@") else "union member" if "|" in base else "interface" if "&" in base
                else "enum value" if re.search(r"\.[A-Z][A-Z0-9_]*$", base) else "field" if "." in base else "type")
        return f"{what} {aspect + ' ' if aspect else ''}{op}"
    if base.startswith("file:"):
        return f"file {aspect.split(':')[0].split(' ')[0]} {op}".replace("  ", " ")
    if m := re.match(r"\d+(?:/(\w+)|#(option).*)?$", aspect):
        return f"field {m[1] or m[2] or ''} {op}".replace("  ", " ")
    what = "method" if "/" in base else "enum value" if re.search(r"\.[A-Z][A-Z0-9_]*$", base) else "definition"
    return f"{what} {aspect.split(':')[0] + ' ' if aspect else ''}{op}"


def average(values: list[float | None]) -> dict:
    known = [v for v in values if v is not None]
    return {"percent": round(sum(known) / len(known), 1) if known else None, "pairs": len(known)}


def gate(rows: list[dict]) -> dict:
    """Was failing the build right? One row per pair with `should`, `did` and `named`.

    A build can fail on a pair with a real break for the wrong reason only.
    `named` says that at least one real break was among the breaking findings.
    """
    n = defaultdict(int)
    for r in rows:
        n[(r["should"], r["did"])] += 1
    return {"pairs": len(rows), "failed_rightly": n[(True, True)],
            "failed_rightly_naming_a_real_break": sum(r["should"] and r["did"] and r["named"] for r in rows), "failed_wrongly": n[(False, True)],
            "passed_rightly": n[(False, False)], "passed_wrongly": n[(True, False)],
            "right": ratio(n[(True, True)] + n[(False, False)], len(rows))}
