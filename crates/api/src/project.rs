//! Project metadata stored in the task store. This is separate from the
//! trusted-root identity in [`trust`](crate::trust): a stored project has a
//! stable slug, lifecycle status, and optional remote.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::task::ParseError;

/// Whether a stored project accepts work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectStatus {
    Active,
    Paused,
    Archived,
}

impl ProjectStatus {
    /// Every accepted wire value, in display order.
    pub const VALUES: &'static [&'static str] = &["active", "paused", "archived"];

    /// The value used in JSON and on the command line.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Archived => "archived",
        }
    }
}

impl fmt::Display for ProjectStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProjectStatus {
    type Err = ParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "active" => Ok(Self::Active),
            "paused" => Ok(Self::Paused),
            "archived" => Ok(Self::Archived),
            _ => Err(ParseError::new(
                "project status",
                value.to_owned(),
                Self::VALUES.join(", "),
            )),
        }
    }
}

/// Longest project name.
pub const MAX_NAME: usize = 200;
/// Longest project description.
pub const MAX_DESCRIPTION: usize = 20_000;
/// Longest upstream remote.
pub const MAX_REMOTE: usize = 2_000;

/// Whether `slug` is 1–32 ASCII lowercase letters, digits, or hyphens and
/// neither starts nor ends with a hyphen.
pub fn valid_slug(slug: &str) -> bool {
    (1..=32).contains(&slug.len())
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && slug.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
        })
}

/// A project as stored in the task store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    /// Stable store key; see [`valid_slug`].
    pub slug: String,
    pub name: String,
    pub description: String,
    pub status: ProjectStatus,
    /// Optional upstream remote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// Milliseconds since the Unix epoch.
    pub created: i64,
    /// Milliseconds since the Unix epoch.
    pub updated: i64,
}

/// Create a stored project. The store assigns its status and timestamps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewProject {
    /// At most 32 characters; see [`valid_slug`].
    pub slug: String,
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
}

/// Editable project metadata. An omitted field stays unchanged; an explicit
/// `remote: null` clears the remote.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ProjectStatus>,
    #[serde(
        default,
        deserialize_with = "deserialize_remote_patch",
        skip_serializing_if = "Option::is_none"
    )]
    pub remote: Option<Option<String>>,
}

/// Preserve the difference between an omitted remote and an explicit `null`.
fn deserialize_remote_patch<'de, D>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::<String>::deserialize(deserializer)?))
}

/// The stored projects matching a list request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectList {
    pub projects: Vec<Project>,
}

/// Rename a stored project: its record and every row that carries its slug
/// move to `to` in one transaction. With `dry_run` the store only counts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenameProject {
    /// The new slug; see [`valid_slug`].
    pub to: String,
    #[serde(default)]
    pub dry_run: bool,
}

/// What a rename moved (or, for a dry run, would move).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectRenamed {
    pub from: String,
    pub to: String,
    pub dry_run: bool,
    pub tasks: u64,
    pub threads: u64,
    pub messages: u64,
    pub cursors: u64,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn slugs_are_short_lowercase_ascii_without_edge_hyphens() {
        for slug in ["a", "0", "project", "a--b", "abc-123", &"a".repeat(32)] {
            assert!(valid_slug(slug), "{slug}");
        }
        for slug in [
            "",
            "-",
            "-a",
            "a-",
            "A",
            "a_b",
            "a.b",
            "a b",
            "a/b",
            "é",
            &"a".repeat(33),
        ] {
            assert!(!valid_slug(slug), "{slug}");
        }
    }

    #[test]
    fn status_text_and_wire_values_round_trip() {
        for (text, expected) in [
            ("active", ProjectStatus::Active),
            ("paused", ProjectStatus::Paused),
            ("archived", ProjectStatus::Archived),
        ] {
            let parsed: ProjectStatus = text.parse().unwrap();
            assert_eq!(parsed, expected);
            assert_eq!(parsed.as_str(), text);
            assert_eq!(parsed.to_string(), text);
            assert_eq!(serde_json::to_value(parsed).unwrap(), text);
            assert_eq!(
                serde_json::from_value::<ProjectStatus>(serde_json::json!(text))
                    .unwrap(),
                expected
            );
        }

        let error = "unknown".parse::<ProjectStatus>().unwrap_err().to_string();
        for text in ProjectStatus::VALUES {
            assert!(error.contains(text), "{error}");
        }
    }

    #[test]
    fn project_patches_distinguish_omitted_fields_from_a_cleared_remote() {
        let omitted: ProjectPatch = serde_json::from_str("{}").unwrap();
        assert_eq!(omitted, ProjectPatch::default());
        assert_eq!(serde_json::to_value(&omitted).unwrap(), json!({}));

        let cleared: ProjectPatch =
            serde_json::from_str(r#"{"remote":null}"#).unwrap();
        assert_eq!(cleared.remote, Some(None));
        assert_eq!(
            serde_json::to_value(&cleared).unwrap(),
            json!({"remote": null})
        );

        let patch: ProjectPatch = serde_json::from_str(
            r#"{"name":"Specdev","description":"Stored metadata","status":"paused","remote":"https://example.com/specdev.git"}"#,
        )
        .unwrap();
        assert_eq!(patch.name.as_deref(), Some("Specdev"));
        assert_eq!(patch.description.as_deref(), Some("Stored metadata"));
        assert_eq!(patch.status, Some(ProjectStatus::Paused));
        assert_eq!(
            patch.remote,
            Some(Some("https://example.com/specdev.git".into()))
        );
        assert_eq!(
            serde_json::from_value::<ProjectPatch>(
                serde_json::to_value(&patch).unwrap()
            )
            .unwrap(),
            patch
        );
    }

    #[test]
    fn project_records_round_trip() {
        let project = Project {
            slug: "specdev".into(),
            name: "specdev".into(),
            description: "Specification-driven development.".into(),
            status: ProjectStatus::Active,
            remote: Some("https://example.com/specdev.git".into()),
            created: 1_700_000_000_000,
            updated: 1_700_000_000_001,
        };
        let list = ProjectList {
            projects: vec![project.clone()],
        };
        let json = serde_json::to_value(&list).unwrap();
        assert_eq!(serde_json::from_value::<ProjectList>(json).unwrap(), list);

        let new = NewProject {
            slug: project.slug,
            name: project.name,
            description: project.description,
            remote: None,
        };
        let json = serde_json::to_value(&new).unwrap();
        assert!(json.get("remote").is_none(), "{json}");
        assert_eq!(
            serde_json::from_value::<NewProject>(serde_json::json!({
                "slug": "specdev",
                "name": "specdev",
                "description": "Specification-driven development."
            }))
            .unwrap(),
            new
        );
    }
}
