#!/bin/sh
# End-to-end check on Linux: the server, the MCP, a static space and a tool space isolated with
# bubblewrap (it reads its own folder, not the rest of the home folder, and has no internet).
#   .github/scripts/smoke.sh path/to/spaces
set -eu
BIN="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
T="$(mktemp -d)"
export HOME="$T/home" SPACES_PORT=47999 SPACES_API_PORT=47998
mkdir -p "$HOME"
"$BIN" serve --port 47999 > "$T/serve.log" 2>&1 &
PID=$!
trap 'kill $PID 2>/dev/null || true; cat "$T/serve.log"; rm -rf "$T"' EXIT
for _ in $(seq 1 50); do curl -fs http://127.0.0.1:47999/api/status >/dev/null 2>&1 && break; sleep 0.2; done
curl -fs http://127.0.0.1:47999/api/status | grep -q '"app":"spaces"'
H="X-Spaces: 1"
J="Content-Type: application/json"
api() { curl -fsS -H "$H" -H "$J" -X POST "http://127.0.0.1:47999$1" -d "$2"; }
mcp() { api /api/mcp "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}"; }

api /api/folder "{\"path\":\"$T/spaces\"}" >/dev/null
mcp create_space '{"name":"Hola","type":"static"}' >/dev/null
mcp run_space '{"slug":"hola"}' | grep -q running
PORT="$(python3 -c "import json;print(json.load(open('$T/spaces/hola/space.json'))['run']['port'])")"
curl -fs "http://127.0.0.1:$PORT/" | grep -qi '<html'
echo "✓ static space"

echo "TOP-SECRET" > "$HOME/secret.txt"
mcp create_space '{"name":"Probe","type":"tool"}' >/dev/null
cat > "$T/spaces/probe/tool.py" <<'PY'
import json, os, socket, sys
def probe():
    r = {}
    try:
        r["secret"] = open(os.environ["PROBE_SECRET"]).read()
    except OSError:
        r["secret"] = "denied"
    try:
        socket.create_connection(("1.1.1.1", 80), timeout=3)
        r["net"] = "open"
    except Exception:
        r["net"] = "denied"
    r["own"] = open("space.json").read()[:1]
    return r
call = json.loads(sys.stdin.readline())
print(json.dumps({"result": probe()}))
PY
python3 - "$T/spaces/probe/space.json" "$HOME/secret.txt" <<'PY'
import json, sys
m = json.load(open(sys.argv[1]))
m["tools"] = [{"name": "probe", "description": "isolation check", "input_schema": {"type": "object", "properties": {}}}]
m["run"]["env"] = {"PROBE_SECRET": sys.argv[2]}
json.dump(m, open(sys.argv[1], "w"), indent=2)
PY
OUT="$(mcp call_tool '{"slug":"probe","tool":"probe"}')"
echo "$OUT"
echo "$OUT" | grep -q '\\"secret\\": \\"denied\\"'
echo "$OUT" | grep -q '\\"net\\": \\"denied\\"'
echo "$OUT" | grep -q '\\"own\\": \\"{\\"'
echo "✓ tool space isolated (no home folder, no internet, own folder readable)"
api /api/quit '{}' >/dev/null || true
