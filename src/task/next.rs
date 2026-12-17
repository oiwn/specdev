//! `specdev task next`: which ready tasks can start together. The plan is
//! computed here from the task list, each ready task's links, and the files
//! each open task plans to change (synced first), so it is a pure function
//! of three snapshots and is tested as one.

use std::collections::{BTreeMap, HashSet};

use serde::Serialize;
use serde::ser::Serializer;
use specdev_api::routes;
use specdev_api::task::{Link, LinkKind, Priority, Status, Task, TaskList};

use crate::Error;
use crate::config::Config;
use crate::output::{self, Format, Report};
use crate::service::Client;

use super::files::{self, Repo};

/// What `task next` suggests; every task in it is a ready task of the
/// project, except `in_progress`.
#[derive(Debug)]
pub(crate) struct Plan<'a> {
    /// The tasks in progress now. Nothing in `now` shares a file with them.
    pub in_progress: Vec<&'a Task>,
    /// Ready tasks that can start together: none of them shares a file with
    /// another, and none waits on a link.
    pub now: Vec<&'a Task>,
    /// Ready tasks to start once those are done, each with why it can't
    /// join them.
    pub later: Vec<(&'a Task, String)>,
    /// Ready tasks whose `depends` links point at tasks that aren't done,
    /// with those tasks.
    pub waiting: Vec<(&'a Task, Vec<String>)>,
    /// Ready tasks sharing a file with a task in progress: the shared path
    /// and that task's id.
    pub overlapping: Vec<(&'a Task, &'a str, &'a str)>,
}

/// Group the ready tasks. A task whose `depends` links point at tasks that
/// aren't done waits for them; one whose files overlap a task in progress
/// is set aside for as long as that task runs; the rest are taken in
/// priority order (ties keep the list order) and join the set that can
/// start together unless they share a file with a member of it, or the
/// project's `[pipeline] max_in_progress` (0 = unlimited) leaves no slot.
pub(crate) fn plan<'a>(
    tasks: &'a [Task],
    files: &'a BTreeMap<String, Vec<String>>,
    links: &BTreeMap<String, Vec<Link>>,
    max_in_progress: u32,
) -> Plan<'a> {
    let files_of = |task: &Task| -> &[String] {
        files.get(&task.id).map_or(&[][..], Vec::as_slice)
    };
    let mut plan = Plan {
        in_progress: tasks
            .iter()
            .filter(|task| task.status == Status::InProgress)
            .collect(),
        now: Vec::new(),
        later: Vec::new(),
        waiting: Vec::new(),
        overlapping: Vec::new(),
    };
    let mut candidates = Vec::new();
    for task in tasks.iter().filter(|task| task.status == Status::Ready) {
        let mut waits = Vec::new();
        for link in links.get(&task.id).into_iter().flatten() {
            let done = tasks
                .iter()
                .any(|other| other.id == link.to && other.status == Status::Done);
            if link.kind == LinkKind::Depends
                && link.from == task.id
                && !done
                && !waits.contains(&link.to)
            {
                waits.push(link.to.clone());
            }
        }
        if !waits.is_empty() {
            plan.waiting.push((task, waits));
            continue;
        }
        let mut overlaps = false;
        for other in &plan.in_progress {
            if let Some(path) = shared(files_of(task), files_of(other)) {
                plan.overlapping.push((task, path, &other.id));
                overlaps = true;
            }
        }
        if !overlaps {
            candidates.push(task);
        }
    }

    candidates.sort_by_key(|task| rank(task.priority));
    let slots = (max_in_progress > 0)
        .then(|| (max_in_progress as usize).saturating_sub(plan.in_progress.len()));
    for task in candidates {
        let blocker = plan.now.iter().find_map(|other| {
            shared(files_of(task), files_of(other)).map(|path| (path, other))
        });
        if let Some((path, other)) = blocker {
            plan.later
                .push((task, format!("shares {path} with {}", other.id)));
        } else if slots.is_some_and(|slots| plan.now.len() >= slots) {
            plan.later
                .push((task, format!("max_in_progress is {max_in_progress}")));
        } else {
            plan.now.push(task);
        }
    }
    plan
}

/// The first path (both sets are sorted) that `a` and `b` share.
fn shared<'a>(a: &'a [String], b: &[String]) -> Option<&'a str> {
    let b: HashSet<&str> = b.iter().map(String::as_str).collect();
    a.iter().map(String::as_str).find(|path| b.contains(path))
}

