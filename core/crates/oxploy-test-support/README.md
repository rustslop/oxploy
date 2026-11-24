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

`fixtures` holds request bodies; `helpers` sends requests to an `axum::Router`.
