"""A Spaces tool: functions an AI calls by MCP.

Spaces starts this file for each call and writes one JSON line to stdin:
    {"tool": "<name>", "args": {...}}
and reads one JSON line from stdout:
    {"result": ...}   or   {"error": "message"}
Declare each function in `tools` of space.json (name, description, input_schema).
Print logs to stderr, never to stdout.
"""
import json
import sys


def word_count(text: str) -> dict:
    words = text.split()
    return {"words": len(words), "characters": len(text)}


def slugify(text: str) -> str:
    out = "".join(c.lower() if c.isalnum() else "-" for c in text)
    return "-".join(p for p in out.split("-") if p)


TOOLS = {"word_count": word_count, "slugify": slugify}


def main():
    line = sys.stdin.readline()
    try:
        call = json.loads(line)
        fn = TOOLS[call["tool"]]
        result = fn(**(call.get("args") or {}))
        print(json.dumps({"result": result}, ensure_ascii=False))
    except KeyError as e:
        print(json.dumps({"error": f"unknown tool or argument: {e}"}))
    except Exception as e:  # noqa: BLE001
        print(json.dumps({"error": str(e)}))


if __name__ == "__main__":
    main()
