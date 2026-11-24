# oxploy-jobs

Deploy, build, backup, restore and scheduled jobs, and the queue that hands them to workers.

The queue is the `job` table ([`queue`](crate::queue)). A worker claims a row with
`SELECT ... FOR UPDATE SKIP LOCKED`, refreshes its heartbeat every ten seconds while it
runs, and moves it through one status transition function. The row outlives the process,
so work that was queued or running when the server stopped is still there when it
starts again.
