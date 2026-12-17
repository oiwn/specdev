//! `specdev events`: the telemetry events in the task store, through
//! `specdev-server`. The table is a copy of the JSONL files in
//! `~/.specdev/logs/`: the server loads their new lines in the background,
//! and `reindex` rebuilds the table from them.

use std::time::Duration;

use clap::Subcommand;
use serde::Serialize;
use specdev_api::routes::{EVENTS_REINDEX, Reindex};

use crate::Error;
use crate::output::{self, Format, Report};
use crate::service::Client;

/// A rebuild reads every event log: give it longer than a usual call.
const REINDEX_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Subcommand, Debug, PartialEq)]
pub enum EventsCommands {
    /// Rebuild the event table from the JSONL files in ~/.specdev/logs/
    Reindex,
}

pub fn run(command: EventsCommands, format: Format) -> Result<(), Error> {
    match command {
        EventsCommands::Reindex => {
            let client = Client::from_env()?.with_timeout(REINDEX_TIMEOUT);
            let report: Reindex =
                client.post(EVENTS_REINDEX, &serde_json::Value::Null)?;
            output::emit(&ReindexReport(report), format)
        }
    }
}

/// `reindex`: what was read, in one line.
#[derive(Serialize)]
#[serde(transparent)]
struct ReindexReport(Reindex);

impl Report for ReindexReport {
    fn text(&self) -> String {
        let Reindex {
            files,
            events,
            skipped,
            failed,
            ms,
        } = self.0;
        let mut line = format!(
            "reindexed {} from {} in {ms} ms",
            count(events, "event"),
            count(files, "file")
        );
        if skipped > 0 || failed > 0 {
            line.push_str(&format!("; {skipped} skipped, {failed} failed"));
        }
        line
    }
}

/// `<n> <noun>`, plural when `n` isn't 1.
fn count(n: u64, noun: &str) -> String {
    if n == 1 {
        format!("{n} {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report() -> Reindex {
        Reindex {
            files: 2,
            events: 3,
            skipped: 1944,
            failed: 0,
            ms: 340,
        }
    }

    #[test]
    fn reindex_prints_what_was_read_in_each_format() {
        let full = ReindexReport(report());
        assert_eq!(
            full.text(),
            "reindexed 3 events from 2 files in 340 ms; 1944 skipped, 0 failed"
        );
        let json: serde_json::Value =
            serde_json::from_str(&output::render(&full, Format::Json).unwrap())
                .unwrap();
        assert_eq!(json["events"], 3);
        assert_eq!(json["skipped"], 1944);
        let toon = output::render(&full, Format::Toon).unwrap();
        assert!(toon.contains("events: 3"), "{toon}");

        // Nothing passed over: no tail. One file: no plural.
        let clean = ReindexReport(Reindex {
            files: 1,
            events: 1,
            skipped: 0,
            failed: 0,
            ms: 12,
        });
        assert_eq!(clean.text(), "reindexed 1 event from 1 file in 12 ms");
    }

    /// The body the server sends for a rebuild
    /// (`crates/server/src/http.rs` pins the same literal).
    #[test]
    fn the_server_s_rebuild_is_read_as_it_is_sent() {
        let sent = json!({
            "files": 2, "events": 3, "skipped": 1944, "failed": 0, "ms": 340
        });
        let read: Reindex = serde_json::from_value(sent.clone()).unwrap();
        assert_eq!(read, report());
        assert_eq!(serde_json::to_value(read).unwrap(), sent);
    }
}
