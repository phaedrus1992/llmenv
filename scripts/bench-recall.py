#!/usr/bin/env -S uv run
# /// script
# requires-python = ">=3.11"
# dependencies = ["jsonschema==4.26.0"]
# ///
"""Time the memory recalls of llmenv against an ICM server.

Run this against a server that holds a COPY of the database, with the same CPU and
memory limits as the live server. A burst of calls made a live server fail (#4447).
A port forward to the live server, or a run on the memory host, also reaches it.

The script prints one JSON object that matches bench-recall.schema.json:

  {"query_chars": 200, "db_bytes": null, "rounds": 5, "allow_writes": false,
   "results": [{"clients": 4, "kind": "turn_main", "samples": 20, "p50_ms": 640.0,
                "p95_ms": 910.0, "max_ms": 955.0, "failures": 0, "over_budget": 0}]}

Call kinds: connect, wake_up, main_recall, fanout, store, transcript, turn_main (the
whole main wave) and turn_all (the main wave and the fanouts). A main_recall or a fanout
slower than the 2 s call timeout of llmenv is a failure, so their over_budget is
always 0 and the slow calls are in failures.

p50_ms, p95_ms and max_ms use the successful samples only, and are null when none
succeeded. over_budget counts the successful samples that are slower than the budget of
their kind.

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
GLOBAL_TOPICS = ("preferences", "errors-resolved")
KEYWORDS = ("cargo", "release")
SIBLING_TOPICS = ("context-llmenv", "decisions-llmenv")
# The per-call timeout, the second-wave cutoff, and the two flow budgets of llmenv.
CALL_BUDGET_MS = 2_000
BUDGET_MS = {"turn_main": 1_500, "turn_all": 3_000, "wake_up": 5_000}
TIMEOUT_SECS = 10
# llmenv drops the records of a recall that passes its call timeout.
RECALL_KINDS = ("main_recall", "fanout")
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
        # Split at newlines only: JSON allows U+2028 inside a string.
        data = [s[5:].strip() for s in text.split("\n") if s.startswith("data:")]
        for line in [d for d in data if d] or [text]:
            reply = json.loads(line)
            if reply.get("id") == request_id:
                if "error" in reply:
                    raise RuntimeError(f"MCP error: {reply['error']}")
                return reply["result"]
        raise RuntimeError(f"no reply to request {request_id}")

    def peer(self) -> Client:
        """A client for a parallel call. llmenv shares one MCP session between them."""
        other = Client(self.url)
        other.session = self.session
        other.ids = self.ids
        return other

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
        millis = (time.monotonic() - start) * 1000
        if kind in RECALL_KINDS and millis > CALL_BUDGET_MS:
            print(f"bench-recall: {kind} took {millis:.0f} ms", file=sys.stderr)
            self.add(kind, None)
            return False
        self.add(kind, millis)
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


def main_wave(client: Client, samples: _Samples, args, query: str) -> bool:
    """The project recall beside the global topics, which run one after another."""

    def own() -> bool:
        peer = client.peer()
        return samples.timed(
            "main_recall",
            lambda: recall(peer, query, project=args.project, limit=10),
        )

    def topics() -> bool:
        peer = client.peer()
        answered = [
            samples.timed(
                "main_recall",
                lambda t=t: recall(peer, query, project="", topic=t, limit=10),
            )
            for t in GLOBAL_TOPICS
        ]
        return all(answered)

    with ThreadPoolExecutor(2) as pool:
        waiting = [pool.submit(own), pool.submit(topics)]
    return all([w.result() for w in waiting])


def fanouts(client: Client, samples: _Samples, args, query: str) -> bool:
    """Two keyword recalls and two topic recalls of the same query, in parallel."""
    filters = [{"keyword": k} for k in KEYWORDS]
    filters += [{"topic": t} for t in SIBLING_TOPICS]

    def one(extra: dict) -> bool:
        peer = client.peer()
        return samples.timed(
            "fanout",
            lambda: recall(peer, query, project=args.project, limit=3, **extra),
        )

    with ThreadPoolExecutor(len(filters)) as pool:
        return all(list(pool.map(one, filters)))


def writes(client: Client, samples: _Samples, query: str) -> None:
    store = {"topic": "llmenv-bench", "content": query, "importance": "low"}
    samples.timed("store", lambda: client.tool("icm_memory_store", store))
    record = {"session_id": client.transcript, "role": "user", "content": query}
    samples.timed("transcript", lambda: client.tool("icm_transcript_record", record))


def one_round(client: Client, samples: _Samples, args, number: int) -> None:
    query = query_of(number, args.query_chars)
    wake = {"project": args.project}
    samples.timed("wake_up", lambda: client.tool("icm_wake_up", wake))
    start = time.monotonic()
    main_ok = main_wave(client, samples, args, query)
    samples.add("turn_main", (time.monotonic() - start) * 1000 if main_ok else None)
    fanouts_ok = fanouts(client, samples, args, query)
    whole = (time.monotonic() - start) * 1000
    samples.add("turn_all", whole if main_ok and fanouts_ok else None)
    if args.allow_writes:
        writes(client, samples, query)


def session_id(reply: str) -> str:
    """The id in the reply of `icm_transcript_start_session`: a JSON object, or a bare id."""
    text = reply.removeprefix("ok:").strip()
    if text.startswith("{"):
        return json.JSONDecoder().raw_decode(text)[0]["session_id"]
    return text.splitlines()[0].strip() if text else ""


def start_client(args, samples: _Samples) -> Client | None:
    """A connected client, or None after a counted failure."""
    client = Client(args.url)

    def setup() -> None:
        client.connect()
        if args.allow_writes:
            start = {"agent": "bench-recall"}
            text = client.tool("icm_transcript_start_session", start)
            client.transcript = session_id(text)

    return client if samples.timed("connect", setup) else None


def client_run(args, samples: _Samples, numbers: list[int]) -> None:
    client = start_client(args, samples)
    for number in numbers:
        if client is None:
            # A turn that never ran is a failed turn, not a missing sample.
            samples.add("turn_main", None)
            samples.add("turn_all", None)
        else:
            one_round(client, samples, args, number)


def measure(args, clients: int, numbers: count) -> list[dict]:
    samples = _Samples()
    # `numbers` spans every client count, so no run sends a query that an earlier one sent.
    shares = [[next(numbers) for _ in range(args.rounds)] for _ in range(clients)]
    with ThreadPoolExecutor(clients) as pool:
        list(pool.map(lambda share: client_run(args, samples, share), shares))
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
    parser.add_argument(
        "--project", default="llmenv", help="project filter of the recalls"
    )
    parser.add_argument("--db-bytes", type=positive, help="size of the database file")
    parser.add_argument(
        "--isolated-copy",
        action="store_true",
        help="the server holds a copy of the database; needed for a remote host "
        "and for --allow-writes",
    )
    parser.add_argument(
        "--allow-writes",
        action="store_true",
        help="add one store and one transcript record to each round",
    )
    args = parser.parse_args()
    if urlsplit(args.url).scheme not in ("http", "https"):
        parser.error(f"--url must start with http:// or https://, got {args.url!r}")
    # A port forward makes a live server look local, so a write always needs the flag.
    if args.allow_writes and not args.isolated_copy:
        parser.error(
            "--allow-writes needs --isolated-copy: it writes into the database"
        )
    if not is_loopback(args.url) and not args.isolated_copy:
        parser.error(
            "--url is not a loopback address. A burst of calls can make a server fail. "
            "Use a server that holds a copy of the database, and give --isolated-copy."
        )
    return args


def main() -> int:
    args = parse_args()
    numbers = count()
    results = [row for n in args.clients for row in measure(args, n, numbers)]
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
