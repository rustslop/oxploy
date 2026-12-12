# Performance

Measured by `just bench` (P18.S03) in the CI `performance budget` job, against
a Postgres 16 service on GitHub's runner. The budget is the panel under
160 MiB idle (measured 145.6 to 151.1 MiB across runners), the 100-application listing under 200 ms at p95, and no metric
20% worse than the recorded baseline in [performance.json](performance.json).

| Metric | Value | Budget |
|---|---:|---:|
| Idle RSS | 145.6 MiB | < 160 MiB |
| Idle CPU | 3.2% | < 5% |
| `GET /applications` p50, 100 apps | 25.3 ms | — |
| `GET /applications` p95, 100 apps | 27.8 ms | < 200 ms |

Measured at `99c66473fa` on 2026-12-12, in
[run 49007789207](https://github.com/hmziqagent/oxploy/actions/runs/49007789207)
(the `performance budget` job), against `postgres://***@127.0.0.1:5432/oxploy_test`.

Not measured yet:

- 20 concurrent deploys (needs a Docker daemon and a deploy target);
- WebSocket log streams under load (needs a deployed application);
- the SSH tunnel count (needs a remote server).

`just bench` needs a Postgres the bench may write to
(`OXPLOY_BENCH_DATABASE_URL`), a Docker daemon for the panel's job engine, and
the built `oxploy` binary. The CI job runs it on every push and fails when a
metric is 20% worse than the baseline or over its budget.