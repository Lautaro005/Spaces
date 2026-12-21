"""Tiny client for the models API Spaces gives every space (OpenAI format, no keys in the space)."""
import json
import os
import urllib.request

API = os.environ.get("SPACES_API_URL", "http://127.0.0.1:47992/v1")
TOKEN = os.environ.get("SPACES_TOKEN", "")
# The API is local: never through a proxy, even if the space has one for the internet.
_OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def _req(path, body=None):
    req = urllib.request.Request(
        API + path,
        data=None if body is None else json.dumps(body).encode(),
        headers={"Authorization": f"Bearer {TOKEN}", "Content-Type": "application/json"},
    )
    with _OPENER.open(req, timeout=600) as r:
        return json.loads(r.read())


def models():
    """Ids of the models this space may use (the `models` list of space.json)."""
    try:
        return [m["id"] for m in _req("/models").get("data", [])]
    except Exception:
        return []


def chat(model, messages, **options):
    """Sends a chat and returns the answer text."""
    d = _req("/chat/completions", {"model": model, "messages": messages, **options})
    return d["choices"][0]["message"]["content"]
