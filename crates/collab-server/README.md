# collab-server

The co-editing server of `@seuoffice/collab` in Rust. One server orders every
edit of a document; the clients are the JavaScript engine of
`@seuoffice/collab/client` and its editor adapters, unchanged. A host can run
this crate where it ran the Node server: the protocol (`p: 1`), the decisions
and the store contract are the same, and what a client receives is the same
text byte for byte.

## What it holds

| Module           | What                                                                                                                                                             | Ported from                                          |
| ---------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------- |
| `json`           | `JSON.parse` and `JSON.stringify` as the JavaScript server applies them to `ops` and selections: key order, numbers, lone surrogates                             | the language                                         |
| `wire`           | The client frame parser (the boundary), the server frames written key by key, the selection budget                                                               | `src/wire.ts`, `src/limits.ts`                       |
| `decide`         | `decide_hello`, `decide_submit`: pure decisions                                                                                                                  | `src/server/decide.ts`                               |
| `store`          | The `CollabStore` trait a host implements over its database, and `MemoryStore`                                                                                   | `src/server/store.ts` (`CollabStore`, `memoryStore`) |
| `store_contract` | The store contract as cases a host runs against its own store                                                                                                    | `src/conformance/store-contract.ts` (without HWP)    |
| `server`         | `CollabServer`: one queue per document, seeding, joins and resumes, catch-up, presence, fingerprints, idle epochs, `reset`, `close`                              | `src/server/server.ts` (`createServerCore`)          |
| `websocket`      | With the `websocket` feature (default): an axum router and an `AuthHook` trait that decides the `Principal` of each upgrade request                              | new                                                  |
| binary           | `seuoffice-collab-server --dev-query-auth`: a memory store behind the router, the principal read from the query string. For development and the conformance gate | new                                                  |

Paths are under `packages/collab`.

## Embedding it

```rust
use collab_server::websocket::{AuthHook, router};
use collab_server::{CollabServer, Limits, Principal};

struct Sessions; // the host's session check

impl AuthHook for Sessions {
    async fn authenticate(&self, request: &axum::http::request::Parts) -> Option<Principal> {
        // Decide the document and the user from the host's own session, never
        // from what the page asks for. None answers 401.
        todo!()
    }
}

let server = CollabServer::new(my_store, Limits::default());
let app = axum::Router::new().nest_service("/collab", router(server.clone(), Sessions));
```

- `CollabServer::new` takes a `CollabStore` and `Limits` (the defaults of the
  JavaScript server: 8 MiB changes, 50 MiB bases, catch-up pages of 200, 10
  minutes before an idle saved epoch ends, 30 s to seed, 256 frames and 32 MiB
  queued per socket). Call it inside a Tokio runtime.
- `server.reset(document_id)` after the stored file changed outside
  co-editing; `server.close()` on shutdown.
- Without the `websocket` feature, a host adapts its own sockets: implement
  `ServerSocket` (`send`, `close`, both non-blocking), call
  `server.accept(socket, principal)` and hand the returned `Connection` every
  frame (`on_message`) and the close (`on_close`).
- A store must keep the contract in the `CollabStore` documentation; run
  `store_contract::run` against it, with `reopen` when several server
  processes share it.

## How it matches the JavaScript server

The JavaScript server runs on one thread, so everything it does between two
awaits happens at once. Here each document's state sits behind one lock held
for exactly those stretches and never across a store call, and each document
has one queue of work that runs in order, as the promise chain does. A frame
handler called on the host's socket task therefore sees the states the
JavaScript event handler would: size limits and the selection bypass are
checked before a frame is queued, and a selection is relayed at most every
100 ms per socket.

Ops are re-written as `JSON.stringify` writes them: integer keys first, a key
given twice keeps its first place and last value, `1.0` is `1`, `1e21` is
`1e+21`, `-0` is `0`, and a lone surrogate (`"\ud800"`) comes back as the
same escape.

Known differences, all at inputs no client of the engine sends:

- Arrays and objects nested deeper than 4096 levels are refused as
  `bad_frame`. JavaScript reads any depth and fails later, on writing them,
  at a depth that depends on its stack.
- An id field (client, epoch, format name, fingerprint) holding a lone
  surrogate is refused as `bad_frame`; JavaScript would take it. `ops` and
  selections keep lone surrogates exactly.
- The history server (`createHistoryServer`: export, restore, selective
  undo, HWP replay admission and checkpoints) is not ported. A document that
  needs it is served by the Node server.

## Tests

- `cargo test -p collab-server`: the scenarios of `tests/server.test.ts` on
  a paused clock, the frame parser and writer, the JSON layer, the store
  contract against `MemoryStore`, and the axum adapter over real sockets.
- `tools/collab-diff`: the same scenarios against the JavaScript server and
  this server's binary, every frame compared byte for byte, and the
  JavaScript client engine making seeded random edits against the binary
  while its connections break.
