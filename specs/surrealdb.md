# SurrealDB 4

Research notes, 2026-11-10. These apply to whichever process owns storage: the parked 0028 or the service decided in 0039. Facts come from SurrealDB's own pages unless marked as third-party.

## Release

- 4.0 GA on 2026-11-03. crates.io has `surrealdb` 4.0.1 and `surrealkv` 1.3.0. The 0022 probe already built against 4.0.0.
- License is still BSL 1.1 for the core; review the notices before shipping.
- Rust SDK features: allocation-tracking, allocator, arbitrary, cjk, default, http, jwks, kv-mem, kv-surrealkv, native-tls, parse, protocol-grpc, protocol-http, protocol-ws, regex-unicode, rustls, scripting, unstable.

## What changed

- SurrealKV is the only on-disk engine: server, embedded SDK, and browser. RocksDB and IndexedDB were removed. Our plan already uses embedded SurrealKV.
- Query core rebuilt, with more than 240 fixes that 3.x did not get. This is the main reason to start on 4.
- Compatibility level 4: new databases start at level 4. Schema changes on a populated SCHEMAFULL table may need `MIGRATE EXISTING ROWS`.
- Indexes: one `DEFINE INDEX` takes at most one index kind. Full-text (BM25), HNSW, and DiskANN indexes need a rebuild after upgrading from 3.x.
- Search in one query: BM25 full-text, vector (HNSW, DiskANN), and graph traversal combine in one SELECT; hybrid BM25 + HNSW results fuse with RRF.
- Wire protocols: PostgreSQL and MySQL compatibility; MongoDB driver code through mql.js.
- SurrealDB Earth: a new serverless hosted offering on Cloudflare.
- New data types (third-party report, not verified in official docs): sized integers (`u8`, `i32`, `u64`, ...), `f32`, `date`, `time`, `interval`, `bigdecimal`.

## Rust SDK behavior

- A transaction dropped without commit now rolls back.
- Some parameter names are now reserved (protected).
- A 3.x SDK refuses a 4.x server.
- MSRV is 1.95; the local toolchain is 1.99.
- Two SurrealKV environment variables reportedly do nothing in 4.0 (third-party). Recheck how the block cache and memtable sizes are set before relying on them.

## Upgrading 3.x data

A 3.x datastore opens without export, but community reports say the SurrealKV 3 to 4 on-disk upgrade is one-way and fragile. It doesn't affect us: we start fresh, and all stored data is a rebuildable cache.

## Unchanged

- Default block cache and memtable sizes still scale with host RAM (2.2 GB RSS measured in 0022). Explicit 64 MiB cache and 16 MiB memtable gave 87 MB; keep explicit limits.
- No in-process Agent Memory library was found; the hosted Agent Memory product stays out of scope. Our own memory layer (service track, "evidence memory") is still the path.
- A security fix, RUSTSEC-2026-0454, is cited by a community PR as fixed by the 4.0 upgrade (unverified).

## Implications

- Storage work: pin `surrealdb = "=4.0.1"` with default features off plus `kv-surrealkv`; create databases at compatibility level 4; bootstrap with `DEFINE TABLE ... IF NOT EXISTS`; drop and rebuild on schema mismatch instead of migrating.
- Re-measure binary size with 4.0.1. 0022 measured roughly 106 MB for the stripped combined binary, before the model code was added.
- Code and spec search and memory (service track units) can use one-query full-text, vector, and graph search instead of a separate search engine.
- The cloud backend idea in `ideas.md` can use SurrealDB Earth or the remote SDK features (`protocol-ws`, `protocol-http`); check their binary size against embedded-only.

## Sources

- [SurrealDB 4 overview](https://surrealdb.com/4)
- [Release notes](https://surrealdb.com/releases)
- [3.x to 4.0 migration guide](https://surrealdb.com/docs/build/migrating/from-old-surrealdb-versions/3x-to-4x)
- [SurrealDB 4 announcement](https://surrealdb.com/blog/surrealdb-4-the-database-and-memory-for-every-agent)
- [Agent memory in one SurrealQL query](https://surrealdb.com/blog/agent-memory-in-one-surrealql-query-vectors-graph-text)
- [Hybrid search and reranking](https://surrealdb.com/learn/ai/hybrid-search-reranking)
- Third-party: [surform 4.0 port](https://github.com/jquesada2016/surform/issues/115), [memcastle upgrade](https://github.com/memcastle/memcastle/issues/368), [surreal-memory-server PR](https://github.com/Prometheus-AGS/surreal-memory-server/pull/53), [people-centered-healthcare PR](https://github.com/carapai/people-centered-healthcare/pull/359)
