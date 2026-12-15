//! Portable store backups. Record keys are part of the wire format so an
//! import can recreate links and records exactly, including task keys that
//! SurrealDB generated.

use serde::{Deserialize, Serialize};

use crate::project::Project;
use crate::routes::{Message, ThreadStatus};
use crate::task::{EventKind, LinkKind, Task};

/// The only export layout understood by this server.
pub const FORMAT: u32 = 1;

/// A complete store backup, or one project's rows when `GET /export` is
/// scoped by the trusted root header or by `?project=<slug>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Export {
    pub format: u32,
    /// The newest stored timestamp in this export. Using the data watermark
    /// rather than the request time keeps repeated exports byte-identical.
    pub exported_at: i64,
    /// Ordered by project key.
    pub projects: Vec<ProjectExport>,
}

/// Every stored row belonging to one project. Every vector is ordered by its
/// record key (relations by `in_key`, `out_key`, then `kind`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectExport {
    pub project: Project,
    pub tasks: Vec<TaskExport>,
    pub task_events: Vec<TaskEventExport>,
    pub task_links: Vec<TaskLinkExport>,
    pub threads: Vec<ThreadExport>,
    pub messages: Vec<MessageExport>,
    pub cursors: Vec<CursorExport>,
}

impl ProjectExport {
    /// How many rows this project contributes to each store table.
    pub fn counts(&self) -> ImportCounts {
        ImportCounts {
            project: 1,
            task: self.tasks.len() as u64,
            task_event: self.task_events.len() as u64,
            task_link: self.task_links.len() as u64,
            thread: self.threads.len() as u64,
            message: self.messages.len() as u64,
            cursor: self.cursors.len() as u64,
        }
    }
}

/// A task's generated record key plus every public task field. `id` remains
/// the project-scoped short id; `key` is the store record key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskExport {
    pub key: String,
    #[serde(flatten)]
    pub task: Task,
}

/// One history row. `id` is its generated record key and `task` is the task's
/// generated record key, not its public short id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskEventExport {
    pub id: String,
    pub task: String,
    pub at: i64,
    pub actor: String,
    pub kind: EventKind,
    #[serde(default)]
    pub body: String,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub data: serde_json::Value,
}

/// A relation's identity. Relation record keys are generated and are not part
/// of the logical row; both endpoint task keys are preserved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskLinkExport {
    pub in_key: String,
    pub out_key: String,
    pub kind: LinkKind,
}

/// A thread row. Its six-character `id` is also its record key; `task` is
/// the linked task's generated record key rather than its public short id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadExport {
    pub id: String,
    pub project: String,
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    pub participants: Vec<String>,
    pub status: ThreadStatus,
    pub created_by: String,
    pub created: i64,
    pub updated: i64,
}

/// A message row. Its six-character `id` is also its record key.
pub type MessageExport = Message;

/// A read cursor, including its generated record key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CursorExport {
    pub key: String,
    pub project: String,
    pub reader: String,
    pub thread: String,
    pub seen_at: i64,
}

/// `POST /import`: a backup and the two restore controls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportRequest {
    pub export: Export,
    /// Validate the whole restore and report counts, but commit no rows.
    #[serde(default)]
    pub dry_run: bool,
    /// Overwrite records with the same keys instead of refusing a clash.
    #[serde(default)]
    pub replace: bool,
}

/// Row counts for one project, named after the SurrealDB tables.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportCounts {
    pub project: u64,
    pub task: u64,
    pub task_event: u64,
    pub task_link: u64,
    pub thread: u64,
    pub message: u64,
    pub cursor: u64,
}

/// What happened to one project in an import.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectImport {
    pub project: String,
    /// The rows written. A kept project contributes no project row, so its
    /// `project` count is 0.
    pub counts: ImportCounts,
    pub written: bool,
    /// The project record already existed and was kept as it is; its rows
    /// were still imported. `false` and absent from servers that predate it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub project_kept: bool,
}

