-- Stored project metadata, keyed by a stable slug. Applied with
-- `surrealkit sync` from the repository root (docs/server.md); the server
-- never changes the schema. All access goes through ProjectRepo.
--
-- Tasks and mail keep their project string; it is the slug defined here.
-- Times are milliseconds since the Unix epoch.

DEFINE TABLE OVERWRITE project SCHEMAFULL;

DEFINE FIELD OVERWRITE slug ON project TYPE string
	ASSERT string::len($value) >= 1 AND string::len($value) <= 32
		AND string::matches($value, '^[a-z0-9-]+$')
		AND !string::starts_with($value, '-')
		AND !string::ends_with($value, '-');
DEFINE FIELD OVERWRITE name ON project TYPE string
	ASSERT string::len($value) > 0 AND string::len($value) <= 200;
DEFINE FIELD OVERWRITE description ON project TYPE string
	ASSERT string::len($value) <= 20000;
DEFINE FIELD OVERWRITE status ON project TYPE string
	ASSERT $value INSIDE ['active', 'paused', 'archived'];
DEFINE FIELD OVERWRITE remote ON project TYPE option<string>
	ASSERT $value = NONE OR (string::len($value) > 0 AND string::len($value) <= 2000);
DEFINE FIELD OVERWRITE created ON project TYPE int;
DEFINE FIELD OVERWRITE updated ON project TYPE int;

DEFINE INDEX OVERWRITE project_by_slug ON project FIELDS slug UNIQUE;