/// Priorities in scheduling order: `p0` first.
fn rank(priority: Priority) -> u8 {
    priority as u8
}

/// `task next`: read the tasks and the ready tasks' links, sync every open
/// task's files, and print the plan.
pub(super) fn next(client: &Client, format: Format) -> Result<(), Error> {
    let list: TaskList = client.get(routes::TASKS)?;
    let mut links = BTreeMap::new();
    for task in list
        .tasks
        .iter()
        .filter(|task| task.status == Status::Ready)
    {
        // Only the links are needed; the task itself came with the list.
        let path = format!("{}?fields=id", routes::TASK.replace("{id}", &task.id));
        let view: Links = client.get(&path)?;
        links.insert(task.id.clone(), view.links);
    }
    let root = crate::trust::project_root()?;
    let config = Config::load(&root)?;
    let files = files::sync_open(client, &Repo::list(&root), &list.tasks);
    let plan = plan(&list.tasks, &files, &links, config.pipeline.max_in_progress);
    output::emit(&NextReport { plan }, format)
}

/// The links of one task, from a `GET /tasks/{id}?fields=id` reply.
#[derive(serde::Deserialize)]
struct Links {
    links: Vec<Link>,
}

/// `next`: the plan, as text for the orchestrator or as structured output.
struct NextReport<'a> {
    plan: Plan<'a>,
}

/// What the structured output says about a suggested task: enough to pick
/// one; `task show` has the rest.
#[derive(Serialize)]
struct Brief<'a> {
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    slug: Option<&'a str>,
    title: &'a str,
    priority: Priority,
}

impl<'a> From<&'a Task> for Brief<'a> {
    fn from(task: &'a Task) -> Self {
        Self {
            id: &task.id,
            slug: task.slug.as_deref(),
            title: &task.title,
            priority: task.priority,
        }
    }
}

#[derive(Serialize)]
struct Running<'a> {
    id: &'a str,
    /// The agent that started the task, when one did.
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<&'a str>,
}

#[derive(Serialize)]
struct After<'a> {
    #[serde(flatten)]
    task: Brief<'a>,
    because: String,
}

#[derive(Serialize)]
struct Waiting<'a> {
    #[serde(flatten)]
    task: Brief<'a>,
    waits_for: Vec<String>,
}

#[derive(Serialize)]
struct Overlap<'a> {
    #[serde(flatten)]
    task: Brief<'a>,
    shares: &'a str,
    with: &'a str,
}

/// The structured shape: every task a short record, so a suggestion stays
/// as short as the text.
#[derive(Serialize)]
struct Shape<'a> {
    in_progress: Vec<Running<'a>>,
    can_start: Vec<Brief<'a>>,
    after: Vec<After<'a>>,
    waits: Vec<Waiting<'a>>,
    overlaps: Vec<Overlap<'a>>,
}

impl Serialize for NextReport<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let plan = &self.plan;
        Shape {
            in_progress: plan
                .in_progress
                .iter()
                .map(|task| Running {
                    id: &task.id,
                    owner: task.assignee.as_deref(),
                })
                .collect(),
            can_start: plan.now.iter().map(|&task| Brief::from(task)).collect(),
            after: plan
                .later
                .iter()
                .map(|(task, because)| After {
                    task: Brief::from(*task),
                    because: because.clone(),
                })
                .collect(),
            waits: plan
                .waiting
                .iter()
                .map(|(task, waits_for)| Waiting {
                    task: Brief::from(*task),
                    waits_for: waits_for.clone(),
                })
                .collect(),
            overlaps: plan
                .overlapping
                .iter()
                .map(|(task, shares, with)| Overlap {
                    task: Brief::from(*task),
                    shares,
                    with,
                })
                .collect(),
        }
        .serialize(serializer)
    }
}

impl Report for NextReport<'_> {
    fn text(&self) -> String {
        let plan = &self.plan;
        let ids = |tasks: &[&Task]| -> Vec<String> {
            tasks.iter().map(|task| task.id.clone()).collect()
        };
        let mut lines = Vec::new();
        if !plan.in_progress.is_empty() {
            let running: Vec<String> = plan
                .in_progress
                .iter()
                .map(|task| match &task.assignee {
                    Some(owner) => format!("{} ({owner})", task.id),
                    None => task.id.clone(),
                })
                .collect();
            lines.push(format!("in progress: {}", running.join(", ")));
        }
        if plan.is_empty() {
            lines.push("no ready tasks".into());
            return lines.join("\n");
        }
        if !plan.now.is_empty() {
            lines
                .push(format!("can start together: {}", ids(&plan.now).join(", ")));
        }
        if !plan.later.is_empty() {
            let later: Vec<String> = plan
                .later
                .iter()
                .map(|(task, why)| format!("{} ({why})", task.id))
                .collect();
            lines.push(format!("after them: {}", later.join(", ")));
        }
        for (task, waits) in &plan.waiting {
            lines.push(format!("{} waits for {}", task.id, waits.join(", ")));
        }
        for (task, path, other) in &plan.overlapping {
            lines.push(format!(
                "{} shares {path} with {other} (in progress)",
                task.id
            ));
        }
        lines.join("\n")
    }
}

