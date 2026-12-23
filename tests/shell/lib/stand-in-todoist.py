#!/usr/bin/env python3
"""A stand-in Todoist, for tests/shell/test-api.sh.

    stand-in-todoist.py <scenario.json> <requests.jsonl> <port-file>

Listens on 127.0.0.1, at a port the kernel picks, writes that port to
<port-file>, and answers each request from <scenario.json>, read afresh for
every request so that a suite can change it between cases:

    {"GET /api/v1/tasks/filter": [{"status": 200, "body": {"results": []}}]}

A route's answers are given in turn, and the last one again once they run
out; a route the scenario does not name is a 404. An answer may carry
"headers", a "delay" in seconds before it is sent, "raw", a body sent as it
is rather than as JSON, "short": true, which declares a longer body than it
sends and closes, and "close": true, which closes the connection without
answering at all. The turns start again whenever the scenario changes.

Every request is appended to <requests.jsonl> as one JSON object: the method,
the path, the query (each name to its list of values), the headers a case
asks about, and the body, parsed where it is JSON. A form, as the Sync
endpoint is sent, is recorded as an object of its fields, each the last
value given, and its `commands` and `resource_types` parsed from their JSON.

An answer to the Sync endpoint may carry "sync", which makes its
"sync_status" from the commands the request sent, since a case cannot know
the UUIDs the program makes: each command's type names its answer, "*" the
answer of every type not named, "ok" where neither is, and a null leaves
the command out of the answer altogether. Each command with a temp_id is
given a real id in "temp_id_mapping", "real-" and the temp_id's first eight
characters. Whatever "body" holds is answered beside them.

Python and not a script of the suite's own: the program speaks HTTP/1.1 with
keep-alive and gzip offered, and a server that answered it by hand would be a
second thing under test. Only the standard library, run with -I, so nothing
on the machine's path is imported in its place.
"""

import hashlib
import http.server
import json
import sys
import time
import urllib.parse

SCENARIO, LOG, PORT_FILE = sys.argv[1], sys.argv[2], sys.argv[3]
STATE = {"digest": None, "turns": {}}
HEADERS = ("authorization", "user-agent", "content-type", "x-request-id")


def scenario():
    with open(SCENARIO, "rb") as f:
        raw = f.read()
    digest = hashlib.sha256(raw).hexdigest()
    if digest != STATE["digest"]:
        STATE["digest"] = digest
        STATE["turns"] = {}
    return json.loads(raw or b"{}")


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def answer(self):
        url = urllib.parse.urlsplit(self.path)
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(length) if length else b""
        form = (self.headers.get("Content-Type") or "").startswith("application/x-www-form-urlencoded")
        if form:
            parsed = {k: v[-1] for k, v in urllib.parse.parse_qs(body.decode(), keep_blank_values=True).items()}
            for field in ("commands", "resource_types"):
                if field in parsed:
                    try:
                        parsed[field] = json.loads(parsed[field])
                    except ValueError:
                        pass
        else:
            try:
                parsed = json.loads(body) if body else None
            except ValueError:
                parsed = body.decode("utf-8", "replace")
        record = {
            "method": self.command,
            "path": url.path,
            "query": urllib.parse.parse_qs(url.query, keep_blank_values=True),
            "headers": {h: self.headers.get(h) for h in HEADERS if self.headers.get(h) is not None},
            "body": parsed,
        }
        with open(LOG, "a", encoding="utf-8") as f:
            f.write(json.dumps(record) + "\n")

        route = f"{self.command} {url.path}"
        answers = scenario().get(route)
        if not answers:
            answers = [{"status": 404, "body": {"error": "not in the scenario", "route": route}}]
        turn = STATE["turns"].get(route, 0)
        STATE["turns"][route] = turn + 1
        reply = answers[min(turn, len(answers) - 1)]

        time.sleep(float(reply.get("delay", 0)))
        self.close_connection = True
        if reply.get("close"):
            return
        if "sync" in reply:
            answer = dict(reply.get("body") or {})
            status, made = {}, {}
            commands = parsed.get("commands") if isinstance(parsed, dict) else None
            for command in commands if isinstance(commands, list) else []:
                kind = command.get("type")
                verdict = reply["sync"].get(kind, reply["sync"].get("*", "ok"))
                if verdict is not None:
                    status[command.get("uuid")] = verdict
                if command.get("temp_id") and verdict == "ok":
                    made[command["temp_id"]] = "real-" + command["temp_id"][:8]
            answer["sync_status"] = status
            answer["temp_id_mapping"] = made
            payload = json.dumps(answer).encode()
        elif "raw" in reply:
            payload = reply["raw"].encode()
        elif reply.get("body") is None:
            payload = b""
        else:
            payload = json.dumps(reply["body"]).encode()
        self.send_response(int(reply.get("status", 200)))
        for name, value in (reply.get("headers") or {}).items():
            self.send_header(name, str(value))
        if payload:
            self.send_header("Content-Type", "application/json")
        declared = len(payload) + (64 if reply.get("short") else 0)
        self.send_header("Content-Length", str(declared))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(payload)
        self.wfile.flush()

    do_GET = answer
    do_POST = answer
    do_DELETE = answer


server = http.server.HTTPServer(("127.0.0.1", 0), Handler)
with open(PORT_FILE + ".part", "w", encoding="utf-8") as f:
    f.write(str(server.server_address[1]))
# Renamed into place, so the suite never reads half a port number.
import os  # noqa: E402

os.replace(PORT_FILE + ".part", PORT_FILE)
server.serve_forever()
