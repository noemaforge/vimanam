"""Offline tests for the labelled accuracy benchmark, on small made-up data."""

from __future__ import annotations

import contextlib
import copy
import hashlib
import importlib.util
import io
import json
import shutil
import signal
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE / "labelled-accuracy"))
import compare  # noqa: E402
import match  # noqa: E402

spec = importlib.util.spec_from_file_location("labelled", HERE / "benchmark-labelled-accuracy.py")
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)


def entry(coordinate, label="breaking", op="changed", **more):
    return {"coordinate": coordinate, "op": op, "label": label, "reason": "made up", **more}


def index(*coordinates, **ops):
    return match.Index([c if isinstance(c, dict) else entry(c) for c in coordinates])


def component(name, pointer, direction="response", **more):
    return {"id": "vc2_x", "kind": "constraint_changed", "native_kind": "component_schema_changed",
            "native": {"format": "openapi", "method": None, "path": None, "parameter_in": None, "status": None, "pointer": f"/types/{name}{pointer}"},
            "details": {"component": name, "direction": direction, "schema_change": {"pointer": pointer}, **more}}


NONE = {"names": {}}


class Compare(unittest.TestCase):
    def spec(self, schema, **operation):
        return {"openapi": "3.0.0", "info": {"title": "t", "version": "1"},
                "paths": {"/a": {"get": {"responses": {"200": {"description": "", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/A"}}}}}, **operation}}},
                "components": {"schemas": {"A": schema}}}

    def coordinates(self, old, new):
        return {r["coordinate"]: r["op"] for r in compare.openapi(self.spec(old), self.spec(new))}

    def test_a_shared_component_change_is_listed_once_per_direction(self):
        old = {"type": "object", "required": ["x"], "properties": {"x": {"type": "string"}, "y": {"type": "string"}}}
        new = {"type": "object", "properties": {"x": {"type": "string", "nullable": True}}}
        found = self.coordinates(old, new)
        self.assertEqual(found, {"A@response/properties/x/nullable": "changed", "A@response/properties/y": "removed", "A@response/required/x": "removed"})

    def test_annotations_are_out_of_scope(self):
        self.assertEqual(self.coordinates({"type": "string", "description": "a"}, {"type": "string", "description": "b", "x-y": 1}), {})

    def test_graphql_arguments_types_and_members(self):
        rows = compare.graphql("type Query { a(b: Int): String! }\nenum E { X Y }", "type Query { a(b: Int!): String }\nenum E { X }")
        self.assertEqual({r["coordinate"] for r in rows}, {"Query.a(b:)#type", "Query.a#type", "E.Y"})

    def test_protobuf_fields_are_keyed_by_number(self):
        old = {"a.proto": 'syntax = "proto3"; package p; message M { string a = 1; int32 b = 2; }'}
        new = {"a.proto": 'syntax = "proto3"; package p; message M { string z = 1; string c = 3; }'}
        self.assertEqual({r["coordinate"]: r["op"] for r in compare.protobuf(old, new)},
                         {"p.M#1/name": "changed", "p.M#2": "removed", "p.M#3": "added"})

    def test_a_component_that_moves_into_or_out_of_a_union_is_still_compared(self):
        ref, item = {"$ref": "#/components/schemas/B"}, {"type": "object", "properties": {"x": {"type": "string"}, "y": {"type": "string"}}}
        less = {"type": "object", "properties": {"x": {"type": "string"}}}

        def found(before, after):
            old, new = self.spec({"type": "object", "properties": {"p": before}}), self.spec({"type": "object", "properties": {"p": after}})
            old["components"]["schemas"]["B"], new["components"]["schemas"]["B"] = item, less
            return {r["coordinate"] for r in compare.openapi(old, new)}

        for wrapped in ({"anyOf": [ref, {"type": "null"}]}, {"oneOf": [{"type": "string"}, ref]}):
            for pair in ((ref, wrapped), (wrapped, ref)):
                coordinates = found(*pair)
                self.assertIn("B@response/properties/y", coordinates)
                self.assertFalse([c for c in coordinates if c.startswith("B@") and not c.startswith("B@response/")])
        self.assertIn("B@response/properties/y", found({"type": "array", "items": ref}, {"type": "object", "properties": {"q": ref}}))
        # Without a reference on the other side, the component is no longer the same place.
        self.assertNotIn("B@response/properties/y", found(ref, {"type": "string"}))

        # The same for a member of a union that is replaced, and for a union that is replaced as a whole.
        many = {"type": "array", "items": ref}
        self.assertIn("B@response/properties/y", found({"anyOf": [ref, {"type": "string"}]}, {"anyOf": [many, {"type": "string"}]}))
        self.assertIn("B@response/properties/y", found({"anyOf": [ref, {"type": "string"}]}, many))

    def test_webhooks_are_read_by_the_consumer(self):
        doc = lambda *names: {"openapi": "3.1.0", "paths": {}, "webhooks": {"w": {"post": {"requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/B"}}}}, "responses": {}}}},
                              "components": {"schemas": {"B": {"type": "object", "properties": {n: {"type": "string"} for n in names}}}}}
        self.assertEqual({r["coordinate"] for r in compare.openapi(doc("x", "y"), doc("x"))}, {"B@response/properties/y"})

    def test_direction_of_a_component_in_a_request_union(self):
        def spec(schema, body):
            out = self.spec({"type": "string"})
            out["paths"]["/a"]["get"]["requestBody"] = {"content": {"application/json": {"schema": body}}}
            out["components"]["schemas"]["B"] = schema
            return out
        ref = {"$ref": "#/components/schemas/B"}
        rows = compare.openapi(spec({"type": "object"}, {"anyOf": [ref, {"type": "null"}]}), spec({"type": "object", "properties": {"n": {"type": "string"}}}, ref))
        self.assertIn("B@request/properties/n", {r["coordinate"] for r in rows})

    def operations(self, before, after):
        return {r["coordinate"]: r["op"] for r in compare.openapi(self.spec({"type": "string"}, **before), self.spec({"type": "string"}, **after))}

    def test_callbacks_turn_the_direction_around(self):
        def op(**schema):
            return {"callbacks": {"done": {"{$request.body#/url}": {"post": {
                "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/C"}}}}, "responses": {"200": {"description": ""}}}}}}}
        old, new = self.spec({"type": "string"}, **op()), self.spec({"type": "string"}, **op())
        old["components"]["schemas"]["C"] = {"type": "object", "properties": {"x": {"type": "string"}}}
        new["components"]["schemas"]["C"] = {"type": "object"}
        self.assertEqual({r["coordinate"] for r in compare.openapi(old, new)}, {"C@response/properties/x"})
        self.assertEqual(self.operations(op(), {}), {"GET /a ~done POST {$request.body#/url}": "removed"})

    def test_headers_links_encodings_and_parameter_content(self):
        def response(**more):
            return {"responses": {"200": {"description": "", **more}}}
        head = lambda required: response(headers={"X-A": {"required": required, "schema": {"type": "string"}}})
        self.assertEqual(self.operations(head(True), head(False)), {"GET /a <200{x-a}/required": "changed"})
        self.assertEqual(self.operations(response(links={"next": {"operationId": "b"}}), response()), {"GET /a <200#link:next": "removed"})
        body = lambda kind: {"requestBody": {"content": {"multipart/form-data": {"schema": {"type": "object"}, "encoding": {"f": {"contentType": kind}}}}}}
        self.assertEqual(self.operations(body("image/png"), body("image/gif")), {"GET /a >body[multipart/form-data]#encoding:f": "changed"})
        query = lambda media, kind: {"parameters": [{"in": "query", "name": "q", "content": {media: {"schema": {"type": kind}}}}]}
        self.assertEqual(self.operations(query("application/json", "string"), query("text/plain", "string")), {"GET /a ?query:q#content": "changed"})
        self.assertEqual(self.operations(query("text/plain", "string"), query("text/plain", "integer")), {"GET /a ?query:q/type": "changed"})

    def test_graphql_specified_by(self):
        rows = compare.graphql('scalar D @specifiedBy(url: "https://a")', 'scalar D @specifiedBy(url: "https://b")')
        self.assertEqual([r["coordinate"] for r in rows], ["D#specifiedBy"])

    def proto(self, old, new, head='syntax = "proto3"; package p; '):
        return {r["coordinate"]: r["op"] for r in compare.protobuf({"a.proto": head + old}, {"a.proto": head + new})}

    def test_protobuf_extension_ranges_and_public_imports(self):
        self.assertEqual(self.proto("message M { extensions 100 to 200; }", "message M { extensions 100 to 150 [verification = UNVERIFIED]; string a = 1; }"),
                         {"p.M#extensions": "changed", "p.M#1": "added"})
        self.assertEqual(self.proto('import public "b.proto";', 'import "b.proto";'), {'file:a.proto#import public "b.proto"': "removed"})

    def test_protobuf_types_are_compared_by_what_they_name(self):
        both = "message B {} message M { %s B %s b = 1; } "
        self.assertEqual(self.proto(both % ("", ""), "message B {} message M { .p.B b = 1; } "), {})
        self.assertEqual(self.proto(both % ("", ""), both % ("message B {}", "")), {"p.M.B": "added", "p.M#1/type": "changed"})


    def test_a_reference_that_joins_an_all_of_is_not_removed(self):
        def found(before, after, new_a=None):
            old, new = self.spec({}), self.spec({})
            for doc, schema in ((old, before), (new, after)):
                doc["paths"]["/a"]["get"]["responses"]["200"]["content"]["application/json"]["schema"] = schema
                doc["components"]["schemas"] = {"A": {"type": "object", "properties": {"x": {"type": "string"}, "y": {"type": "string"}}}, "B": {"type": "object"}}
            new["components"]["schemas"]["A"] = new_a or new["components"]["schemas"]["A"]
            return {r["coordinate"]: r["op"] for r in compare.openapi(old, new)}

        a, b = ({"$ref": f"#/components/schemas/{n}"} for n in "AB")
        self.assertEqual(found(a, {"allOf": [a, b]}), {"GET /a <200/allOf/1": "added"})
        self.assertEqual(found({"allOf": [b, a]}, a), {"GET /a <200/allOf/0": "removed"})
        # Keywords next to the reference are compared too.
        self.assertEqual(found({**a, "maxProperties": 1}, {"allOf": [a, b]}), {"GET /a <200/allOf/1": "added", "GET /a <200/maxProperties": "removed"})
        # What changed inside the component is still listed, and so is a reference that is replaced.
        self.assertEqual(found(a, {"allOf": [a, b]}, {"type": "object", "properties": {"x": {"type": "string"}}}),
                         {"GET /a <200/allOf/1": "added", "A@response/properties/y": "removed"})
        self.assertEqual(found(a, {"allOf": [b, {"type": "object"}]}), {"GET /a <200/allOf/0": "removed", "GET /a <200/allOf/0~2": "added", "GET /a <200/allOf/1": "added"})

    def test_references_that_go_round_in_circles(self):
        ref = lambda n: {"$ref": f"#/components/schemas/{n}"}
        doc = {"openapi": "3.0.0", "components": {"schemas": {"A": ref("B"), "B": ref("A")}}}
        self.assertEqual(compare.Spec(doc).resolve(ref("A")), {})

        # Each side is a reference where the other is written out, for ever.
        p = lambda schema: {"type": "object", "properties": {"p": schema}}
        old, new = self.spec({}), self.spec({})
        for doc, schema in ((old, p(ref("B"))), (new, p(p(ref("C"))))):
            doc["components"]["schemas"] = {"A": schema, "B": p(p(ref("B"))), "C": p(p(ref("C")))}
        self.assertEqual({r["op"] for r in compare.openapi(old, new)}, {"inlined", "extracted"})

    def test_a_component_that_one_side_lacks(self):
        ref = {"$ref": "#/components/schemas/B"}
        old, new = (self.spec({"type": "object", "properties": {"p": ref}}) for _ in "on")
        for doc in (old, new):  # The other side points at nothing.
            both = {"A": doc["components"]["schemas"]["A"], "B": {"type": "object"}}
            doc["components"]["schemas"] = both
            self.assertEqual(compare.openapi(old, new), [])
            del both["B"]

    def test_graphql_one_of(self):
        rows = compare.graphql("input I { a: Int b: Int }", "input I @oneOf { a: Int b: Int }")
        self.assertEqual([(r["coordinate"], r["before"], r["after"]) for r in rows], [("I#oneOf", False, True)])

    def test_two_files_that_extend_one_message(self):
        def files(a, b):
            head = 'syntax = "proto3"; package p; '
            block = "extend google.protobuf.FieldOptions { %s }"
            return {"a.proto": head + (block % a if a else ""), "b.proto": head + (block % b if b else "")}

        def found(old, new):
            return {r["coordinate"].removeprefix("p.[google.protobuf.FieldOptions]"): r["op"] for r in compare.protobuf(files(*old), files(*new))}

        one, two = "string s = 1001;", "string t = 1002;"
        self.assertEqual(found((one, two), (one.replace("string", "int32"), two)), {"#1001/type": "changed"})
        self.assertEqual(found((one, two), (one, two.replace("string", "int32"))), {"#1002/type": "changed"})
        self.assertEqual(found((one, two), (one, "")), {"#1002": "removed"})
        self.assertEqual(found((one, ""), (one, two)), {"#1002": "added"})
        self.assertEqual(found((one, two), ("", two + one)), {"#1001/file": "changed"})
        self.assertEqual(compare.protobuf(files("", ""), files(one, two))[0]["info"]["file"], "a.proto, b.proto")


