import argparse
import base64
import json
from pathlib import Path
import struct
import zlib


ROOT = Path(__file__).parent


def load(name):
    with (ROOT / name).open(encoding="utf-8") as file:
        return json.load(file)


def references(node):
    if isinstance(node, dict):
        for key, value in node.items():
            if key == "$ref":
                yield value
            else:
                yield from references(value)
    elif isinstance(node, list):
        for item in node:
            yield from references(item)


def pointer(schema, ref):
    assert ref.startswith("#/"), f"external schema reference: {ref}"
    result = schema
    for part in ref[2:].split("/"):
        result = result[part.replace("~1", "/").replace("~0", "~")]
    return result


def framed(record, limit):
    frame = json.dumps(record, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    assert len(frame) <= limit and b"\n" not in frame and b"\r" not in frame
    assert json.loads(frame) == record


def thumbnail(data, limit):
    png = base64.b64decode(data["bytes"], validate=True)
    assert len(png) <= limit and png.startswith(b"\x89PNG\r\n\x1a\n")
    assert struct.unpack_from(">II", png, 16) == (data["width"], data["height"])
    offset = 8
    while offset < len(png):
        length = struct.unpack_from(">I", png, offset)[0]
        end = offset + 8 + length
        crc = struct.unpack_from(">I", png, end)[0]
        assert zlib.crc32(png[offset + 4:end]) == crc
        offset = end + 4
    assert offset == len(png) and png[-8:-4] == b"IEND"


def check(full_schema):
    schema = load("v1.schema.json")
    fixtures = load("v1.fixtures.json")
    limits = schema["x-limits"]
    operations = schema["x-operations"]
    for ref in references(schema):
        pointer(schema, ref)

    seen = set()
    successes = set()
    errors = set()
    for case in fixtures:
        request, response = case["request"], case["response"]
        assert case["name"] not in seen
        seen.add(case["name"])
        assert request["v"] == response["v"] == 1
        assert type(request["id"]) is int and 1 <= request["id"] <= 0xFFFFFFFF
        assert request["id"] == response["id"]
        assert {"v", "id", "op", "args"} == request.keys()
        assert type(response["ok"]) is bool
        framed(request, limits["request_bytes"])
        framed(response, limits["reply_bytes"])
        operation = operations[request["op"]]
        args = request["args"]
        assert set(operation["args"]["required"]) <= args.keys() <= operation["args"]["properties"].keys()
        if "limit" in args:
            assert 1 <= args["limit"] <= limits["page_items"]
        if response["ok"]:
            assert {"v", "id", "ok", "data"} == response.keys()
            successes.add(request["op"])
            data = response["data"]
            shape = pointer(schema, operation["reply"]["$ref"])
            assert set(shape["required"]) <= data.keys() <= shape["properties"].keys()
            if "items" in data:
                assert len(data["items"]) <= args["limit"]
            if request["op"] in ("thumbnail", "preview_frame"):
                assert data["asset"] == args["asset"]
            if request["op"] == "thumbnail":
                thumbnail(data, limits["thumbnail_png_bytes"])
            if request["op"] == "preview_frame":
                jpeg = base64.b64decode(data["bytes"], validate=True)
                assert data["mime"] == "image/jpeg" and jpeg.startswith(b"\xff\xd8") and jpeg.endswith(b"\xff\xd9")
        else:
            assert {"v", "id", "ok", "error"} == response.keys()
            assert set(response["error"]) <= {"code", "current_revision", "current_asset"}
            errors.add(response["error"]["code"])

    assert successes == operations.keys()
    assert {"project_revision_changed", "selection_asset_changed", "selection_plan_needs_review"} <= errors
    if full_schema:
        from jsonschema import Draft202012Validator

        Draft202012Validator.check_schema(schema)
        validator = Draft202012Validator(schema)
        for case in fixtures:
            validator.validate(case["request"])
            validator.validate(case["response"])
            if case["response"]["ok"]:
                reply = operations[case["request"]["op"]]["reply"]
                validator.evolve(schema=reply).validate(case["response"]["data"])
        asset = {"media_id": 1, "revision_id": 1}
        invalid_records = [
            {"v": 1, "id": 1, "op": "thumbnail", "args": {"asset": asset, "path": "synthetic.png"}},
            {"v": 1, "id": 1, "op": "catalog_page", "args": {"after": None, "limit": 101}},
            {"v": 1, "id": 1, "ok": False, "error": {"code": "busy", "message": "raw error"}},
            {"v": 1, "id": 1, "op": "job_get", "args": {"kind": "unknown", "job_id": 1}},
        ]
        assert all(not validator.is_valid(record) for record in invalid_records)

    print(f"{len(fixtures)} fixtures across {len(operations)} operations passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--schema", action="store_true", help="also run Draft 2020-12 validation")
    check(parser.parse_args().schema)
