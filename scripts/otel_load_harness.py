#!/usr/bin/env python3
"""Reproducible OTLP ingest load harness for O-7 (P23).

Sends OTLP/HTTP JSON trace batches to a running Oxploy panel and reports
ingest rate, accepted/dropped counts, and budget behavior. Does not require
an OTel SDK; it emits the same OTLP JSON wire shape an SDK produces.

Usage:
  python3 scripts/otel_load_harness.py     --base http://127.0.0.1:3000/api/v1     --settings-id <settings_id> --key <ingest_key>     --spans-per-batch 100 --batches 100

O-7 (2026-12-16): Postgres-first storage is the recorded default. This harness
was NOT run in CI because no CI job provisions a running panel + Postgres for a
sustained ingest load; the e2e lane proves correctness/budget/retention but not
throughput. Run it manually against a staging panel before raising ingest
defaults beyond the documented monthly byte budget.
"""
from __future__ import annotations

import argparse
import json
import time
import urllib.request

def post(url: str, key: str, payload: dict) -> tuple[int, str]:
    body = json.dumps(payload).encode()
    req = urllib.request.Request(url, data=body, method="POST")
    req.add_header("content-type", "application/json")
    req.add_header("authorization", f"Bearer {key}")
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            return r.status, r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()


def batch(n: int, trace_prefix: str) -> dict:
    spans = []
    now = time.time_ns()
    for i in range(n):
        spans.append({
            "traceId": f"{trace_prefix}{i:04x}",
            "spanId": f"{i:016x}",
            "name": "load.span",
            "startTimeUnixNano": str(now + i),
            "endTimeUnixNano": str(now + i + 1000),
            "attributes": [
                {"key": "gen_ai.system", "value": {"stringValue": "openai"}},
                {"key": "gen_ai.request.model", "value": {"stringValue": "gpt-4.1"}},
                {"key": "gen_ai.usage.input_tokens", "value": {"intValue": "10"}},
                {"key": "gen_ai.usage.output_tokens", "value": {"intValue": "5"}},
            ],
        })
    return {"resourceSpans": [{"scopeSpans": [{"spans": spans}]}]}


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", required=True)
    ap.add_argument("--settings-id", required=True)
    ap.add_argument("--key", required=True)
    ap.add_argument("--spans-per-batch", type=int, default=100)
    ap.add_argument("--batches", type=int, default=100)
    args = ap.parse_args()
    url = f"{args.base.rstrip('/')}/ingest/{args.settings_id}/v1/traces"
    ok = refused = errors = 0
    start = time.time()
    for b in range(args.batches):
        status, _ = post(url, args.key, batch(args.spans_per_batch, f"{b:04x}"))
        if status == 200:
            ok += args.spans_per_batch
        elif status == 429:
            refused += args.spans_per_batch
        else:
            errors += 1
        if b % 10 == 0:
            print(f"batch={b} status={status} ok_spans={ok} refused_spans={refused} errors={errors}")
    elapsed = time.time() - start
    total = args.spans_per_batch * args.batches
    print(json.dumps({
        "spans_total": total,
        "spans_accepted": ok,
        "spans_refused_budget": refused,
        "batch_errors": errors,
        "elapsed_s": round(elapsed, 3),
        "spans_per_s": round(total / elapsed, 2) if elapsed else None,
    }, indent=2))


if __name__ == "__main__":
    main()
