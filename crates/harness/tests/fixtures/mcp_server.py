# Minimal MCP server over stdio for tests: `add`, `look` (answers with pictures) and `drop`,
# which only says what it is.
import json, sys

PIXEL = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=="

def send(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()

for line in sys.stdin:
    req = json.loads(line)
    method, rid = req.get("method"), req.get("id")
    if rid is None:
        continue  # notification
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "test", "version": "1"}}})
    elif method == "tools/list":
        send({"jsonrpc": "2.0", "id": rid, "result": {"tools": [{"name": "add", "description": "Add two numbers", "inputSchema": {"type": "object", "properties": {"a": {"type": "number"}, "b": {"type": "number"}}}}, {"name": "look", "annotations": {"readOnlyHint": True}, "inputSchema": {"type": "object"}}, {"name": "drop", "annotations": {"readOnlyHint": False}, "inputSchema": {"type": "object"}}]}})
    elif method == "tools/call" and req["params"]["name"] == "look":
        send({"jsonrpc": "2.0", "id": rid, "result": {"content": [
            {"type": "text", "text": "the page"},
            {"type": "image", "data": PIXEL, "mimeType": "image/png"},
            {"type": "resource", "resource": {"uri": "file:///p.png", "mimeType": "image/png", "blob": PIXEL}},
            {"type": "image", "data": "PHN2Zy8+", "mimeType": "image/svg+xml"},
        ]}})
    elif method == "tools/call":
        args = req["params"]["arguments"]
        send({"jsonrpc": "2.0", "id": rid, "result": {"content": [{"type": "text", "text": str(args["a"] + args["b"])}]}})
    else:
        send({"jsonrpc": "2.0", "id": rid, "error": {"code": -32601, "message": "no such method"}})
