"""Calls one tool of the Magentos MCP server over stdio, for scripts/e2e.sh.

Usage: python -I scripts/mcp_call.py SERVER TOOL ARGUMENTS_JSON OUT

SERVER inherits MAGENTOS_API_URL and MAGENTOS_TOKEN from the environment, and
runs with its default log filter. OUT receives {"is_error": ..., "content": ...},
where content is the tool's structured content. Exits non-zero when standard
output carries anything but JSON-RPC 2.0 messages. Standard library only.
"""

import json
import os
import subprocess
import sys
import tempfile


def main() -> None:
    server, tool, arguments, out = sys.argv[1:]
    # Windows resolves neither a relative path nor a missing `.exe` suffix.
    server = os.path.abspath(server)
    if not os.path.exists(server) and os.path.exists(server + ".exe"):
        server += ".exe"
    env = {key: value for key, value in os.environ.items() if key != "RUST_LOG"}
    messages = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "e2e", "version": "0"},
        }},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/call",
         "params": {"name": tool, "arguments": json.loads(arguments)}},
    ]
    # Standard error goes to a file: an undrained pipe could block the server.
    with tempfile.TemporaryFile() as stderr:
        proc = subprocess.Popen(
            [server], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=stderr, env=env
        )
        for message in messages:
            proc.stdin.write((json.dumps(message) + "\n").encode())
        proc.stdin.flush()
        result = None
        while result is None:
            line = proc.stdout.readline()
            if not line:
                stderr.seek(0)
                sys.exit("the MCP server closed stdout before answering: "
                         + stderr.read().decode(errors="replace"))
            message = json.loads(line)
            if message.get("jsonrpc") != "2.0":
                sys.exit("stdout carried a line that is not JSON-RPC 2.0: %r" % line)
            if message.get("id") == 2:
                result = message.get("result") or {}
        proc.stdin.close()
        proc.wait(timeout=10)
    with open(out, "w", encoding="utf-8") as handle:
        json.dump({"is_error": result.get("isError", False),
                   "content": result.get("structuredContent")}, handle)


if __name__ == "__main__":
    main()
