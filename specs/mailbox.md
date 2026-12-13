# Mailbox

Built: `specdev msg` over the server's mail routes, stored in SurrealDB. Usage is in `docs/commands.md` (Mailbox) and the rules are in `docs/server.md` (Mailbox).

- **Model:** email-like. Addresses are `name@project` (a bare name is local), conversations are threads with participants, and messages have a kind (prompt, report, question, answer, note).
- **Rights:** `orch` reads and writes every thread of its project and closes them; any other name sees only the threads it is in.
- **Delivery:** pull only. Per-reader seen cursors, and `msg inbox --wait` long-polls.
- **Limits:** body 2,000 characters, subject 200.
- **Next:** a global `assistant` address and retry-safe sends (`specs/assistant.md`).
