---
name: add-mutation-route
description: Add an endpoint that changes state in Magentos (POST, PUT, PATCH, DELETE), with its idempotency key, change attribution, authorization, operations catalog entry, client call, CLI command, and tests. Use for any new or changed mutation route.
---

# Add a mutation route

Every mutation in Magentos is safe to retry: the caller sends an
`Idempotency-Key`, the first outcome is stored durably, and a repeat replays
it instead of acting twice. Agents are untrusted and their networks are
unreliable, so this is not optional.

Reference: commit `ccbcd6e` (`PATCH /v1/projects/{project_id}`), and the
shape of `update_project` in `crates/server/magentos-storage/src/lib.rs`.

## 1. Contract

The request and response types, and the `validate_*` function, go in
`crates/core/magentos-contracts`. Follow `.claude/skills/add-contract-field`.

## 2. Storage: the command

```rust
const THING_UPDATE_SCOPE: &str = "things.update";

pub async fn update_thing(
    &self,
    thing_id: ThingId,
    request: UpdateThingRequest,
    actor: Option<UserId>,
    idempotency_key: &str,
) -> Result<ThingResponse, StorageError> {
    validate_update_thing(&request).map_err(StorageError::InvalidRequest)?;
    let hash = request_hash(THING_UPDATE_SCOPE, &(thing_id, &request))?;
    self.run_command(THING_UPDATE_SCOPE, idempotency_key, &hash, 200, async |transaction| {
        // lock or write the rows with `&mut **transaction`
        let event = NewEvent::new("thing", thing_id.0, "io.magentos.thing.updated.v1",
            &Audited::new(actor, &response))?;
        Ok(Executed { response, events: vec![event] })
    })
    .await
}
```

- `run_command` opens the transaction with `begin_change`, so the change log
  knows who acted and through which operation. Never open one yourself: clippy
  refuses `pool.begin()`.
- `request_hash` covers every input that changes the outcome (path IDs and
  body). Otherwise a reused key with other input would be replayed silently
  instead of failing with `IdempotencyKeyReused`.
- The scope is `<resources>.<verb>`. The event is
  `io.magentos.<aggregate>.<event>.v1`; the database refuses other names.
- Keep Git, HTTP, and model calls out of the closure. Do them first, and check
  `stored_response` beforehand when that work is costly.
- Return `Executed { response, events }`. The stored response is what a replay
  returns, so put everything the caller needs in it.

## 3. API handler: `crates/server/magentos-api/src/routes/v1/…`

```rust
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(thing_id): Path<ThingId>,
    Actor(actor): Actor,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<UpdateThingRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_update_thing(&request).map_err(ApiError::validation)?;
    Ok(Json(state.store.update_thing(thing_id, request, actor, &idempotency_key).await?))
}
```

- The `IdempotencyKey` extractor makes the header mandatory: always take it.
- No rule in the handler: it extracts, validates with the contract's function,
  and calls the store.
- Register the route in `routes/v1/mod.rs`. Map new `StorageError` variants in
  `src/error.rs`.

## 4. Authorization: `crates/server/magentos-api/src/auth.rs`

Every route is operator-only unless `agent_may_call` lists it. Add the route to
the test `agents_reach_only_their_lease_and_change_routes`: in the agent list
only if an agent must call it, otherwise in the operator-only list. An agent
route must check that the agent holds the lease (`lease_epoch`) or owns the
resource. Runners are untrusted: never give them a repository-wide or
protected-ref capability.

## 5. Operations catalog: `crates/front-ends/magentos-ops`

If an operator triggers the mutation from the CLI, the TUI, or the web console,
add a `Spec` with:
- an `id` in `io.magentos.<resource>.<verb>`;
- a `capability` from `magentos_contracts::capability`, which `GET /v1/me` lists;
- its `danger` (`Safe`, `Confirm`, `Destructive`);
- `intervention: true` if it is an operator stepping in where agents and the
  worker should have managed alone.

Then run `cargo test -p magentos-ops` to regenerate `web/src/gen`, and commit it.

## 6. Client and CLI

- `crates/front-ends/magentos-client/src/client.rs`: a method that ends with
  `self.keyed(request, key)`. Test it in `tests/it/calls.rs`.
- CLI command: an `--idempotency-key` option, defaulting to
  `idempotency_key(args.idempotency_key, "<operation>")`, and the same
  `validate_*` call before sending.
- Web: `newIdempotencyKey("<operation>")` from `web/src/api/idempotency.ts`,
  created once per user intent (in `useState`), not once per click.

## 7. Tests

- Storage (`crates/server/magentos-storage/tests/it/`, a module of its `main.rs`): the effect, a replay with the same
  key (same response, no second `change_log` row), the same key with other
  input (`IdempotencyKeyReused`), not found, and validation.
- If the mutation takes a lease or competes for a row: a concurrency test, with
  two calls racing on the same resource.
- API (`src/routes/tests/`): status codes, a missing `Idempotency-Key`, and
  operator versus agent access.

## 8. Docs

Add the endpoint to `docs/API.md` (method, path, body, response, errors, who may
call it). Update `docs/MCP.md` for an agent tool, and `docs/WEB.md` or
`docs/TUI.md` if a screen offers it.

## Done when

- `cargo xtask check` passes.
- The route is in the auth test's agent list or its operator-only list.
- A replay and a key reuse are both tested.