class Attach(unittest.TestCase):
    def test_exact_then_around_then_inside(self):
        ix = index("A@response/properties/x", "A@response/properties/y/enum/v")
        self.assertEqual(ix.attach("A@response", "/properties/x"), ["A@response/properties/x"])
        self.assertEqual(ix.attach("A@response", "/properties/x/type"), ["A@response/properties/x"])
        self.assertEqual(ix.attach("A@response", "/properties/y"), ["A@response/properties/y/enum/v"])
        self.assertEqual(ix.attach("A@response", "/properties/z"), [])
        self.assertEqual(ix.attach("B@response", "/properties/x"), [])

    def test_required_member_of_a_new_property(self):
        self.assertEqual(index("A@request/properties/x").attach("A@request", "/required/x"), ["A@request/properties/x"])

    def test_a_restructured_place_covers_its_keywords_and_no_sibling(self):
        ix = index(entry("A@response/properties/x/anyOf", op="restructured"))
        self.assertEqual(ix.attach("A@response", "/properties/x/type"), ["A@response/properties/x/anyOf"])
        self.assertEqual(ix.attach("A@response", "/properties/x/default"), [])
        self.assertEqual(ix.attach("A@response", "/properties/xy/type"), [])

    def test_an_operation_does_not_reach_a_longer_path(self):
        self.assertEqual(index("GET /a/b", "GET /a?q").attach("GET /a", ""), [])

    def test_const_and_enum_are_one_place(self):
        self.assertEqual(index("A@request/properties/t/enum").attach("A@request", "/properties/t/const"), ["A@request/properties/t/enum"])


    def test_the_union_member_that_moved_is_named_only_when_there_is_one(self):
        first, second = (entry(f"A@response/properties/{n}/anyOf/1", op="added") for n in "xy")
        self.assertEqual(index(first, entry("A@request/anyOf/1", op="added")).moved_union("response"), [first["coordinate"]])
        self.assertEqual(index(first, second).moved_union("response"), [])
        self.assertEqual(index({**first, "op": "changed"}).moved_union("response"), [])


class Vimanam(unittest.TestCase):
    def test_a_type_fact_takes_the_strictest_direction(self):
        ix = index(entry("A@request/properties/x", "non-breaking"), entry("A@response/properties/x", "breaking"))
        fact = {"kind": "field_removed", "native_kind": "surface_changed", "native": {"format": "openapi", "pointer": "/types/A/properties/x"}, "details": {}}
        self.assertEqual(match.vimanam(ix, "openapi", fact, NONE), ["A@response/properties/x"])

    def test_direction_separates_component_changes(self):
        ix = index("A@request/properties/x", "A@response/properties/x")
        self.assertEqual(match.vimanam(ix, "openapi", component("A", "/properties/x", "request"), NONE), ["A@request/properties/x"])

    def test_severity_never_changes_a_match(self):
        ix = index("A@response/properties/x")
        found = [match.vimanam(ix, "openapi", {**component("A", "/properties/x"), "severity": s}, NONE) for s in ("breaking", "review", "non_breaking")]
        self.assertEqual(found, [["A@response/properties/x"]] * 3)

    def test_graphql_falls_back_to_the_removed_type(self):
        ix = index("T", "U.f#type")
        change = lambda c, k: {"kind": "x", "native_kind": k, "native": {"format": "graphql", "coordinate": c}, "details": {}}
        self.assertEqual(match.vimanam(ix, "graphql", change("T.f(a:)", "ARG_REMOVED"), NONE), ["T"])
        self.assertEqual(match.vimanam(ix, "graphql", change("U.f", "FIELD_TYPE_CHANGED"), NONE), ["U.f#type"])

    def test_protobuf_enum_values_are_scoped_to_the_parent(self):
        ix = index("p.M.Kind.SMALL", "p.M#1/name")
        value = {"kind": "enum_value_removed", "native_kind": "ENUM_VALUE_NO_DELETE", "native": {"format": "protobuf", "full_name": "p.M.SMALL", "number": 1}, "details": {}}
        field = {"kind": "field_renamed", "native_kind": "FIELD_SAME_NAME", "native": {"format": "protobuf", "full_name": "p.M.a", "number": 1}, "details": {}}
        self.assertEqual(match.vimanam(ix, "protobuf", value, NONE), ["p.M.Kind.SMALL"])
        self.assertEqual(match.vimanam(ix, "protobuf", field, NONE), ["p.M#1/name"])

    def test_protobuf_value_of_a_removed_enum(self):
        value = {"kind": "enum_value_removed", "native_kind": "ENUM_VALUE_NO_DELETE", "native": {"format": "protobuf", "full_name": "p.M.SMALL", "number": 1}, "details": {}}
        gone = lambda *names: index(*(entry(n, op="removed") for n in names))
        self.assertEqual(match.vimanam(gone("p.M.Kind"), "protobuf", value, NONE), ["p.M.Kind"])
        self.assertEqual(match.vimanam(gone("p.M.Kind", "p.M.Size"), "protobuf", value, NONE), [])  # it could be either

    def test_a_union_member_that_only_moved(self):
        ix = index("A@response/properties/x/anyOf/0~2", "A@response/properties/y/anyOf/1")
        self.assertEqual(match.vimanam(ix, "openapi", component("A", "/properties/x/anyOf/3/type"), NONE), ["A@response/properties/x/anyOf/0~2"])


