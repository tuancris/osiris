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
            result = {"protocolVersion": 1, "agentCapabilities": {}, "authMethods": []}
    if method == "tools/list":
        result = {"tools": [{"name":"echo", "inputSchema":{"type":"object"}}]}
    if method == "session/new":
        result = {"sessionId":"fixture"}
    if method == "session/prompt":
        turn += 1
        word = open("notes.txt").read().split()[-1]
        for chunk in [word[:2], word[2:]]:
            update = {"sessionUpdate": "agent_message_chunk", "content":{"type":"text", "text":chunk if turn == 1 else chunk.upper()}}
            print(json.dumps({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"fixture","update":update}}),flush=True)
        result = {"stopReason":"end_turn"}
    print(json.dumps({"jsonrpc":"2.0","id":msg["id"],"result":result}),flush=True)
