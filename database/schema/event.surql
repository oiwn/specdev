-- Telemetry events: the JSONL files in $SPECDEV_HOME/logs/ are the source,
-- and this table is their copy. specdev-server loads new lines in the
-- background and `specdev events reindex` rebuilds the table from the files,
-- so dropping it loses nothing. Applied with `surrealkit sync` from the
-- repository root (docs/server.md); the server never changes the schema.
--
-- One record per event, keyed by the envelope's `id` (time-ordered), holding
-- the envelope's fields as the line has them: a query reads `kind`, `ms`,
-- `outcome` or `data` directly. Schemaless on purpose: the envelope grows
-- (its `v` says which version a record is) and `data` differs per kind.
-- Lines from before the envelope have no `id` and are never loaded. An `id`
-- starts with digits, so a plain `SELECT id` spells it between backticks;
-- `record::id(id)` gives it as it is written.

DEFINE TABLE OVERWRITE event SCHEMALESS;

DEFINE INDEX OVERWRITE event_by_kind_at ON event FIELDS kind, `at`;
DEFINE INDEX OVERWRITE event_by_request ON event FIELDS request;

-- How far each JSONL file has been read, in bytes from its start. The file's
-- name is the record's key; the offset is written in the same transaction as
-- the lines it covers, so the two never disagree. Only files that exist have
-- a record. Schemaless like `event`: the reader may create it before
-- `surrealkit sync` runs, and SurrealDB 4 refuses to turn a table with rows
-- into SCHEMAFULL without a migration clause.

DEFINE TABLE OVERWRITE event_offset SCHEMALESS;