class RenamedPackage(unittest.TestCase):
    """A record counts for the package line unless the element that it names is really gone or really new."""
    OLD = """syntax = "proto3"; package p.v1;
        message Same { string a = 1; int32 kept = 2; }
        message M { string a = 1; int32 b = 2; int64 c = 3; map<string, string> tags = 4; string moved = 5; oneof pick { string one = 6; } int32 last = 7; string slid = 12; map<string, string> kinds = 11; int32 left = 14; string right = 15; }
        message Gone { string x = 1; }
        enum E { ZERO = 0; ONE = 1; TWO = 2; }
        enum Old { NIL = 0; }
        service S { rpc Keep(M) returns (M); rpc Drop(M) returns (M); }"""
    NEW = """syntax = "proto3"; package p.v2;
        message Same { string a = 1; int64 kept = 2; }
        message M { string renamed = 1; int32 b = 2; string other = 3; map<string, string> labels = 4; string moved = 8; oneof pick { string one = 6; } string fresh = 9; map<string, string> extra = 10; int32 taker = 12; string slid = 13; map<string, int32> kinds = 11; string right = 14; }
        message Fresh { string x = 1; }
        enum E { ZERO = 0; UNO = 1; THREE = 3; }
        service S { rpc Keep(M) returns (M); rpc Add(M) returns (M); }"""

    def setUp(self):
        self.rows = compare.protobuf({"a.proto": self.OLD}, {"a.proto": self.NEW})
        self.index = match.Index([entry(r["coordinate"], "breaking", r["op"]) for r in self.rows])
        parsed = [{"a.proto": compare.Proto(t, "a.proto").parse()} for t in (self.OLD, self.NEW)]
        self.rename = match.Rename(*parsed)

    PACKAGE = ["file:a.proto#package"]
    GONE = {  # what a deletion names (field number, or None), and the changes that it counts for
        ("p.v1.Same", None): PACKAGE, ("p.v1.Same.a", 1): PACKAGE,
        ("p.v1.Same.kept", 2): PACKAGE,          # retyped: still there, and the record doesn't say "retyped"
        ("p.v1.M.a", 1): PACKAGE,                # renamed
        ("p.v1.M.moved", 5): PACKAGE,            # renumbered
        ("p.v1.M.c", 3): ["p.v2.M#3"],           # another field took the number
        ("p.v1.M.last", 7): ["p.v2.M#7"],        # deleted
        ("p.v1.M.slid", 12): PACKAGE,            # renumbered, and another field took the number
        ("p.v1.M.KindsEntry", None): PACKAGE,    # still there, with another value type
        ("p.v1.M.pick", None): PACKAGE,
        ("p.v1.M.TagsEntry", None): ["p.v2.M#4/name"],  # the entry type has another name, because the field has
        ("p.v1.M.TagsEntry.key", 1): ["p.v2.M#4/name"],
        ("p.v1.Gone", None): ["p.v2.Gone"], ("p.v1.Gone.x", 1): ["p.v2.Gone"],
        ("p.v1.S", None): PACKAGE, ("p.v1.S.Keep", None): PACKAGE, ("p.v1.S.Drop", None): ["p.v2.S/Drop"],
        ("p.v1.E", None): PACKAGE, ("p.v1.Old", None): ["p.v2.Old"], ("p.v1", None): PACKAGE,
    }

    def test_vimanam_deletions(self):
        for (name, number), want in self.GONE.items():
            kind = "field_removed" if number else "operation_removed" if name.startswith("p.v1.S.") else "type_removed"
            change = {"kind": kind, "native_kind": "X_NO_DELETE", "native": {"format": "protobuf", "full_name": name, "number": number}, "details": {}}
            self.assertEqual(match.vimanam(self.index, "protobuf", change, {"names": {}, "rename": self.rename}), want, name)

    def test_buf_deletions_follow_the_same_rule(self):
        for (name, number), want in self.GONE.items():
            message, _, last = name.removeprefix("p.v1").lstrip(".").rpartition(".")
            if name == "p.v1":
                continue
            text = (f'Previously present field "{number}" with name "{last}" on message "{message}" was deleted.' if number
                    else f'Previously present RPC "{last}" on service "S" was deleted.' if message == "S"
                    else f'Previously present oneof "{last}" on message "{message}" was deleted.' if last == "pick"
                    else f'Previously present message "{name[5:]}" was deleted from file.')
            self.assertEqual(match.buf(self.index, {"type": "X_NO_DELETE", "message": text}, "p.v2", {}, self.rename, "p.v1"), want, text)
        unnamed = {"type": "FIELD_NO_DELETE", "message": 'Previously present field "7" on message "M" was deleted.'}
        self.assertEqual(match.buf(self.index, unnamed, "p.v2", {}, self.rename, "p.v1"), ["p.v2.M#7"])

    def test_enum_values(self):
        for name, number, want in (("ZERO", 0, self.PACKAGE), ("ONE", 1, self.PACKAGE), ("TWO", 2, ["p.v2.E.TWO"]), ("NIL", 0, ["p.v2.Old"])):
            change = {"kind": "enum_value_removed", "native_kind": "ENUM_VALUE_NO_DELETE", "native": {"format": "protobuf", "full_name": f"p.v1.{name}", "number": number}, "details": {}}
            self.assertEqual(match.vimanam(self.index, "protobuf", change, {"rename": self.rename}), want, name)
            text = f'Previously present enum value "{number}" on enum "{"Old" if name == "NIL" else "E"}" was deleted.'
            self.assertEqual(match.buf(self.index, {"type": "ENUM_VALUE_NO_DELETE", "message": text}, "p.v2", {}, self.rename, "p.v1"), want, name)

    def test_additions(self):
        for name, number, want in (("p.v2.Same", None, self.PACKAGE), ("p.v2.M.renamed", 1, self.PACKAGE), ("p.v2.M.LabelsEntry", None, self.PACKAGE),
                                   ("p.v2.M.fresh", 9, ["p.v2.M#9"]), ("p.v2.M.other", 3, ["p.v2.M#3"]), ("p.v2.M.slid", 13, self.PACKAGE), ("p.v2.M.right", 14, self.PACKAGE), ("p.v2.M.KindsEntry", None, self.PACKAGE), ("p.v2.M.ExtraEntry", None, ["p.v2.M#10"]), ("p.v2.Fresh", None, ["p.v2.Fresh"]),
                                   ("p.v2.Fresh.x", 1, ["p.v2.Fresh"]), ("p.v2.S.Add", None, ["p.v2.S/Add"]), ("p.v2", None, self.PACKAGE)):
            change = {"kind": "x_added", "native_kind": "PROTOBUF_SURFACE_CHANGED", "native": {"format": "protobuf", "full_name": name, "number": number}, "details": {}}
            self.assertEqual(match.vimanam(self.index, "protobuf", change, {"rename": self.rename}), want, name)

    def test_a_record_that_names_the_edit_counts_for_it(self):
        self.assertEqual(match.buf(self.index, {"type": "FILE_SAME_PACKAGE", "message": 'File package changed from "p.v1" to "p.v2".'}, "p.v2", {}, self.rename, "p.v1"), self.PACKAGE)
        named = {"type": "FIELD_SAME_NAME", "message": 'Field "1" on message "M" changed name from "a" to "renamed".'}
        self.assertEqual(match.buf(self.index, named, "p.v2", {}, self.rename, "p.v1"), ["p.v2.M#1/name"])
        change = {"kind": "field_renamed", "native_kind": "FIELD_SAME_NAME", "native": {"format": "protobuf", "full_name": "p.v2.M.renamed", "number": 1}, "details": {}}
        self.assertEqual(match.vimanam(self.index, "protobuf", change, {"rename": self.rename}), ["p.v2.M#1/name"])
        package = {"kind": "wire_identity_changed", "native_kind": "FILE_SAME_PACKAGE", "native": {"format": "protobuf", "full_name": "p.v1"}, "details": {}}
        self.assertEqual(match.vimanam(self.index, "protobuf", package, {"rename": self.rename}), self.PACKAGE)

    def test_no_rename_without_a_new_package(self):
        parsed = {"a.proto": compare.Proto(self.OLD, "a.proto").parse()}
        self.assertEqual(match.Rename(parsed, parsed).packages, {})


