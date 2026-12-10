# oxploy-test-support

Test fixtures and utilities — dev-dep only.

Database-backed tests get a real Postgres through `db::create_test_db*` and
`test_app_state`: one server per test binary — the Postgres named by
`OXPLOY_TEST_DATABASE_URL`, or else a testcontainer, which needs a Docker
daemon — and one migrated schema per test.

A test that needs that database begins with:

```rust
if skip_without_database().await {
    return;
}
```

Where there is none, the test then goes unrun instead of failing: the harness
still lists it as passed, and stderr says why, once per run and once per test.
`OXPLOY_TEST_REQUIRE_DATABASE` makes it a failure instead.

A schema does not outlive its test. `janitor` owns every schema from before it exists until
after it is dropped, through one session that carries the schema's name as its
`application_name`. The thread that made a schema hands it to the janitor when it ends, which
for libtest is the end of the test, and the thread does not end before the schema is dropped.
What a killed run leaves behind is dropped by the next run, at the first call of
`shared_database_url` in a process. A schema a live process still uses is never dropped: one
whose name a session still carries, or whose process is running, stays. It all happens in the
database the URL names, so a run given a URL that ends in `/postgres` uses that database.

`fixtures` holds request bodies; `helpers` sends requests to an `axum::Router`.