/// `POST /import`: one result per project, ordered by project key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportResponse {
    pub projects: Vec<ProjectImport>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::project::{Project, ProjectStatus};
    use crate::routes::MessageKind;
    use crate::task::{Kind, Priority, Risk, Stage, Status};

    fn sample() -> Export {
        let task = Task {
            id: "a234".into(),
            project: "project-one".into(),
            slug: Some("portable-task".into()),
            title: "Portable".into(),
            kind: Kind::Feature,
            status: Status::InProgress,
            stage: Some(Stage::Implement),
            priority: Priority::P1,
            risk: Risk::Safe,
            grade: None,
            labels: vec!["api".into()],
            assignee: None,
            parent: None,
            source: None,
            scope: vec!["crates/server".into()],
            body: "Move every row.".into(),
            goal: String::new(),
            plan: String::new(),
            acceptance: String::new(),
            review: String::new(),
            summary: String::new(),
            attempts: 0,
            blocked_reason: None,
            approved: false,
            approved_scope: Vec::new(),
            baseline: Vec::new(),
            created: 1,
            updated: 2,
            version: 1,
        };
        Export {
            format: FORMAT,
            exported_at: 2,
            projects: vec![ProjectExport {
                project: Project {
                    slug: "project-one".into(),
                    name: "Project One".into(),
                    description: String::new(),
                    status: ProjectStatus::Active,
                    remote: None,
                    created: 1,
                    updated: 2,
                },
                tasks: vec![TaskExport {
                    key: "generated-task-key".into(),
                    task,
                }],
                task_events: vec![TaskEventExport {
                    id: "generated-event-key".into(),
                    task: "generated-task-key".into(),
                    at: 2,
                    actor: "orch".into(),
                    kind: EventKind::Created,
                    body: String::new(),
                    data: serde_json::Value::Null,
                }],
                task_links: vec![TaskLinkExport {
                    in_key: "generated-task-key".into(),
                    out_key: "generated-task-key".into(),
                    kind: LinkKind::Relates,
                }],
                threads: vec![ThreadExport {
                    id: "tabcde".into(),
                    project: "project-one".into(),
                    subject: "Backup".into(),
                    task: Some("generated-task-key".into()),
                    participants: vec!["orch@project-one".into()],
                    status: ThreadStatus::Open,
                    created_by: "orch@project-one".into(),
                    created: 2,
                    updated: 2,
                }],
                messages: vec![MessageExport {
                    id: "mabcde".into(),
                    project: "project-one".into(),
                    thread: "tabcde".into(),
                    from: "orch@project-one".into(),
                    to: String::new(),
                    kind: MessageKind::Note,
                    body: "Saved.".into(),
                    reply_to: None,
                    created: 2,
                }],
                cursors: vec![CursorExport {
                    key: "generated-cursor-key".into(),
                    project: "project-one".into(),
                    reader: "orch@project-one".into(),
                    thread: "tabcde".into(),
                    seen_at: 2,
                }],
            }],
        }
    }

    #[test]
    fn export_and_import_bodies_round_trip_with_plain_record_keys() {
        let export = sample();
        let json = serde_json::to_value(&export).unwrap();
        assert_eq!(json["projects"][0]["tasks"][0]["key"], "generated-task-key");
        assert_eq!(json["projects"][0]["tasks"][0]["id"], "a234");
        assert_eq!(json["projects"][0]["tasks"][0]["slug"], "portable-task");
        assert_eq!(
            json["projects"][0]["task_events"][0]["task"],
            "generated-task-key"
        );
        assert_eq!(
            serde_json::from_value::<Export>(json.clone()).unwrap(),
            export
        );

        let request = ImportRequest {
            export,
            dry_run: true,
            replace: false,
        };
        assert_eq!(
            serde_json::from_value::<ImportRequest>(
                serde_json::to_value(&request).unwrap()
            )
            .unwrap(),
            request
        );
        let defaults: ImportRequest = serde_json::from_value(json!({
            "export": sample()
        }))
        .unwrap();
        assert!(!defaults.dry_run);
        assert!(!defaults.replace);
    }

    #[test]
    fn project_counts_name_each_table() {
        assert_eq!(
            sample().projects[0].counts(),
            ImportCounts {
                project: 1,
                task: 1,
                task_event: 1,
                task_link: 1,
                thread: 1,
                message: 1,
                cursor: 1,
            }
        );
    }
}
