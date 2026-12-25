#!/usr/bin/env -S uv run
# /// script
# requires-python = ">=3.11"
# dependencies = ["jsonschema==4.26.0"]
# ///
"""Time the memory recalls of llmenv against an ICM server.

Run this against a server that holds a COPY of the database, with the same CPU and
memory limits as the live server. A burst of calls made a live server fail (#4447).

The script prints one JSON object that matches bench-recall.schema.json:

  {"query_chars": 200, "db_bytes": null, "rounds": 5, "allow_writes": false,
   "results": [{"clients": 4, "kind": "turn_main", "samples": 20, "p50_ms": 640.0,
                "p95_ms": 910.0, "max_ms": 955.0, "failures": 0, "over_budget": 0}]}

Call kinds: wake_up, main_recall, fanout, store, transcript, turn_main (the whole
main wave) and turn_all (the main wave and the fanouts). p50_ms, p95_ms and max_ms
use the successful samples only, and are null when none succeeded. over_budget
counts the successful samples that are slower than the budget of their kind.

Design: docs/superpowers/specs/2026-12-22-recall-speed-design.md, part 4.
"""

from __future__ import annotations

import argparse
import http.client
import ipaddress
import json
import math
import sys
import threading
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from itertools import count
from pathlib import Path
from urllib.parse import urlsplit

import jsonschema

SCHEMA = Path(__file__).with_name("bench-recall.schema.json")
PROJECT = "llmenv-bench"
GLOBAL_TOPICS = ("preferences", "errors-resolved")
FANOUTS = ("cargo", "git", "config", "test")
# The per-call timeout, the second-wave cutoff, and the two flow budgets of llmenv.
CALL_BUDGET_MS = 2_000
BUDGET_MS = {"turn_main": 1_500, "turn_all": 3_000, "wake_up": 5_000}
TIMEOUT_SECS = 10
QUERIES = (
    "how to run the test suite and read a failure",
    "release branch and forward merge steps",
    "configuration file layout and validation errors",
    "hook timeout and time budget settings",
    "lint warnings in the continuous integration job",
    "cache folder cleanup and disk usage",
    "retry rules for a failed network call",
    "file permissions for state files",
    "changelog entry format for a new feature",
    "session start memory pack contents",
)


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    """A redirect could move the load to a host that the loopback check did not see."""

    def http_error_302(self, req, fp, code, msg, headers) -> None:
        return None

    http_error_301 = http_error_303 = http_error_307 = http_error_308 = http_error_302


# What a call to a server can raise: transport, HTTP protocol, and a damaged reply.
ERRORS = (OSError, http.client.HTTPException, ValueError, KeyError, RuntimeError)


