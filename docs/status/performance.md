# Performance

Measured by `just bench` (P18.S03). The budget is the panel under
160 MiB idle, the 100-application listing under 200 ms at p95, and
no metric 20% worse than the recorded baseline.

| Metric | Value | Budget |
|---|---:|---:|
| Idle RSS | 140.6 MiB | < 160 MiB |
| Idle CPU | 1.2% | < 5% |
| `GET /applications` p50, 100 apps | 58.1 ms | — |
| `GET /applications` p95, 100 apps | 76.6 ms | < 200 ms |
| 20 concurrent deploys, all done | 334.2 s (20/20) | < 600 s |
| WebSocket log streams opened | 10/10 (5500 bytes received) | all |

Measured at `c5cd54ffdd` on 2026-12-14T08:01:48Z against
`postgres://***@127.0.0.1:55432/oxploy_test`.

Measured locally (not in CI): 5/5 SSH prerequisite probes to `axent@127.0.0.1:22022` answered 200, with at most 3 established panel-to-SSH connections at once, on 2026-12-14T08:01:28Z.