class Baselines(unittest.TestCase):
    def setUp(self):
        a = {"type": "object", "properties": {"list": {"type": "array", "items": {"$ref": "#/components/schemas/B"}}}}
        doc = lambda b: {"openapi": "3.0.0", "paths": {"/a": {"get": {"responses": {"200": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/A"}}}}}}}},
                         "components": {"schemas": {"A": a, "B": b}}}
        self.walker = match.Walker(doc({"type": "object", "properties": {"gone": {"type": "string"}, "e": {"type": "string"}}}),
                                   doc({"type": "object", "properties": {"e": {"type": "string"}}}))
        self.index = index("B@response/properties/gone", "B@response/properties/e/enum/v", "GET /a <404")

    def oasdiff(self, kind, text):
        return match.oasdiff(self.index, {"id": kind, "text": text, "operation": "GET", "path": "/a"}, self.walker)

    def test_oasdiff_paths_are_followed_through_references(self):
        self.assertEqual(self.oasdiff("response-optional-property-removed", "removed the optional property `list/items/gone` from the response with the `200` status"),
                         ["B@response/properties/gone"])
        self.assertEqual(self.oasdiff("response-property-enum-value-added", "added the new `v` enum value to the `list/items/e` response property for the response status `200`"),
                         ["B@response/properties/e/enum/v"])
        self.index = index("B@response/properties/e/nullable", "B@response/properties/e/maxLength")
        self.assertEqual(self.oasdiff("response-property-became-nullable", "the response property `list/items/e` became nullable for the status `200`"), ["B@response/properties/e/nullable"])
        self.index = index("GET /a <404")
        self.assertEqual(self.oasdiff("response-non-success-status-added", "added the non-success response with the status `404`"), ["GET /a <404"])

    def test_oasdiff_parameters(self):
        ix = index("GET /a ?query:q/enum/v", "GET /a ?query:q/required", "GET /a ?query:q/maximum", "GET /a ?query:r")
        say = lambda kind, text: match.oasdiff(ix, {"id": kind, "text": text, "operation": "GET", "path": "/a"}, self.walker)
        self.assertEqual(say("request-parameter-enum-value-removed", "removed the enum value `v` from the `query` request parameter `q`"), ["GET /a ?query:q/enum/v"])
        self.assertEqual(say("request-parameter-became-required", "the `query` request parameter `q` became required"), ["GET /a ?query:q/required"])
        self.assertEqual(say("request-parameter-max-decreased", "for the `query` request parameter `q`, the max was decreased from `9` to `8`"), ["GET /a ?query:q/maximum"])
        self.assertEqual(say("request-parameter-removed", "deleted the `query` request parameter `r`"), ["GET /a ?query:r"])

    def test_oasdiff_unknown_place_matches_nothing(self):
        self.assertEqual(self.oasdiff("response-optional-property-removed", "removed the optional property `list/items/other` from the response with the `200` status"), [])

    def test_oasdiff_statements_about_a_whole_body(self):
        ref = {"$ref": "#/components/schemas/A"}
        a = {"type": "object", "properties": {"n": {"type": "string"}}}
        doc = lambda schema: {"openapi": "3.1.0", "paths": {"/a": {"get": {"requestBody": {"content": {"application/json": {"schema": schema}}}}}}, "components": {"schemas": {"A": a}}}
        walker = match.Walker(doc({"anyOf": [ref, {"type": "null"}]}), doc(ref))
        say = lambda ix: match.oasdiff(ix, {"id": "request-body-any-of-removed", "text": "removed `subschema #2` from the request body `anyOf` list", "operation": "GET", "path": "/a"}, walker)
        self.assertEqual(say(index("A@request/properties/n", "GET /a >body/anyOf")), ["GET /a >body/anyOf"])
        # It is not about a property that happens to be new inside the component.
        self.assertEqual(say(index("A@request/properties/n")), [])

    def test_inspector_messages(self):
        ix = index("T.f", "T.g(a:)#type", "E.V", "U|M")
        for message, want in (("Object field T.f was removed", ["T.f"]), ("Argument T.g(a:) changed type from Int to Int!", ["T.g(a:)#type"]),
                              ("Enum value E.V was removed", ["E.V"]), ("Member M was removed from Union type U", ["U|M"]),
                              ("Object field T.f description changed from it was removed to x", [])):
            self.assertEqual(match.inspector(ix, message), want, message)

    def test_buf_messages(self):
        ix = index("p.M#2/name", "p.M#7", "file:a.proto#package")
        item = lambda t, m: {"type": t, "message": m}
        self.assertEqual(match.buf(ix, item("FIELD_SAME_NAME", 'Field "2" on message "M" changed name from "a" to "b".'), "p", {}), ["p.M#2/name"])
        self.assertEqual(match.buf(ix, item("FILE_SAME_PACKAGE", 'File package changed from "o" to "p".'), "p", {}), ["file:a.proto#package"])
        self.assertEqual(match.buf(ix, item("MESSAGE_NO_DELETE", 'Previously present message "M.SecretsEntry" was deleted from file.'), "p", {"M.SecretsEntry": 7}), ["p.M#7"])


class Severities(unittest.TestCase):
    """The words and numbers that each tool uses for its verdicts."""
    pair = {"id": "p", "format": "openapi", "old": {"files": [{"path": "o.json"}]}, "new": {"files": [{"path": "n.json"}]}}

    def test_oasdiff_levels(self):
        items = [{"id": "api-removed", "level": n, "text": "", "operation": "GET", "path": "/a"} for n in (1, 2, 3)]
        with mock.patch.object(bench, "document", return_value={"openapi": "3.0.0"}), mock.patch.object(bench, "capped", return_value=json.dumps(items)):
            found = bench.oasdiff_findings(self.pair, Path("/x"), index("GET /a"))
        self.assertEqual([(f["verdict"], f["covers"]) for f in found], [(v, ["GET /a"]) for v in ("non-breaking", "needs-review", "breaking")])

    def test_graphql_inspector_marks(self):
        text = "\x1b[31m✖\x1b[39m  Field T.f was removed\n⚠  Field T.g was removed\n✔  Field T.h was removed\nDetected 3 changes\n"
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(bench, "capped", return_value=text):
            for side, name in (("old", "o.json"), ("new", "n.json")):
                (Path(tmp) / "p" / side).mkdir(parents=True)
                (Path(tmp) / "p" / side / name).write_text("{}")
            found = bench.inspector_findings(self.pair, Path(tmp), index("T.f", "T.g", "T.h"))
        self.assertEqual([(f["verdict"], f["covers"]) for f in found], [("breaking", ["T.f"]), ("needs-review", ["T.g"]), ("non-breaking", ["T.h"])])

    def change(self, severity, impacts=(), **more):
        return {**component("A", "/properties/x"), "id": f"vc2_{severity}", "severity": severity, "impacts": list(impacts), **more}

    def test_vimanam_severities_and_wire_impacts(self):
        data = {"entries": [entry("A@response/properties/x")], "ids": {f"vc2_{s}": {"covers": ["A@response/properties/x"]} for s in ("breaking", "review", "non_breaking")}}
        ix = match.Index(data["entries"])
        verdict = lambda c, impact=None: bench.vimanam_findings(ix, data, [c], impact)[0]["verdict"]
        self.assertEqual([verdict(self.change(s)) for s in ("breaking", "review", "non_breaking")], ["breaking", "needs-review", "non-breaking"])
        self.assertEqual(verdict(self.change("breaking", ["source", "wire"]), "wire"), "breaking")
        self.assertEqual(verdict(self.change("breaking", ["source"]), "wire"), "non-breaking")
        self.assertEqual(verdict(self.change("review"), "wire"), "needs-review")

    def test_buf_only_reports_breaks(self):
        pair = {"id": "p", "format": "protobuf", "old": {"files": [{"path": "a.proto"}]}, "new": {"files": [{"path": "a.proto"}]}}
        text = json.dumps({"path": "a.proto", "type": "FIELD_SAME_NAME", "message": 'Field "1" on message "M" changed name from "a" to "b".'})
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(bench, "capped", return_value=text):
            for side in ("old", "new"):
                (Path(tmp) / "p" / side).mkdir(parents=True)
                (Path(tmp) / "p" / side / "a.proto").write_text('syntax = "proto3";\npackage p;\nmessage M { string a = 1; map<string, string> t = 2; }')
            found = bench.buf_findings(pair, Path(tmp), index("p.M#1/name"), "FILE")
        self.assertEqual([(f["verdict"], f["covers"]) for f in found], [("breaking", ["p.M#1/name"])])

    def test_what_the_documents_alone_and_the_wire_say(self):
        moved = entry("a", "breaking", face_value="non-breaking")
        self.assertEqual((bench.truth(moved, "labels"), bench.truth(moved, "documents_only"), bench.truth(entry("b"), "documents_only")), ("breaking", "non-breaking", "breaking"))
        wire = lambda label, *impacts: bench.truth(entry("a", label, impacts=list(impacts)), "wire")
        self.assertEqual([wire("breaking", "wire", "source"), wire("breaking", "source"), wire("breaking"), wire("non-breaking"), wire("needs-review")],
                         ["breaking", "non-breaking", "non-breaking", "non-breaking", "needs-review"])


def table(pair="p", rows=(), fails=False, fmt="openapi", spec="3.0", published=False, records=(), renamed=False, **tools):
    """One pair as `collect` returns it. `rows` holds (coordinate, label, Vimanam's verdict)."""
    return {"pair": pair, "format": fmt, "spec": spec, "kind": "feature", "verdicts_published_before": published, "package_renamed": renamed,
            "build_should_fail": any(r[1] == "breaking" for r in rows), "build_fails": {"vimanam": fails, **tools},
            "changes": [{"coordinate": c, "op": "removed", "label": label, **(more[0] if more else {}), "verdicts": {"vimanam": v} if v else {}} for c, label, v, *more in rows],
            "_wire_records": [], "_wrong_ids": False,
            "_records": [{"covers": [], "label": "non-breaking", "verdict": "non-breaking", "rule": "r", "by": "D1", "what": "w", "restates": True, **f} for f in records]}


B, N, R = "breaking", "non-breaking", "needs-review"


class Metrics(unittest.TestCase):
    def test_groups_and_build_decisions(self):
        tables = [table("a", [("GET /a", B, B)], fails=True, published=True), table("b", [("GET /b", N, B)], fails=True, spec="2.0"),
                  table("c", [("GET /c", B, R)], fails=False, spec="3.1"), table("d", [("GET /d", R, R)], fails=False, spec="3.1"),
                  table("e", [("GET /e", B, None), ("GET /f", N, B)], fails=True, spec="3.1")]
        tools = bench.metrics(tables)["tools"]["vimanam"]
        counts = {k: (v["true_positives"], v["false_positives"], v["recall"]["of"], v["gate"]["right"]["hits"], v["gate"]["pairs"]) for k, v in tools.items()}
        self.assertEqual(counts["openapi"], (1, 2, 3, 3, 5))
        self.assertEqual(counts["openapi_3"], (1, 1, 3, 3, 4))
        self.assertEqual(counts["swagger_2"], (0, 1, 0, 0, 1))
        self.assertEqual(counts["openapi_verdicts_published_before"], (1, 0, 1, 1, 1))
        self.assertEqual(counts["openapi_verdicts_new"], (0, 2, 2, 2, 4))
        self.assertEqual(counts["all"], counts["openapi"])
        self.assertEqual(bench.metrics([table("a", [("p.M", "out-of-scope", None)], True, "protobuf", "proto3", vimanam_wire=True)])["tools"]["vimanam_wire"]["protobuf"]["labels"], {B: 0, R: 0, N: 0})
        g = tools["openapi"]["gate"]
        self.assertEqual((g["failed_rightly"], g["failed_rightly_naming_a_real_break"], g["failed_wrongly"], g["passed_rightly"], g["passed_wrongly"]), (2, 1, 1, 1, 1))

    def test_a_reading_changes_the_labels_and_the_build_decision(self):
        t = bench.metrics([table("a", [("GET /a", B, N, {"face_value": N})], fails=False)])["tools"]
        self.assertEqual((t["vimanam"]["openapi"]["gate"]["passed_wrongly"], t["vimanam_documents_only"]["openapi"]["gate"]["passed_rightly"]), (1, 1))

    def test_groups_that_leave_something_out(self):
        proto = [table("a", [("file:a#package", B, B)], True, "protobuf", "proto3", renamed=True), table("b", [("p.M#1", B, None)], False, "protobuf", "proto3")]
        t = bench.metrics(proto)["tools"]["vimanam"]
        self.assertEqual((t["protobuf"]["recall"]["of"], t["protobuf_same_package"]["recall"]["of"]), (2, 1))
        t = bench.metrics([table("a", [("T.a#type", B, B, {"tags": ["scalar-name"]}), ("T.b", B, B), ("T.c", "out-of-scope", None)], True, "graphql", "sdl")])["tools"]["vimanam"]
        self.assertEqual((t["graphql"]["recall"]["of"], t["graphql_without_scalar_names"]["recall"]["of"]), (2, 1))

    def test_what_is_sent_to_review(self):
        s = match.score([(B, R), (N, R), (N, R), (R, R), (B, B)])["sent_to_review"]
        self.assertEqual((s["labels"], s["real_breaks"]["hits"], s["real_breaks"]["of"]), ({B: 1, R: 1, N: 2}, 1, 4))

    def test_figures_by_kind_of_edit(self):
        rows = [("A@response/properties/x", B, B), ("A@response/properties/y", B, R), ("A@request/properties/x", N, B), ("GET /a", N, N)]
        kinds = bench.metrics([table("a", rows, True)])["vimanam_by_kind_of_edit"]["openapi"]
        self.assertEqual(set(kinds), {"response property removed", "request property removed"})
        self.assertEqual((kinds["response property removed"]["recall"]["hits"], kinds["response property removed"]["recall"]["of"]), (1, 2))
        self.assertEqual(kinds["request property removed"]["precision"]["hits"], 0)

    def test_names_of_kinds_of_edit(self):
        for fmt, coordinate, op, want in (
                ("openapi", "GET /a", "removed", "operation removed"), ("openapi", "GET /a#security", "changed", "operation security changed"),
                ("openapi", "GET /a ?query:q", "added", "parameter added"), ("openapi", "GET /a ?query:q/required", "changed", "parameter required changed"),
                ("openapi", "GET /a >body", "removed", "request body removed"), ("openapi", "GET /a >body[a/b]", "removed", "request media type removed"),
                ("openapi", "GET /a >body[a/b]#encoding:f", "added", "request encoding added"), ("openapi", "GET /a <200", "removed", "response status removed"),
                ("openapi", "GET /a <200[a/b]/properties/x", "removed", "response property removed"), ("openapi", "GET /a <200{x-a}", "removed", "response header removed"),
                ("openapi", "webhook POST a >body/properties/x", "removed", "response property removed"), ("openapi", "A@request/properties/enum", "removed", "request property removed"),
                ("openapi", "A@request/properties/x/enum/v", "removed", "request enum value removed"), ("openapi", "A@response/properties/x/anyOf/0~2", "added", "response union member added"),
                ("openapi", "A@response/required/x", "removed", "response required property removed"), ("openapi", "A@response/properties/x/$ref", "retargeted", "response reference retargeted"),
                ("openapi", "GET /a ~done POST {$request.body#/url}", "removed", "callback removed"), ("openapi", "#basePath", "changed", "document basePath changed"),
                ("graphql", "T", "removed", "type removed"), ("graphql", "T.f", "removed", "field removed"), ("graphql", "T.f(a:)#type", "changed", "argument type changed"),
                ("graphql", "E.A_B", "removed", "enum value removed"), ("graphql", "U|M", "added", "union member added"), ("graphql", "T&I", "removed", "interface removed"),
                ("graphql", "@d", "removed", "directive removed"), ("protobuf", "p.M#1/type", "changed", "field type changed"), ("protobuf", "p.M#1", "removed", "field removed"),
                ("protobuf", "p.S/M", "removed", "method removed"), ("protobuf", "p.E.A_B", "removed", "enum value removed"), ("protobuf", "p.Msg", "removed", "definition removed"),
                ("protobuf", "file:a.proto#package", "changed", "file package changed")):
            self.assertEqual(match.edit_kind(fmt, coordinate, op), want, coordinate)

    def test_records(self):
        rows = [("a", B, B), ("b", B, R)]
        records = [{"covers": ["a"], "label": B, "verdict": B, "rule": "x", "by": "changes", "restates": False}, {"label": N, "verdict": B, "rule": "x", "by": "D1"}, {"label": N, "verdict": B, "rule": "x", "by": "D1"},
                   {"label": R, "verdict": B, "rule": "y", "by": "hand"}, {"covers": ["b"], "label": B, "verdict": R, "rule": "z", "by": "changes", "restates": False}]
        out = bench.record_metrics([table("p", rows, True, records=records)])
        r = out["vimanam_records"]["openapi"]
        self.assertEqual((r["all"]["records"], r["all"]["called_breaking"], r["all"]["precision"]["hits"], r["all"]["precision"]["of"], r["all"]["precision_strict"]["of"]), (5, 4, 1, 3, 4))
        self.assertEqual((r["without_restatements"]["records"], r["without_restatements"]["precision"]["percent"]), (2, 100.0))
        rules = out["vimanam_rules"]["openapi"]
        self.assertEqual((rules["x"]["precision"]["hits"], rules["x"]["precision"]["of"], rules["z"]["records_about_missed_breaks"]), (1, 3, 1))
        self.assertEqual(out["vimanam_records_about_no_labelled_change"]["openapi"],
                         {"labelled by hand": {"needs-review, reported as breaking": 1}, "D1": {"non-breaking, reported as breaking": 2}})

    def test_score_keeps_needs_review_apart(self):
        rows = [("breaking", "breaking")] * 3 + [("breaking", "needs-review"), ("breaking", None), ("non-breaking", "breaking"), ("needs-review", "breaking"), ("needs-review", None)]
        s = match.score(rows)
        self.assertEqual((s["precision"]["hits"], s["precision"]["of"]), (3, 4))
        self.assertEqual((s["precision_strict"]["hits"], s["precision_strict"]["of"]), (3, 5))
        self.assertEqual((s["recall"]["hits"], s["recall"]["of"]), (3, 5))
        self.assertEqual((s["surfaced"]["hits"], s["surfaced"]["of"]), (4, 5))
        self.assertEqual((s["missed_silently"], s["missed_but_sent_to_review"], s["needs_review_called_breaking"]), (1, 1, 1))

    def test_no_cases_give_no_percentage(self):
        s = match.score([("non-breaking", None)])
        self.assertIsNone(s["precision"]["percent"])
        self.assertIsNone(s["recall"]["interval_95"])
        self.assertEqual(match.average([None, 50.0, 100.0]), {"percent": 75.0, "pairs": 2})

    def test_wilson_interval(self):
        self.assertEqual(match.wilson(8, 8), [67.6, 100.0])
        self.assertEqual(match.wilson(5, 10), [23.7, 76.3])

    def test_gate_counts_the_build_decision(self):
        g = match.gate([{"should": a, "did": b, "named": False} for a in (True, False) for b in (True, False)] + [{"should": True, "did": True, "named": True}])
        self.assertEqual([g[k] for k in ("failed_rightly", "passed_wrongly", "failed_wrongly", "passed_rightly")], [2, 1, 1, 1])
        self.assertEqual((g["failed_rightly_naming_a_real_break"], g["right"]["hits"]), (1, 3))

    def test_one_verdict_per_change_is_the_strictest(self):
        findings = [{"covers": ["a"], "verdict": "non-breaking"}, {"covers": ["a", "b"], "verdict": "needs-review"}, {"covers": ["a"], "verdict": "breaking"}]
        self.assertEqual(bench.verdicts(findings), {"a": "breaking", "b": "needs-review"})


class Harness(unittest.TestCase):
    pair = {"id": "p"}

    def load(self, entries, ids=None):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "labels").mkdir()
            (Path(tmp) / "labels" / "rules.json").write_text(json.dumps({"rules": {"R1": {"label": "non-breaking", "text": ""}}}))
            (Path(tmp) / "labels" / "p.json").write_text(json.dumps({"entries": entries, "ids": ids or {}}))
            with mock.patch.object(bench, "DATA", Path(tmp)):
                return bench.load_labels(self.pair)

    def test_bad_labels_are_refused(self):
        for entries, ids in (([entry("a", "maybe")], None), ([entry("a"), entry("a")], None),
                             ([{"coordinate": "a", "label": "breaking", "rule": "R1"}], None), ([{"coordinate": "a", "label": "breaking"}], None),
                             ([entry("a")], {"vc2_1": {"covers": ["b"]}}), ([entry("a")], {"vc2_1": {"covers": []}})):
            with self.assertRaises(SystemExit):
                self.load(entries, ids)
        self.load([entry("a")], {"vc2_1": {"covers": ["a"]}})

    def test_every_problem_of_every_pair_is_listed(self):
        pairs = [{"id": i, "format": "openapi", "spec": "3.0", "kind": "feature", "verdicts_published_before": False} for i in ("p", "q", "r")]
        change = {**component("A", "/properties/x"), "severity": "breaking"}

        def labels(pair, ids_too=True):
            if pair["id"] == "q":
                raise bench.Problem("q has no labels file")
            return {"entries": [entry("a"), entry("b")], "ids": {"vc2_1": {"covers": ["a"]}}}
        with mock.patch.object(bench, "load_labels", labels), mock.patch.object(bench, "structural", return_value=[{"coordinate": "a"}, {"coordinate": "c"}]), \
                mock.patch.object(bench, "vimanam_changes", return_value=[change]):
            tables, problems, _ = bench.collect(pairs, Path("/x"), "v", baselines=False)
        self.assertEqual([t["pair"] for t in tables], ["p", "r"])
        self.assertEqual([p.split(":")[0].split(" ")[0] for p in problems], ["p", "p", "q", "r", "r"])
        self.assertRegex(problems[0], "1 unlabelled changes.*1 orphaned")
        self.assertRegex(problems[1], "1 change IDs without a label.*1 labelled IDs")
        # An unlabelled record that is breaking fails the build all the same.
        self.assertTrue(tables[0]["build_fails"]["vimanam"])

    def test_a_new_change_and_a_gone_one_are_problems_on_their_own(self):
        rows = lambda *names: [{"coordinate": n} for n in names]
        changes = lambda *ids: [{**component("A", "/properties/x"), "id": i} for i in ids]
        data = {"entries": [entry("a"), entry("b")], "ids": {"vc2_1": {}, "vc2_2": {}}}
        for problems, want in ((bench.check_coordinates(self.pair, data, rows("a", "b")), None),
                               (bench.check_coordinates(self.pair, data, rows("a", "b", "c")), r"1 unlabelled changes \['c'\], 0 orphaned"),
                               (bench.check_coordinates(self.pair, data, rows("a")), r"0 unlabelled.*1 orphaned labels \['b'\]"),
                               (bench.check_ids(self.pair, data, changes("vc2_1", "vc2_2")), None),
                               (bench.check_ids(self.pair, data, changes("vc2_1", "vc2_2", "vc2_3")), "1 change IDs without a label.*0 labelled IDs"),
                               (bench.check_ids(self.pair, data, changes("vc2_1")), r"0 change IDs without a label.*1 labelled IDs that are no longer reported \['vc2_2'\]")):
            self.assertEqual(len(problems), 1 if want else 0, want)
            self.assertRegex("".join(problems), want or "^$")

    def test_a_tool_that_goes_over_a_cap_is_killed(self):
        code = "import sys, time; sys.stdout.write('x' * 100); sys.stdout.flush(); time.sleep(20)"
        popen = bench.subprocess.Popen
        for cap, value, why in (("TIME_LIMIT", 0, "time limit"), ("MEMORY_CAP", 0, "memory cap"), ("OUTPUT_CAP", 10, "output cap")):
            started = []  # the tool, then `ps` for each look at its memory
            with mock.patch.object(bench, cap, value), mock.patch.object(bench.subprocess, "Popen", side_effect=lambda *a, **k: started.append(popen(*a, **k)) or started[-1]):
                with self.assertRaisesRegex(SystemExit, why):
                    bench.capped([sys.executable, "-I", "-c", code], (0,))
            self.assertEqual(started[0].returncode, -signal.SIGKILL, why)

    def test_the_wire_build_decision_needs_a_wire_impact(self):
        pair = {"id": "p", "format": "protobuf", "spec": "proto3", "kind": "feature", "verdicts_published_before": False}
        for impacts, want in ((["source"], False), (["source", "wire"], True)):
            change = {"id": "vc2_1", "kind": "field_removed", "native_kind": "k", "severity": "breaking", "impacts": impacts, "native": {"format": "protobuf", "full_name": "p.M.a", "number": 1}}
            with mock.patch.object(bench, "load_labels", return_value={"entries": [entry("p.M#1")], "ids": {"vc2_1": {"covers": ["p.M#1"]}}}), \
                    mock.patch.object(bench, "structural", return_value=[{"coordinate": "p.M#1"}]), mock.patch.object(bench, "renamed_package", return_value=None), \
                    mock.patch.object(bench, "vimanam_changes", return_value=[change]):
                (found,), problems, _ = bench.collect([pair], Path("/x"), "v", baselines=False)
            self.assertEqual((found["build_fails"], problems), ({"vimanam": True, "vimanam_wire": want}, []))

    def test_a_record_labelled_by_hand_is_counted(self):
        change = {**component("A", "/properties/x"), "id": "vc2_1", "severity": "breaking"}
        with self.assertRaisesRegex(SystemExit, "no reason"):
            self.load([entry("a")], {"vc2_1": {"covers": [], "label": N}})
        for bound in ({"label": N, "reason": "made up"}, {"covers": [], "label": N, "reason": "made up"}):  # `covers` may be left out
            data = self.load([entry("a")], {"vc2_1": bound})
            found = bench.vimanam_findings(match.Index(data["entries"]), data, [change])
            self.assertEqual([(f["covers"], f["label"], f["verdict"], f["by"]) for f in found], [([], N, B, "hand")])
            t = table("p", [("a", B, None)], True)
            t["_records"] = found
            self.assertEqual(bench.record_metrics([t])["vimanam_records_about_no_labelled_change"]["openapi"]["labelled by hand"], {"non-breaking, reported as breaking": 1})
            self.assertEqual(list(bench.expectations([t])["p"]["records_about_no_labelled_change"].values()), [[N, B]])

    def test_bind_keeps_what_was_labelled_by_hand_and_lists_the_rest(self):
        pair = {"id": "p", "format": "openapi"}
        changes = [{**component(n, "/properties/x"), "id": f"vc2_{n}"} for n in ("A", "B", "C")]
        hand = {"covers": [], "label": N, "reason": "made up"}
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(bench, "DATA", Path(tmp)), mock.patch.object(bench, "vimanam_changes", return_value=changes):
            (Path(tmp) / "labels").mkdir()
            (Path(tmp) / "labels" / "rules.json").write_text('{"rules": {}}')
            path = Path(tmp) / "labels" / "p.json"
            path.write_text(json.dumps({"entries": [entry("A@response/properties/x")], "ids": {"vc2_B": hand, "vc2_old": {"covers": ["not there"]}}}))
            with contextlib.redirect_stdout(io.StringIO()) as out:
                self.assertEqual(bench.bind([pair], Path("/x"), "v"), 1)
            self.assertEqual(json.loads(path.read_text())["ids"], {"vc2_A": {"covers": ["A@response/properties/x"]}, "vc2_B": hand})
        self.assertIn("p vc2_C", out.getvalue())
        self.assertIn("1 change IDs need a label", out.getvalue())

    def test_bind_keeps_a_record_tied_by_hand_while_its_changes_are_labelled(self):
        pair, change = {"id": "p", "format": "openapi"}, {**component("Other", "/properties/x"), "id": "vc2_1"}
        tied = {"covers": ["A@response/properties/x"], "reason": "made up"}
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(bench, "DATA", Path(tmp)), mock.patch.object(bench, "vimanam_changes", return_value=[change]):
            (Path(tmp) / "labels").mkdir()
            (Path(tmp) / "labels" / "rules.json").write_text('{"rules": {}}')
            path = Path(tmp) / "labels" / "p.json"
            for coordinate, want in (("A@response/properties/x", {"vc2_1": tied}), ("A@response/properties/y", {})):
                path.write_text(json.dumps({"entries": [entry(coordinate)], "ids": {"vc2_1": tied}}))
                with contextlib.redirect_stdout(io.StringIO()):
                    self.assertEqual([bench.bind([pair], Path("/x"), "v") for _ in range(2)], [0 if want else 1] * 2)
                self.assertEqual(json.loads(path.read_text())["ids"], want)

    def test_an_entry_that_the_matcher_made_earlier_is_not_kept(self):
        ix, change = index("A@response/properties/x"), {**component("Other", "/properties/x"), "id": "vc2_1"}
        for kept in ({"covers": ["A@response/properties/x"]}, {"covers": [], "label": N, "derived": "D1"}):
            self.assertEqual(bench.placed(ix, "openapi", change, NONE, {"vc2_1": kept}), (None, False))
            by_hand = {"covers": kept["covers"], "reason": "made up", **({"label": N} if "label" in kept else {})}
            self.assertEqual(bench.placed(ix, "openapi", change, NONE, {"vc2_1": by_hand}), (by_hand, True))

    def test_a_changed_input_is_refused(self):
        pair = {"id": "p", "repo": "r/r", "old": {"commit": "0" * 40, "files": [{"path": "a.json", "sha256": "0" * 64}]}, "new": {"commit": "0" * 40, "files": []}}
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(bench, "download", return_value=b"{}"):
            with self.assertRaisesRegex(SystemExit, "SHA-256"):
                bench.fetch([pair], Path(tmp))

    def test_a_truncated_file_is_downloaded_again_once(self):
        good = b"whole"
        pair = {"id": "p", "repo": "r/r", "old": {"commit": "0" * 40, "files": [{"path": "a.json", "sha256": hashlib.sha256(good).hexdigest()}]}, "new": {"commit": "0" * 40, "files": []}}
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(bench, "download", return_value=good) as download:
            dest = Path(tmp) / "p" / "old" / "a.json"
            dest.parent.mkdir(parents=True)
            dest.write_bytes(b"who")
            bench.fetch([pair], Path(tmp))
            bench.fetch([pair], Path(tmp))
            self.assertEqual((dest.read_bytes(), download.call_count), (good, 1))

    def test_yaml_without_yq_is_an_error(self):
        with mock.patch.object(bench.shutil, "which", return_value=None), self.assertRaisesRegex(SystemExit, "yq"):
            bench.document(Path("a.yaml"))

    def test_compact_json_is_the_same_json(self):
        value = {"a": [1, {"b": "x" * 250, "c": []}], "d": {}, "e": {"f": [["g", None], ["h", True]]}}
        with tempfile.TemporaryDirectory() as tmp:
            bench.write_compact(Path(tmp) / "a.json", value)
            self.assertEqual(json.loads((Path(tmp) / "a.json").read_text()), value)

    def test_the_committed_labels_and_corpus_agree(self):
        pairs = bench.corpus()
        self.assertEqual({p["id"] for p in pairs}, {f.stem for f in (bench.DATA / "labels").glob("*.json")} - {"rules"})
        for pair in pairs:
            data = bench.load_labels(pair)
            self.assertIn("no human review", data["labelled_by"])
            for side in ("old", "new"):
                self.assertRegex(pair[side]["commit"], r"^[0-9a-f]{40}$")
                for f in pair[side]["files"]:
                    self.assertRegex(f["sha256"], r"^[0-9a-f]{64}$")

    def test_both_pairs_of_every_s3_project_are_in_or_excluded(self):
        data = bench.load_json(bench.DATA / "corpus.json")
        known = {p["id"]: p for p in [*data["pairs"], *data["excluded"]]}
        self.assertEqual(set(data["s3_projects"]), {p["repo"] for p in known.values() if "S3" in p["rule"]})
        for repo, kinds in data["s3_projects"].items():
            self.assertEqual(set(kinds), {"feature", "maintenance"}, repo)
            for i in kinds.values():
                self.assertEqual(known[i]["repo"], repo)
                self.assertTrue("files" in known[i].get("old", ()) or known[i]["reason"] in data["exclusion_reasons"] and known[i]["why"], i)

    def test_the_expected_verdicts_match_the_labels(self):
        expected = bench.load_json(bench.EXPECTED)["pairs"]
        pairs = bench.corpus()
        self.assertEqual(list(expected), [p["id"] for p in pairs])
        for pair in pairs:
            want = {e["coordinate"]: e["label"] for e in bench.load_labels(pair)["entries"]}
            self.assertEqual({c: label for c, (label, _) in expected[pair["id"]]["changes"].items()}, want, "run `update-expected`")


class Published(unittest.TestCase):
    """The published results of a release change when a label was wrong, and never because Vimanam changed later."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.data = Path(tmp.name)
        shutil.copytree(HERE / "labelled-accuracy", self.data, dirs_exist_ok=True)  # not `bench.DATA`, which an earlier call has patched
        for name, value in (("DATA", self.data), ("EXPECTED", self.data / "expected.json")):
            patch = mock.patch.object(bench, name, value)
            patch.start()
            self.addCleanup(patch.stop)
        self.results = bench.load_json(bench.published()[-1])

    def edit(self, name, change):
        value = bench.load_json(self.data / name)
        change(value)
        bench.write_json(self.data / name, value)
        return bench.check_results(self.results) + bench.check_labels_of_results(self.results)

    FIRST = "labels/immich-1.116.2-1.117.0.json"

    def test_every_published_file_agrees_with_itself_and_the_newest_with_the_labels(self):
        for path in bench.published():
            self.assertEqual(bench.check_results(bench.load_json(path)), [], path.name)
        self.assertEqual(bench.check_labels_of_results(self.results), [])

    def test_the_newest_release_is_last(self):
        with tempfile.TemporaryDirectory() as tmp:
            for name, version in (("v210", "2.10.0"), ("v29", "2.9.0"), ("v30", "3.0.0")):
                (Path(tmp) / f"benchmark-labelled-accuracy-{name}-results.json").write_text(json.dumps({"vimanam": f"vimanam {version}"}))
            self.assertEqual([p.name.split("-")[3] for p in bench.published(Path(tmp))], ["v29", "v210", "v30"])

    def test_figures_that_dont_follow_are_found(self):
        for spoil, want in ((lambda r: r["pairs"][0]["changes"][0]["verdicts"].update(vimanam="needs-review"), "tools"),
                            (lambda r: r["pairs"][0].update(build_should_fail=False), "build_should_fail"),
                            (lambda r: r["label_counts"]["openapi"].update(breaking=0), "label_counts"),
                            (lambda r: r["vimanam_records"]["openapi"]["all"].update(precision=match.ratio(1, 2)), "vimanam_records"),
                            (lambda r: r["pairs"].pop(), "tools")):
            changed = copy.deepcopy(self.results)
            spoil(changed)
            self.assertIn(want, " ".join(bench.check_results(changed)))

    def test_a_new_kind_of_record_changes_nothing(self):
        self.assertEqual(self.edit(self.FIRST, lambda d: d["ids"].update({"vc2_new": {"covers": [], "label": N, "reason": "made up"}})), [])

    def test_a_record_that_is_gone_changes_nothing(self):
        self.assertEqual(self.edit(self.FIRST, lambda d: d["ids"].pop(next(iter(d["ids"])))), [])
        self.assertEqual(self.edit(self.FIRST, lambda d: d["ids"].clear()), [])

    def test_a_changed_verdict_changes_nothing(self):
        def spoil(expected):
            for pair in expected["pairs"].values():
                pair["build"] = "passes"
                for row in pair["changes"].values():
                    row[1] = "not reported"
        self.assertEqual(self.edit("expected.json", spoil), [])

    def test_a_corrected_label_does(self):
        for change in (lambda e: e.update(label=N, reason="made up"), lambda e: e.update(face_value=N), lambda e: e.update(coordinate="GET /other"),
                       lambda e: e.update(tags=["made-up"]), lambda e: e.update(impacts=["wire"])):
            self.setUp()
            (problem,) = self.edit(self.FIRST, lambda d: change(next(e for e in d["entries"] if e["label"] == B and "rule" not in e and "face_value" not in e)))
            self.assertIn("a label was corrected", problem)

    def test_how_a_label_was_made_is_a_note_not_a_score(self):
        self.assertEqual(self.edit(self.FIRST, lambda d: d["entries"][0].update(checked=True, note="looked at again")), [])

    def test_a_pair_that_came_later_says_since_when(self):
        def add(since):
            def change(corpus):
                corpus["pairs"].append({**corpus["pairs"][0], "id": "later", **since})
            return change
        self.assertIn("'later'", "".join(self.edit("corpus.json", add({}))))
        self.setUp()
        self.assertEqual(self.edit("corpus.json", add({"since": "99.0.0"})), [])
        for version, counts in (("98.9.9", False), ("99.0.0", True), ("99.0.1", True)):  # the release that `since` names counts
            self.assertEqual("later" in [p["id"] for p in bench.corpus_of(f"vimanam {version}", bench.corpus())], counts, version)
        self.setUp()
        self.assertEqual(len(self.edit("corpus.json", lambda c: c["pairs"].pop(0))), 1)


class ScoreAgain(unittest.TestCase):
    """`run` can score a release again after the change IDs in the labels files moved on."""
    pair = {"id": "p", "format": "openapi", "spec": "3.0", "kind": "feature", "verdicts_published_before": False}
    change = {**component("A", "/properties/x"), "id": "vc2_then", "severity": "breaking"}
    at = "A@response/properties/x"

    def collect(self, entries, ids=None, change=None, oasdiff=(), **more):
        baseline = mock.Mock(return_value=[{"covers": [self.at], "verdict": v, "rule": "r", "what": "w"} for v in oasdiff], side_effect=None if oasdiff else AssertionError("ran a tool"))
        with mock.patch.object(bench, "load_labels", return_value={"entries": entries, "ids": ids or {"vc2_now": {"covers": [self.at]}}}), \
                mock.patch.object(bench, "structural", return_value=[{"coordinate": e["coordinate"]} for e in entries]), \
                mock.patch.object(bench, "vimanam_changes", return_value=[change or self.change]), mock.patch.object(bench, "oasdiff_findings", baseline):
            return bench.collect([self.pair], Path("/x"), "v", **more)

    def test_the_gate_needs_the_ids_and_run_does_not(self):
        self.assertEqual(len(self.collect([entry(self.at)], baselines=False)[1]), 1)
        (found,), problems, _ = self.collect([entry(self.at)], baselines=True, oasdiff=[B])
        self.assertEqual((problems, found["changes"][0]["verdicts"], "bound_by_hand" in found), ([], {"oasdiff": B, "vimanam": B}, False))

    def test_a_record_labelled_by_hand_comes_from_the_earlier_results(self):
        change, hand = {**component("Other", "/properties/x"), "id": "vc2_then", "severity": "breaking"}, {"covers": [], "label": N, "reason": "made up"}
        self.assertEqual(len(self.collect([entry(self.at)], change=change, baselines=True, oasdiff=[B])[1]), 1)
        (found,), problems, _ = self.collect([entry(self.at)], {"vc2_then": hand}, change, baselines=True, oasdiff=[B])
        self.assertEqual((problems, found["bound_by_hand"]), ([], {"vc2_then": hand}))
        again, problems, _ = self.collect([entry(self.at)], change=change, baselines=True, oasdiff=[B], earlier={"pairs": [found]})
        self.assertEqual((problems, again), ([], [found]))

    def test_keep_baselines_runs_no_other_tool(self):
        (was,), _, _ = self.collect([entry(self.at)], baselines=True, oasdiff=[B])
        earlier = {"pairs": [was], "baselines": {"oasdiff": "1.0"}}
        (now,), problems, _ = self.collect([entry(self.at, N)], baselines=True, earlier=earlier, keep=True)
        self.assertEqual((problems, now["changes"][0]["label"], now["changes"][0]["verdicts"], now["build_fails"]), ([], N, {"oasdiff": B, "vimanam": B}, {"oasdiff": True, "vimanam": True}))
        _, problems, _ = self.collect([entry(self.at), entry("GET /new")], baselines=True, earlier=earlier, keep=True)
        self.assertRegex(problems[0], "came or went.*oasdiff.*1.0")

    def test_a_release_has_a_file_of_its_own(self):
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(bench, "fetch"), mock.patch.object(bench, "evaluate", side_effect=AssertionError("ran")), \
                mock.patch.object(bench.subprocess, "run", return_value=mock.Mock(stdout="vimanam 2.10.0\n")):
            path = Path(tmp) / "r.json"
            with self.assertRaisesRegex(SystemExit, "already has results"):
                bench.main(["run", "--output", str(path), "--keep-baselines"])
            path.write_text('{"vimanam": "vimanam 2.9.0"}')
            with self.assertRaisesRegex(SystemExit, "file of its own"):
                bench.main(["run", "--output", str(path)])

    def main(self, path, *args, pairs=None, tools="1.0", finds=()):
        """`run` with a made-up corpus and other tools. Returns the pairs that were scored."""
        collect = mock.Mock(return_value=([table("p", [("a", B, B)], True)], [], [{"tool": "oasdiff", "rule": r, "verdict": B} for r in finds]))
        with mock.patch.object(bench, "fetch"), mock.patch.object(bench, "corpus", return_value=pairs or [self.pair]), mock.patch.object(bench, "collect", collect), \
                mock.patch.object(bench, "tool_versions", return_value={"oasdiff": tools}), mock.patch.object(bench.subprocess, "run", return_value=mock.Mock(stdout="vimanam 2.9.0\n")), \
                contextlib.redirect_stdout(io.StringIO()):
            bench.main(["run", "--output", str(path), *args])
        return [p["id"] for p in collect.call_args.args[0]]

    def test_run_leaves_out_a_pair_that_came_later(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertEqual(self.main(Path(tmp) / "r.json", pairs=[self.pair, {**self.pair, "id": "q", "since": "2.10.0"}]), ["p"])

    def test_keep_baselines_carries_over_versions_and_findings_and_refuses_other_inputs(self):
        with tempfile.TemporaryDirectory() as tmp:
            path, data, script = Path(tmp) / "r.json", Path(tmp) / "data", Path(tmp) / "script.py"
            data.mkdir()
            for f in (script, data / "match.py", data / "compare.py"):
                f.write_text("1")
            with mock.patch.object(bench, "DATA", data), mock.patch.object(bench, "__file__", str(script)):
                self.main(path, finds=["r", "r"])
                was = bench.load_json(path)
                self.assertEqual((was["baselines"], [f["count"] for f in was["findings_about_no_labelled_change"]]), ({"oasdiff": "1.0"}, [2]))
                self.main(path, "--keep-baselines", tools="2.0")
                self.assertEqual(bench.load_json(path), was)
                # A later pair doesn't count yet, so it doesn't matter.
                self.main(path, "--keep-baselines", pairs=[self.pair, {**self.pair, "id": "q", "since": "2.10.0"}])
                for pairs in ([self.pair, {**self.pair, "id": "q"}], [{**self.pair, "repo": "r/r"}]):
                    with self.assertRaisesRegex(SystemExit, "another version of: pairs.*1.0"):
                        self.main(path, "--keep-baselines", pairs=pairs)
                for f in (script, data / "match.py", data / "compare.py"):
                    f.write_text("2")
                    with self.assertRaisesRegex(SystemExit, f"only for corrected labels.*another version of: {f.name}\\."):
                        self.main(path, "--keep-baselines")
                    f.write_text("1")
                path.write_text(json.dumps({k: v for k, v in was.items() if k != "made_from"}))
                with self.assertRaisesRegex(SystemExit, "script.py, match.py, compare.py, pairs"):
                    self.main(path, "--keep-baselines")


class Gate(unittest.TestCase):
    ROWS = [("real", B, B), ("harmless", N, N), ("open", R, R), ("missed", B, R)]

    def setUp(self):
        self.was = bench.expectations([table("p", self.ROWS, True)])

    def compare(self, rows, fails=True, **more):
        return [(d["judged"], d["what"], d["lost"]) for d in bench.differences(self.was, bench.expectations([table("p", rows, fails, **more)]))]

    def changed(self, name, verdict=None, label=None):
        return [(c, label or x if c == name else x, verdict if c == name and verdict != "same" else v) for c, x, v in self.ROWS]

    def test_no_difference(self):
        self.assertEqual(self.compare(self.ROWS), [])

    def test_every_changed_verdict_is_named_and_judged(self):
        worse, better, call = "worse", "better", "judgement call"
        for name, verdict, judged, lost in (("real", R, worse, True), ("real", N, worse, True), ("real", None, worse, True), ("harmless", B, worse, False), ("harmless", R, worse, False),
                                            ("harmless", None, call, False), ("open", B, call, False), ("open", N, call, False), ("missed", B, better, False), ("missed", N, worse, False)):
            self.assertEqual(self.compare(self.changed(name, verdict)), [(judged, name, lost)], (name, verdict))
        self.assertEqual(bench.judge(N, B, N)[0], better)
        self.assertEqual(bench.judge(N, R, "not reported")[0], better)
        self.assertEqual(bench.judge(B, N, R)[0], better)
        self.assertEqual(bench.judge(B, N, "not reported")[0], call)

    def test_new_false_alarms_are_named_one_by_one(self):
        was = bench.expectations([table("p", [("a", N, N), ("b", N, N), ("c", N, B)], True)])
        now = bench.expectations([table("p", [("a", N, B), ("b", N, B), ("c", N, N)], True)])
        self.assertEqual([(d["what"], d["judged"]) for d in bench.differences(was, now)], [("a", "worse"), ("b", "worse"), ("c", "better")])

    def test_build_decision(self):
        self.assertEqual(self.compare(self.ROWS, fails=False), [("worse", "the build decision", False)])
        was = bench.expectations([table("p", [("open", R, R)], False)])
        found = bench.differences(was, bench.expectations([table("p", [("open", R, B)], True)]))
        self.assertEqual([(d["judged"], d["what"]) for d in found], [("worse", "the build decision"), ("judgement call", "open")])
        self.assertEqual(bench.differences(bench.expectations([table("p", [("open", R, R)], True)]), was)[0]["judged"], "better")

    def test_a_changed_label_is_a_difference(self):
        self.assertEqual(self.compare(self.changed("open", "same", N)), [("judgement call", "open", False)])
        # Changing the label at the same time doesn't hide a lost break.
        self.assertEqual(self.compare(self.changed("real", N, N)), [("judgement call", "real", True)])

    def test_changes_that_come_and_go(self):
        self.assertEqual(self.compare(self.ROWS + [("extra", N, B)]), [("judgement call", "extra", False)])
        self.assertEqual(self.compare(self.ROWS[1:]), [("judgement call", "real", True)])

    def test_records_about_no_labelled_change(self):
        records = [{"what": "w", "verdict": R}, {"what": "w"}]
        self.assertEqual(self.compare(self.ROWS, records=records), [("judgement call", "w", False), ("judgement call", "w (2)", False)])
        was = bench.expectations([table("p", [], records=[{}])])
        self.assertEqual(bench.differences(was, bench.expectations([table("p", [], records=[{"verdict": B}])]))[0]["judged"], "worse")

    def wire(self, verdict=B, build=True, impacts=("wire",), record=N):
        t = table("p", [("p.M#1", B, B, {"impacts": list(impacts)}), ("p.M#2", "out-of-scope", None)], True, "protobuf", "proto3", vimanam_wire=build)
        t["changes"][0]["verdicts"]["vimanam_wire"] = verdict
        t["_wire_records"] = [{**table(records=[{}])["_records"][0], "verdict": record}]
        return bench.expectations([t])

    def test_wire_verdicts_are_held_too(self):
        found = lambda now, was=None: [(d["judged"], d["what"], d["lost"]) for d in bench.differences(was or self.wire(), now)]
        self.assertEqual(self.wire()["p"]["wire"], {"build": "fails", "changes": {"p.M#1": [B, B], "p.M#2": ["out-of-scope", "not reported"]}, "records_about_no_labelled_change": {"w": [N, N]}})
        self.assertEqual(self.wire(impacts=["source"])["p"]["wire"]["changes"]["p.M#1"], [N, B])
        self.assertEqual(found(self.wire()), [])
        self.assertEqual(found(self.wire(verdict=N)), [("worse", "[--breaking wire] p.M#1", True)])
        self.assertEqual(found(self.wire(build=False)), [("worse", "[--breaking wire] the build decision", False)])
        self.assertEqual(found(self.wire(record=B)), [("worse", "[--breaking wire] w", False)])
        without = {"p": {k: v for k, v in self.wire()["p"].items() if k != "wire"}}
        self.assertEqual([found(without), found(self.wire(), without)], [[("judgement call", "the verdicts of --breaking wire", lost)] for lost in (True, False)])

    def test_only_protobuf_has_wire_verdicts(self):
        self.assertNotIn("wire", self.was["p"])
        for i, pair in bench.load_json(bench.EXPECTED)["pairs"].items():
            self.assertEqual("wire" in pair, next(p for p in bench.corpus() if p["id"] == i)["format"] == "protobuf", i)

    def test_problems_with_ids_hide_the_differences_they_cause(self):
        now = table("p", [(c, label, None) for c, label, _ in self.ROWS], False)
        self.assertEqual(self.run_gate([now])[1].count("no longer reported as breaking"), 1)
        code, out = self.run_gate([{**now, "_wrong_ids": True}], ["p: 9 change IDs without a label"])
        self.assertEqual((code, out.count("PROBLEM"), out.count("NOTE: 1 pairs"), "4 apparent differences there are left out" in out), (1, 1, 1, True))
        self.assertEqual([line.split(":")[2] for line in out.splitlines() if line.startswith(("WORSE", "BETTER", "JUDGEMENT"))], [" the build decision"])
        # Another pair is compared as usual.
        other = [{**now, "_wrong_ids": True}, table("q", self.ROWS, True)]
        self.assertIn("q: the pair", self.run_gate(other, ["p: 9"], corpus=("p", "q"))[1])

    def test_missing_and_extra_pairs(self):
        other = bench.expectations([table("q", self.ROWS, True)])
        self.assertEqual([(d["pair"], d["lost"]) for d in bench.differences(self.was, other)], [("p", True), ("q", False)])

    def run_gate(self, tables, problems=(), only=None, corpus=("p",)):
        with contextlib.redirect_stdout(io.StringIO()) as out, mock.patch.object(bench, "corpus", return_value=[{"id": i} for i in corpus]):
            return bench.gate(tables, list(problems), self.was, only), out.getvalue()

    def test_exit_codes(self):
        self.assertEqual(self.run_gate([table("p", self.ROWS, True)])[0], 0)
        self.assertEqual(self.run_gate([table("p", self.changed("missed", B), True)])[0], 1)  # better is a difference too
        code, out = self.run_gate([], ["p: broken"])
        self.assertEqual((code, out.count("PROBLEM"), "the pair" in out), (1, 1, False))  # listed once
        self.assertEqual(self.run_gate([], corpus=())[0], 1)  # the pair left the corpus
        self.assertEqual(self.run_gate([table("q", [], False)], corpus=("p", "q"), only=["q"])[1].count("JUDGEMENT CALL"), 1)

    def update(self, tables, problems=(), **more):
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(bench, "corpus", return_value=[{"id": i} for i in "opq"]), contextlib.redirect_stdout(io.StringIO()) as out:
            path = Path(tmp) / "expected.json"
            path.write_text(json.dumps({"pairs": self.was}))
            code = bench.update_expected(tables, list(problems), path, **more)
            return code, bench.load_json(path)["pairs"], out.getvalue()

    def test_update_accepts_and_prints(self):
        better = [table("p", self.changed("missed", B), True)]
        code, written, out = self.update(better)
        self.assertEqual((code, written), (0, json.loads(json.dumps(bench.expectations(better)))))
        self.assertIn("BETTER: p: missed", out)

    def test_update_refuses_a_lost_break(self):
        for rows in (self.changed("real", R), self.changed("real", N, N), self.ROWS[1:]):
            code, written, out = self.update([table("p", rows, True)])
            self.assertEqual((code, written), (1, json.loads(json.dumps(self.was))))
            self.assertIn("--accept-lost-breaks", out)
            self.assertEqual(self.update([table("p", rows, True)], accept_lost_breaks=True)[0], 0)
        self.assertEqual(self.update([table("q", [], False)])[0], 1)  # the pair with the break is gone

    def test_update_refuses_with_problems(self):
        self.assertEqual(self.update([table("p", self.ROWS, True)], ["p: broken"], accept_lost_breaks=True)[:2], (1, json.loads(json.dumps(self.was))))

    def test_update_of_one_pair_keeps_the_others(self):
        code, written, _ = self.update([table("q", [], False)], only=["q"])
        self.assertEqual((code, list(written)), (0, ["p", "q"]))


if __name__ == "__main__":
    unittest.main()
