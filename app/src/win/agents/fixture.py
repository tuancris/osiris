# Local JSON-RPC fixture for two ACP turns and MCP discovery.
import json, sys
turn = 0
for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    method = msg["method"]
    result = {}
    if method == "initialize":
        if "protocolVersion" in msg["params"] and isinstance(msg["params"]["protocolVersion"], str):
            result = {"protocolVersion": msg["params"]["protocolVersion"], "serverInfo": {"name": "fixture", "version": "1"}, "capabilities": {"tools": {}}}
        else:
            result = {"protocolVersion": 1, "agentCapabilities": {"promptCapabilities": {"image": True}}, "authMethods": []}
    if method == "tools/list":
        result = {"tools": [{"name":"echo", "inputSchema":{"type":"object"}}]}
    if method == "session/new":
        result = {"sessionId":"fixture"}
    if method == "session/prompt":
        turn += 1
        import base64, os
        if os.path.isfile("expected.png"):
            images = [b for b in msg["params"]["prompt"] if b["type"] == "image"]
            assert len(images) == turn
            for block in images:
                assert block["mimeType"] == "image/png"
                assert base64.b64decode(block["data"], validate=True) == open("expected.png", "rb").read()
            word = "bytes-ok"
        else:
            word = open("notes.txt").read().split()[-1]
        for chunk in [word[:2], word[2:]]:
            update = {"sessionUpdate": "agent_message_chunk", "content":{"type":"text", "text":chunk if turn == 1 else chunk.upper()}}
            print(json.dumps({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"fixture","update":update}}),flush=True)
        result = {"stopReason":"end_turn"}
    print(json.dumps({"jsonrpc":"2.0","id":msg["id"],"result":result}),flush=True)
