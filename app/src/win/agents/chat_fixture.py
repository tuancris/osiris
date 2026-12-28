# A local ACP agent for the chat tests: the prompt's text says what the turn does.
import json, os, sys, time

next_id = 1000


def send(msg):
    print(json.dumps({"jsonrpc": "2.0", **msg}), flush=True)


def update(**u):
    send({"method": "session/update", "params": {"sessionId": "chat", "update": u}})


def say(text):
    update(sessionUpdate="agent_message_chunk", content={"type": "text", "text": text})


def ask(params):
    global next_id
    next_id += 1
    send({"id": next_id, "method": "session/request_permission", "params": {"sessionId": "chat", **params}})
    for line in sys.stdin:
        msg = json.loads(line)
        if msg.get("id") == next_id and "method" not in msg:
            return msg.get("result")
        if msg.get("method") == "session/cancel":
            return None


OPTIONS = [
    {"optionId": "yes", "name": "Allow", "kind": "allow_once"},
    {"optionId": "no", "name": "Reject", "kind": "reject_once"},
]


def turn(text):
    if "edit files" in text:
        update(sessionUpdate="agent_thought_chunk", content={"type": "text", "text": "I should change **a.py** first."})
        for i, name in enumerate(["a.py", "c.txt"]):
            update(sessionUpdate="tool_call", toolCallId=f"r{i}", title=f"Read {name}", kind="read", status="completed", locations=[{"path": os.path.abspath(name)}])
        old = open("a.py").read()
        new = old.replace("one", "uno") + "last = 9\n"
        open("a.py", "w", newline="\n").write(new)
        open("new.txt", "w", newline="\n").write("fresh\nfile\n")
        os.remove("c.txt")
        update(sessionUpdate="tool_call", toolCallId="e", title="Edit a.py", kind="edit", status="completed", locations=[{"path": os.path.abspath("a.py")}],
               content=[{"type": "diff", "path": os.path.abspath("a.py"), "oldText": old, "newText": new}])
        update(sessionUpdate="tool_call", toolCallId="t", title="Run tests", kind="execute", status="failed", rawInput={"command": "pytest -q"},
               content=[{"type": "content", "content": {"type": "text", "text": "\x1b[31mFAILED\x1b[0m test_a\n1 failed"}}])
        update(sessionUpdate="usage_update", used=50000, size=200000, cost={"amount": 0.42, "currency": "USD"})
        update(sessionUpdate="notice", title="Context compacted", description="The conversation was summarized.", severity="info")
        say("Changed `a.py`, added `new.txt`.\n\n```python\nuno = 1\n```\n")
    elif "second change" in text:
        open("a.py", "a", newline="\n").write("again = 1\n")
        say("One more line.")
    elif "question" in text:
        q = [
            {"question": "Which database?", "header": "Database", "multiSelect": False, "options": [
                {"label": "PostgreSQL", "description": "The one the project uses"}, {"label": "SQLite", "description": "A single file"}]},
            {"question": "Which parts?", "header": "Parts", "multiSelect": True, "options": [
                {"label": "API", "description": ""}, {"label": "UI", "description": ""}, {"label": "Docs", "description": ""}]},
        ]
        say("got " + json.dumps(ask({"toolCall": {"toolCallId": "q", "title": "Which database?", "_meta": {"questions": q}}, "options": OPTIONS}), sort_keys=True))
    elif "run command " in text:
        cmd = text.split("run command ", 1)[1].splitlines()[0]
        r = ask({"toolCall": {"toolCallId": "c", "title": cmd, "kind": "execute", "rawInput": {"command": cmd}}, "options": OPTIONS})
        say("answer " + str((r or {}).get("outcome", {}).get("optionId")))
    elif "wait" in text:
        say("Working on it")
        while not os.path.exists("go"):
            time.sleep(0.02)
        say(" and done.")
    else:
        say("echo " + text)


for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg or "method" not in msg:
        continue
    result = {}
    if msg["method"] == "initialize":
        result = {"protocolVersion": 1, "agentCapabilities": {}, "authMethods": []}
    elif msg["method"] == "session/new":
        result = {"sessionId": "chat"}
    elif msg["method"] == "session/prompt":
        turn("\n".join(b.get("text", "") for b in msg["params"]["prompt"] if b["type"] == "text"))
        result = {"stopReason": "end_turn"}
    send({"id": msg["id"], "result": result})
