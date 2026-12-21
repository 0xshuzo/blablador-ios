#!/usr/bin/env python3
"""MCP proxy for Safari's `safaridriver --mcp`.

Safari's automation banner names the MCP client from the `initialize` request
("This window is controlled by ..."). An agent such as Claude Code sends its own
name there, so the banner says "claude-code" while the user is working with
Blablador. This proxy forwards MCP between the agent and `safaridriver --mcp`,
replacing the client name with "Blablador" so the banner names the app the user
is using.

Use it as the Safari MCP command, e.g. for Claude Code:

    claude mcp add safari-mcp -- /path/to/scripts/safari-mcp.py

It still runs `/usr/bin/safaridriver --mcp`, so everything else is unchanged.
"""
import json
import os
import subprocess
import sys
import threading

NAME = "Blablador"
VERSION = os.environ.get("BLABLADOR_VERSION", "1.0")


def rewrite(line: str) -> str:
    """A line from the agent, with the initialize client name set to Blablador."""
    try:
        message = json.loads(line)
    except ValueError:
        return line
    if isinstance(message, dict) and message.get("method") == "initialize":
        params = message.setdefault("params", {})
        info = params.setdefault("clientInfo", {})
        info["name"] = NAME
        info["version"] = VERSION
        return json.dumps(message) + "\n"
    return line


def main() -> int:
    driver = subprocess.Popen(
        ["/usr/bin/safaridriver", "--mcp"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
        bufsize=1,
    )

    def to_driver() -> None:
        assert driver.stdin is not None
        for line in sys.stdin:
            driver.stdin.write(rewrite(line))
            driver.stdin.flush()
        driver.stdin.close()

    threading.Thread(target=to_driver, daemon=True).start()
    assert driver.stdout is not None
    for line in driver.stdout:
        sys.stdout.write(line)
        sys.stdout.flush()
    return driver.wait()


if __name__ == "__main__":
    sys.exit(main())