class Client:
    """One MCP session over streamable HTTP."""

    def __init__(self, url: str) -> None:
        self.url = url
        self.session: str | None = None
        self.opener = urllib.request.build_opener(
            urllib.request.ProxyHandler({}), _NoRedirect()
        )
        self.ids = count(1)
        self.transcript: str | None = None

    def post(self, body: dict) -> str:
        headers = {
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
        }
        if self.session:
            headers["Mcp-Session-Id"] = self.session
        request = urllib.request.Request(self.url, json.dumps(body).encode(), headers)
        with self.opener.open(request, timeout=TIMEOUT_SECS) as reply:
            self.session = reply.headers.get("Mcp-Session-Id", self.session)
            return reply.read().decode()

    def rpc(self, method: str, params: dict) -> dict:
        request_id = next(self.ids)
        text = self.post(
            {"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}
        )
        # A streamable HTTP server answers with plain JSON or with `data:` event lines.
        lines = [s[5:] for s in text.splitlines() if s.startswith("data:")] or [text]
        for line in lines:
            reply = json.loads(line)
            if reply.get("id") == request_id:
                if "error" in reply:
                    raise RuntimeError(f"MCP error: {reply['error']}")
                return reply["result"]
        raise RuntimeError(f"no reply to request {request_id}")

    def connect(self) -> None:
        self.rpc(
            "initialize",
            {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "bench-recall", "version": "1"},
            },
        )
        self.post({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def tool(self, name: str, arguments: dict) -> str:
        result = self.rpc("tools/call", {"name": name, "arguments": arguments})
        text = "".join(c.get("text", "") for c in result.get("content", []))
        if result.get("isError"):
            raise RuntimeError(f"{name} failed: {text[:200]}")
        return text


class _Samples:
    """The times and failures of one client count."""

    def __init__(self) -> None:
        self.lock = threading.Lock()
        self.times: dict[str, list[float]] = {}
        self.failures: dict[str, int] = {}

    def add(self, kind: str, millis: float | None) -> None:
        with self.lock:
            times = self.times.setdefault(kind, [])
            self.failures.setdefault(kind, 0)
            if millis is None:
                self.failures[kind] += 1
            else:
                times.append(millis)

    def timed(self, kind: str, call) -> bool:
        """Run `call` and record its time. A failure is never a fast answer."""
        start = time.monotonic()
        try:
            call()
        except ERRORS as e:
            print(f"bench-recall: {kind} failed: {e}", file=sys.stderr)
            self.add(kind, None)
            return False
        self.add(kind, (time.monotonic() - start) * 1000)
        return True

    def results(self, clients: int) -> list[dict]:
        rows = []
        for kind, times in sorted(self.times.items()):
            ordered = sorted(times)
            budget = BUDGET_MS.get(kind, CALL_BUDGET_MS)
            rows.append(
                {
                    "clients": clients,
                    "kind": kind,
                    "samples": len(ordered) + self.failures[kind],
                    "p50_ms": percentile(ordered, 50),
                    "p95_ms": percentile(ordered, 95),
                    "max_ms": percentile(ordered, 100),
                    "failures": self.failures[kind],
                    "over_budget": sum(t > budget for t in ordered),
                }
            )
        return rows


def percentile(ordered: list[float], percent: int) -> float | None:
    """The nearest-rank percentile of a sorted list, or None for an empty one."""
    if not ordered:
        return None
    rank = math.ceil(len(ordered) * percent / 100)
    return round(ordered[max(rank, 1) - 1], 1)


def query_of(number: int, chars: int) -> str:
    """Query `number` of the list, repeated or cut to `chars` characters."""
    base = f"{QUERIES[number % len(QUERIES)]} {number} "
    return (base * (chars // len(base) + 1))[:chars]


def recall(client: Client, query: str, **arguments: object) -> None:
    client.tool("icm_memory_recall", {"query": query, "format": "json", **arguments})


def main_wave(client: Client, samples: _Samples, query: str) -> bool:
    calls = [{"project": PROJECT, "limit": 10}]
    calls += [{"project": "", "topic": t, "limit": 10} for t in GLOBAL_TOPICS]
    answered = [
        samples.timed("main_recall", lambda a=a: recall(client, query, **a))
        for a in calls
    ]
    return all(answered)


def fanout(main: Client, samples: _Samples, query: str, word: str) -> bool:
    # llmenv shares one MCP session between the parallel calls, and so does this.
    client = Client(main.url)
    client.session = main.session
    return samples.timed(
        "fanout",
        lambda: recall(client, f"{word} {query}", project=PROJECT, limit=3),
    )


def writes(client: Client, samples: _Samples, query: str) -> None:
    store = {"topic": "llmenv-bench", "content": query, "importance": "low"}
    samples.timed("store", lambda: client.tool("icm_memory_store", store))
    record = {"session_id": client.transcript, "role": "user", "content": query}
    samples.timed("transcript", lambda: client.tool("icm_transcript_record", record))


def one_round(client: Client, samples: _Samples, args, number: int) -> None:
    query = query_of(number, args.query_chars)
    wake = {"project": PROJECT}
    samples.timed("wake_up", lambda: client.tool("icm_wake_up", wake))
    start = time.monotonic()
    main_ok = main_wave(client, samples, query)
    samples.add("turn_main", (time.monotonic() - start) * 1000 if main_ok else None)
    with ThreadPoolExecutor(len(FANOUTS)) as pool:
        ok = list(pool.map(lambda w: fanout(client, samples, query, w), FANOUTS))
    whole = (time.monotonic() - start) * 1000
    samples.add("turn_all", whole if main_ok and all(ok) else None)
    if args.allow_writes:
        writes(client, samples, query)


def session_id(reply: str) -> str:
    """The id in the reply of `icm_transcript_start_session`: a JSON object, or a bare id."""
    text = reply.removeprefix("ok:").strip()
    if text.startswith("{"):
        return json.JSONDecoder().raw_decode(text)[0]["session_id"]
    return text.splitlines()[0].strip() if text else ""


def client_run(args, samples: _Samples, first: int) -> None:
    client = Client(args.url)
    client.connect()
    if args.allow_writes:
        text = client.tool("icm_transcript_start_session", {"agent": "bench-recall"})
        client.transcript = session_id(text)
    for number in range(first, first + args.rounds):
        one_round(client, samples, args, number)


def measure(args, clients: int) -> list[dict]:
    samples = _Samples()
    with ThreadPoolExecutor(clients) as pool:
        firsts = [n * args.rounds for n in range(clients)]
        list(pool.map(lambda first: client_run(args, samples, first), firsts))
    return samples.results(clients)


def is_loopback(url: str) -> bool:
    host = urlsplit(url).hostname or ""
    if host == "localhost":
        return True
    try:
        return ipaddress.ip_address(host).is_loopback
    except ValueError:
        return False


def positive(text: str) -> int:
    number = int(text)
    if number < 1:
        raise argparse.ArgumentTypeError(f"{text} must be 1 or more")
    return number


def client_counts(text: str) -> list[int]:
    return [positive(part) for part in text.split(",")]


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--url", required=True, help="MCP URL of the ICM server")
    parser.add_argument("--clients", type=client_counts, default="1,4,8")
    parser.add_argument("--rounds", type=positive, default=5)
    parser.add_argument("--query-chars", type=positive, default=200)
    parser.add_argument("--db-bytes", type=positive, help="size of the database file")
    parser.add_argument(
        "--isolated-copy",
        action="store_true",
        help="the server holds a copy of the database; needed for a remote host",
    )
    parser.add_argument(
        "--allow-writes",
        action="store_true",
        help="add one store and one transcript record to each round",
    )
    args = parser.parse_args()
    if urlsplit(args.url).scheme not in ("http", "https"):
        parser.error(f"--url must start with http:// or https://, got {args.url!r}")
    if not is_loopback(args.url) and not args.isolated_copy:
        parser.error(
            "--url is not a loopback address. A burst of calls can make a server fail. "
            "Use a server that holds a copy of the database, and give --isolated-copy."
        )
    return args


def main() -> int:
    args = parse_args()
    try:
        results = [row for n in args.clients for row in measure(args, n)]
    except ERRORS as e:
        print(
            f"bench-recall: cannot start a client at {args.url}: {e}", file=sys.stderr
        )
        return 1
    report = {
        "query_chars": args.query_chars,
        "db_bytes": args.db_bytes,
        "rounds": args.rounds,
        "allow_writes": args.allow_writes,
        "results": results,
    }
    try:
        jsonschema.validate(report, json.loads(SCHEMA.read_text()))
    except jsonschema.ValidationError as e:
        print(
            f"bench-recall: output fails {SCHEMA.name} at {e.json_path}: {e.message}",
            file=sys.stderr,
        )
        return 1
    print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
