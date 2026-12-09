# collab-diff

The conformance gate of `crates/collab-server`, the Rust co-editing server,
against `packages/collab`, the JavaScript one.

```sh
npm --prefix tools/collab-diff run build   # cargo build of the server binary
npm --prefix tools/collab-diff run test
```

- `transcripts.test.mjs`: each scenario runs against the JavaScript server
  (in this process, over fake sockets) and the Rust binary (over real
  WebSockets). Every frame each socket receives and the code and reason it
  was closed with must be the same text. The ids the servers draw at random
  are numbered in the order they first appear before comparing.
- `engines.test.mjs`: the JavaScript client engine (`joinCollab` and the toy
  adapters) against the Rust binary: seeded random edits on three editors and
  a viewer while connections break, then the same document everywhere, every
  edit in the log exactly once, a late joiner at the same state, and a saved
  file at its version.

No npm dependencies: Node strips the types of the TypeScript sources itself,
and `loader.mjs` maps their `./x.js` imports to `./x.ts`. `COLLAB_SERVER_BIN`
picks another binary.
