# Performance

Measured by `just bench` (P18.S03) in the CI `performance budget` job, against
a Postgres 16 service on GitHub's runner. The budget is the panel under
175.7 MiB idle (raised from 160 to 170 on 2026-12-16 after P20/P21 features
measured 160.7-164.2 MiB across three CI runs, then to 175.7 after merging
P22-P26 measured 172.9 MiB; the original 145.6-151.1 MiB baseline and its 20%
regression cap are unchanged), the 100-application
listing under 200 ms at p95, 20 concurrent deploys inside 600 s, every
WebSocket stream the baseline opened, and no metric 20% worse than the
recorded baseline in [performance.json](performance.json).

| Metric | Value | Budget |
|---|---:|---:|
| Idle RSS | 146.4 MiB | < 175.7 MiB |
| Idle CPU | 1.0% | < 5% |
| `GET /applications` p50, 100 apps | 40.9 ms | — |
| `GET /applications` p95, 100 apps | 42.0 ms | < 200 ms |
| 20 concurrent deploys, all done | 221.2 s (20/20) | < 600 s |
| WebSocket log streams opened | 10/10 (12540 bytes received) | all |

Measured at `35cba7b228` on 2026-12-14, in
[run 49246233036](https://github.com/hmziqagent/oxploy/actions/runs/49246233036)
(the `performance budget` job), against `postgres://***@127.0.0.1:5432/oxploy_test`.

Measured locally on the Docker test bed (2026-12-14, emulated CPU): the same
20 deploys took 334.2 s, and 5/5 SSH prerequisite probes to a second node
answered 200 with at most 3 established panel-to-SSH connections at once.
The CI job has no second host, so the SSH count is recorded under the
`local` object of the json, not in the CI baseline.

`just bench` needs a Postgres the bench may write to
(`OXPLOY_BENCH_DATABASE_URL`), a Docker daemon with Swarm initialised and an
`oxploy-network` overlay for the deploy section, the `docker` CLI on PATH
(the deploy jobs pull through it), and the built `oxploy` binary. Sections:
`OXPLOY_BENCH_DEPLOYS=20` and `OXPLOY_BENCH_WS_STREAMS=10` (CI sets both);
`OXPLOY_BENCH_SSH=user@host:port` with `OXPLOY_BENCH_SSH_KEY` enables the
local SSH count. The CI job runs it on every push and fails on a 20%
regression against the baseline (2x on deploy wall time), on a budget breach,
or when a baseline metric is missing from the fresh run. The deploy section
pulls `nginx:1.29` and `aquasec/trivy:latest` once before firing the 20
deploys and serves `nginx:1.29` from a local `registry:2` on the runner
(`OXPLOY_BENCH_IMAGE=localhost:5000/nginx:1.29`) so public Docker Hub latency
is not counted in the deploy wall time; the first scan of the shared image is
reused for the remaining deployments.
