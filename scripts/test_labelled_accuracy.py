"""Offline tests for the labelled accuracy benchmark, on small made-up data."""

from __future__ import annotations

import importlib.util
import json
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


NONE = {"names": {}, "packages": {}}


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
        self.assertEqual(self.oasdiff("response-non-success-status-added", "added the non-success response with the status `404`"), ["GET /a <404"])

    def test_oasdiff_unknown_place_matches_nothing(self):
        self.assertEqual(self.oasdiff("response-optional-property-removed", "removed the optional property `list/items/other` from the response with the `200` status"), [])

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


class Metrics(unittest.TestCase):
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

    def test_unlabelled_and_orphaned_changes_stop_the_run(self):
        data = {"entries": [entry("a"), entry("b")], "ids": {"vc2_1": {"covers": ["a"]}}}
        with self.assertRaisesRegex(SystemExit, "1 unlabelled changes.*1 orphaned"):
            bench.check_coordinates(self.pair, data, [{"coordinate": "a"}, {"coordinate": "c"}])
        change = {"id": "vc2_2", "native_kind": "k", "native": {}}
        with self.assertRaisesRegex(SystemExit, "1 change IDs without a label.*1 labelled IDs"):
            bench.check_ids(self.pair, data, [change])

    def test_a_changed_input_is_refused(self):
        pair = {"id": "p", "repo": "r/r", "old": {"commit": "0" * 40, "files": [{"path": "a.json", "sha256": "0" * 64}]}, "new": {"commit": "0" * 40, "files": []}}
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(bench, "download", return_value=b"{}"):
            with self.assertRaisesRegex(SystemExit, "SHA-256"):
                bench.fetch([pair], Path(tmp))

    def test_gate_reports_a_lost_break_and_lower_precision(self):
        def result(verdict, hits, of):
            return {"pairs": [{"pair": "p", "breaking_changes": [{"coordinate": "a", "label": "breaking", "verdicts": {"vimanam": verdict}}]}],
                    "tools": {"vimanam": {"openapi": {"precision": match.ratio(hits, of)}}}}
        was = result("breaking", 9, 10)
        self.assertEqual(bench.check_gate(result("breaking", 9, 10), was), [])
        self.assertEqual(bench.check_gate(result("breaking", 19, 20), was), [])
        self.assertIn("no longer reported", bench.check_gate(result("needs-review", 9, 10), was)[0])
        self.assertIn("precision fell", bench.check_gate(result("breaking", 8, 10), was)[0])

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


if __name__ == "__main__":
    unittest.main()
