-- The agents' mailbox: threads, their messages, one read cursor per reader
-- and thread, and the audit log. Applied with `surrealkit sync` from the
-- repository root (docs/server.md); the server never changes the schema.
--
-- Ids are the record keys: six characters, a kind prefix plus five base32
-- (`t…` for a thread, `m…` for a message). SurrealDB refuses a second record
-- under a key that exists, so a taken id is an error the server retries.
-- Times are milliseconds since the Unix epoch, strictly increasing, so they
-- also order records and serve as the cursors. Fields named after SurrealQL
-- keywords (`from`, `to`, `at`, `record`) are escaped where they are used.

DEFINE TABLE OVERWRITE thread SCHEMAFULL;

DEFINE FIELD OVERWRITE project ON thread TYPE string;
DEFINE FIELD OVERWRITE subject ON thread TYPE string
	ASSERT string::len($value) > 0;
DEFINE FIELD OVERWRITE task ON thread TYPE option<string>;
DEFINE FIELD OVERWRITE participants ON thread TYPE array<string>
	ASSERT array::len($value) > 0;
DEFINE FIELD OVERWRITE status ON thread TYPE string
	ASSERT $value INSIDE ['open', 'closed'];
DEFINE FIELD OVERWRITE created_by ON thread TYPE string;
DEFINE FIELD OVERWRITE created ON thread TYPE int;
DEFINE FIELD OVERWRITE updated ON thread TYPE int;

DEFINE INDEX OVERWRITE thread_by_project ON thread FIELDS project;

DEFINE TABLE OVERWRITE message SCHEMAFULL;

DEFINE FIELD OVERWRITE project ON message TYPE string;
DEFINE FIELD OVERWRITE thread ON message TYPE string;
DEFINE FIELD OVERWRITE `from` ON message TYPE string;
DEFINE FIELD OVERWRITE `to` ON message TYPE string;
DEFINE FIELD OVERWRITE kind ON message TYPE string
	ASSERT $value INSIDE ['prompt', 'report', 'question', 'answer', 'note'];
DEFINE FIELD OVERWRITE body ON message TYPE string
	ASSERT string::len($value) > 0 AND string::len($value) <= 2000;
DEFINE FIELD OVERWRITE reply_to ON message TYPE option<string>;
DEFINE FIELD OVERWRITE created ON message TYPE int;

DEFINE INDEX OVERWRITE message_by_thread_created ON message FIELDS thread, created;

DEFINE TABLE OVERWRITE cursor SCHEMAFULL;

DEFINE FIELD OVERWRITE project ON cursor TYPE string;
DEFINE FIELD OVERWRITE reader ON cursor TYPE string;
DEFINE FIELD OVERWRITE thread ON cursor TYPE string;
DEFINE FIELD OVERWRITE seen_at ON cursor TYPE int;

DEFINE INDEX OVERWRITE cursor_by_reader_thread ON cursor FIELDS reader, thread UNIQUE;

DEFINE TABLE OVERWRITE audit SCHEMAFULL;

DEFINE FIELD OVERWRITE project ON audit TYPE string;
DEFINE FIELD OVERWRITE `at` ON audit TYPE int;
DEFINE FIELD OVERWRITE actor ON audit TYPE string;
DEFINE FIELD OVERWRITE op ON audit TYPE string;
DEFINE FIELD OVERWRITE `record` ON audit TYPE string;
DEFINE FIELD OVERWRITE version_before ON audit TYPE option<int>;
DEFINE FIELD OVERWRITE version_after ON audit TYPE option<int>;
DEFINE FIELD OVERWRITE changed ON audit TYPE array<string>;

DEFINE INDEX OVERWRITE audit_by_record ON audit FIELDS `record`, `at`;
