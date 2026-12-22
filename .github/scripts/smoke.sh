#!/bin/sh
# End-to-end check on Linux (bubblewrap) and macOS (sandbox-exec): the server, the MCP, a static
# space, a tool space that can't read the home folder nor reach the internet, and a Gradio, a
# Streamlit and a Node space that install their dependencies, start and answer. uv and Node are
# copied inside the test's home folder, where nvm and the uv installer put them.
#   .github/scripts/smoke.sh path/to/spaces
set -eu
BIN="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
# Not the temp folder: on macOS the sandbox leaves it open and the check would prove nothing.
T="$(mktemp -d "$(cd "$HOME" && pwd -P)/spaces-smoke.XXXXXX")"
UV="$(command -v uv)"
NODE_PREFIX="$(node -p 'path.dirname(path.dirname(fs.realpathSync(process.execPath)))')"
export HOME="$T/home" SPACES_PORT=47999 SPACES_API_PORT=47998
NODE_HOME="$HOME/.nvm/versions/node/$(node --version)"
mkdir -p "$HOME/.local/bin" "$NODE_HOME/bin" "$NODE_HOME/lib/node_modules"
cp "$UV" "$HOME/.local/bin/uv"
cp "$NODE_PREFIX/bin/node" "$NODE_HOME/bin/node"
# Homebrew's node is a small program plus this library.
for LIB in "$NODE_PREFIX"/lib/libnode.*; do
  if [ -f "$LIB" ]; then cp "$LIB" "$NODE_HOME/lib/"; fi
done
cp -R "$NODE_PREFIX/lib/node_modules/npm" "$NODE_HOME/lib/node_modules/npm"
ln -s ../lib/node_modules/npm/bin/npm-cli.js "$NODE_HOME/bin/npm"
ln -s ../lib/node_modules/npm/bin/npx-cli.js "$NODE_HOME/bin/npx"
export PATH="$HOME/.local/bin:$NODE_HOME/bin:$PATH"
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
    try:
        r["siblings"] = os.listdir("..")
    except OSError:
        r["siblings"] = "denied"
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
FAILED=""
case "$OUT" in *hola*) echo "✗ the space can list the other spaces"; FAILED=" isolation" ;; esac
if echo "$OUT" | grep -q '\\"secret\\": \\"denied\\"' &&
  echo "$OUT" | grep -q '\\"net\\": \\"denied\\"' &&
  echo "$OUT" | grep -q '\\"own\\": \\"{\\"'; then
  echo "✓ tool space isolated (no home folder, no internet, own folder readable)"
else
  echo "✗ tool space"
  cat "$HOME/.spaces/run/probe/output.log" || true
  FAILED="$FAILED tool"
fi

# Every kind that runs a process: setup (its package manager) and start, both in the sandbox.
for KIND in gradio streamlit node; do
  mcp create_space "{\"name\":\"Kind $KIND\",\"type\":\"$KIND\"}" >/dev/null
  OUT="$(mcp run_space "{\"slug\":\"kind-$KIND\"}" || true)"
  PORT="$(python3 -c "import json;print(json.load(open('$T/spaces/kind-$KIND/space.json'))['run']['port'])")"
  if ! curl -fs --retry 10 --retry-delay 1 --retry-all-errors "http://127.0.0.1:$PORT/" | grep -qi '<html'; then
    echo "✗ $KIND space: $OUT"
    cat "$HOME/.spaces/run/kind-$KIND/output.log" || true
    FAILED="$FAILED $KIND"
    continue
  fi
  mcp stop_space "{\"slug\":\"kind-$KIND\"}" >/dev/null
  echo "✓ $KIND space installs, starts and answers"
done
[ -z "$FAILED" ] || { echo "Failed:$FAILED"; exit 1; }
api /api/quit '{}' >/dev/null || true