impl Plan<'_> {
    fn is_empty(&self) -> bool {
        self.now.is_empty()
            && self.later.is_empty()
            && self.waiting.is_empty()
            && self.overlapping.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn task(id: &str, status: Status, priority: Priority) -> Task {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "project": "p",
            "title": format!("Task {id}"),
            "kind": "feature",
            "status": status,
            "priority": priority,
            "risk": "safe",
            "labels": [],
            "scope": [],
            "body": "",
            "goal": "",
            "plan": "",
            "acceptance": "",
            "review": "",
            "approved_scope": [],
            "baseline": [],
            "created": 1,
            "updated": 2,
            "version": 3,
        }))
        .unwrap()
    }

    /// A project with one task in progress and five ready ones.
    type Files = BTreeMap<String, Vec<String>>;
    type Links = BTreeMap<String, Vec<Link>>;
    fn project() -> (Vec<Task>, Files, Links) {
        let mut running = task("a100", Status::InProgress, Priority::P2);
        running.assignee = Some("worker-1".into());
        let tasks = vec![
            running,
            task("a101", Status::Ready, Priority::P2),
            task("a102", Status::Ready, Priority::P0),
            task("a103", Status::Ready, Priority::P2),
            task("a104", Status::Ready, Priority::P1),
            task("a105", Status::Draft, Priority::P0),
            task("a106", Status::Done, Priority::P0),
        ];
        let files: BTreeMap<String, Vec<String>> = [
            ("a100", strings(&["src/search.rs"])),
            ("a101", strings(&["src/a.rs", "src/shared.rs"])),
            ("a102", strings(&["docs/x.md"])),
            ("a103", strings(&["src/search.rs", "src/new.rs"])),
            ("a104", strings(&["src/b.rs"])),
        ]
        .into_iter()
        .map(|(id, files)| (id.to_string(), files))
        .collect();
        let links: BTreeMap<String, Vec<Link>> = [(
            "a101".to_string(),
            vec![Link {
                from: "a101".into(),
                to: "a106".into(),
                kind: LinkKind::Depends,
            }],
        )]
        .into_iter()
        .collect();
        (tasks, files, links)
    }

    fn ready(tasks: &[&Task]) -> Vec<String> {
        tasks.iter().map(|task| task.id.clone()).collect()
    }

    #[test]
    fn ready_tasks_group_by_shared_files_in_priority_order() {
        let (tasks, files, links) = project();
        let result = plan(&tasks, &files, &links, 0);

        // a101's dependency is done, so it is a candidate; a102 (p0) and
        // a104 (p1) come before the p2 tasks, and none of the three shares
        // a file. a103 overlaps the task in progress.
        assert_eq!(ready(&result.now), ["a102", "a104", "a101"]);
        // a105 is a draft and a106 is done: neither is suggested.
        assert!(result.later.is_empty(), "{:?}", result.later);
        assert_eq!(ready(&result.in_progress), ["a100"]);
        assert_eq!(result.overlapping, [(&tasks[3], "src/search.rs", "a100")]);
        assert!(result.waiting.is_empty());
    }

    #[test]
    fn a_task_sharing_a_file_with_the_set_waits_until_it_finishes() {
        let (mut tasks, mut files, links) = project();
        // a105 is now a ready task sharing src/shared.rs with a101.
        tasks[5] = task("a105", Status::Ready, Priority::P0);
        files.insert("a105".into(), strings(&["src/shared.rs"]));
        let result = plan(&tasks, &files, &links, 0);
        // Same priority as a102, so the list order decides between them.
        assert_eq!(ready(&result.now), ["a102", "a105", "a104"]);
        assert_eq!(
            result.later,
            [(&tasks[1], "shares src/shared.rs with a105".to_string())]
        );
    }

    #[test]
    fn a_dependency_on_an_open_task_holds_the_task_back() {
        let (tasks, files, mut links) = project();
        links.insert(
            "a102".into(),
            vec![
                Link {
                    from: "a102".into(),
                    to: "a105".into(),
                    kind: LinkKind::Depends,
                },
                // A missing task is not done either; listed once.
                Link {
                    from: "a102".into(),
                    to: "zz99".into(),
                    kind: LinkKind::Depends,
                },
                Link {
                    from: "a102".into(),
                    to: "zz99".into(),
                    kind: LinkKind::Depends,
                },
                // Links of other kinds, or pointing the other way, don't
                // hold a102 back.
                Link {
                    from: "a102".into(),
                    to: "a101".into(),
                    kind: LinkKind::Relates,
                },
                Link {
                    from: "a103".into(),
                    to: "a102".into(),
                    kind: LinkKind::Depends,
                },
            ],
        );
        let result = plan(&tasks, &files, &links, 0);
        assert_eq!(result.waiting, [(&tasks[2], strings(&["a105", "zz99"]))]);
        assert_eq!(ready(&result.now), ["a104", "a101"]);
    }

    #[test]
    fn the_in_progress_limit_caps_what_can_start_together() {
        let (tasks, files, links) = project();
        // One slot left beside the task in progress: the highest priority
        // task takes it, and the rest follow with the limit as the reason.
        let result = plan(&tasks, &files, &links, 2);
        assert_eq!(ready(&result.now), ["a102"]);
        assert_eq!(
            result.later,
            [
                (&tasks[4], "max_in_progress is 2".to_string()),
                (&tasks[1], "max_in_progress is 2".to_string()),
            ]
        );
        // No slot left: nothing can start now.
        let result = plan(&tasks, &files, &links, 1);
        assert!(result.now.is_empty());
        assert_eq!(result.later.len(), 3);
        assert_eq!(plan(&tasks, &files, &links, 0).now.len(), 3);
    }

    #[test]
    fn text_and_json_name_the_sets_and_their_reasons() {
        let (mut tasks, mut files, mut links) = project();
        let extra = task("a105", Status::Ready, Priority::P2);
        tasks[5] = extra;
        files.insert("a105".into(), strings(&["src/a.rs"]));
        links.insert(
            "a102".into(),
            vec![Link {
                from: "a102".into(),
                to: "a105".into(),
                kind: LinkKind::Depends,
            }],
        );
        let result = plan(&tasks, &files, &links, 0);
        let report = NextReport { plan: result };
        assert_eq!(
            report.text(),
            "in progress: a100 (worker-1)\n\
             can start together: a104, a101\n\
             after them: a105 (shares src/a.rs with a101)\n\
             a102 waits for a105\n\
             a103 shares src/search.rs with a100 (in progress)"
        );
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(
            json["in_progress"],
            serde_json::json!([{"id": "a100", "owner": "worker-1"}])
        );
        let ids = |key: &str| -> Vec<serde_json::Value> {
            json[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| entry["id"].clone())
                .collect()
        };
        assert_eq!(
            ids("can_start"),
            [serde_json::json!("a104"), serde_json::json!("a101")]
        );
        // Each entry is a short record, not the whole task: enough to pick
        // one, and no slug until the task has one.
        assert_eq!(
            json["can_start"][0],
            serde_json::json!({"id": "a104", "title": "Task a104", "priority": "p1"})
        );
        assert_eq!(json["after"][0]["id"], "a105");
        assert_eq!(json["after"][0]["because"], "shares src/a.rs with a101");
        assert_eq!(json["waits"][0]["id"], "a102");
        assert_eq!(json["waits"][0]["waits_for"], serde_json::json!(["a105"]));
        assert_eq!(json["overlaps"][0]["id"], "a103");
        assert_eq!(json["overlaps"][0]["shares"], "src/search.rs");
        assert_eq!(json["overlaps"][0]["with"], "a100");
    }

    #[test]
    fn no_ready_tasks_is_said_so() {
        let (files, links) = (BTreeMap::new(), BTreeMap::new());
        let tasks = [task("a100", Status::InProgress, Priority::P2)];
        let report = NextReport {
            plan: plan(&tasks, &files, &links, 0),
        };
        assert_eq!(report.text(), "in progress: a100\nno ready tasks");
        let tasks = [task("a106", Status::Done, Priority::P2)];
        let report = NextReport {
            plan: plan(&tasks, &files, &links, 0),
        };
        assert_eq!(report.text(), "no ready tasks");
    }
}
