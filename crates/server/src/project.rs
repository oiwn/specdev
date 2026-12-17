//! Stored project metadata keyed by slug. [`ProjectRepo`] is the closed set
//! of project operations; [`surreal`] is its only implementation. Writes use
//! the same serialized, retried path as tasks and mail.

mod surreal;

use std::future::Future;
use std::pin::Pin;

use specdev_api::project::{
    MAX_DESCRIPTION, MAX_NAME, MAX_REMOTE, Project, ProjectPatch, ProjectRenamed,
    valid_slug,
};

pub use surreal::SurrealProjects;

/// A boxed future: the repository is used as `dyn ProjectRepo`.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Why a project operation failed.
#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("{0}")]
    NotFound(String),
    /// The request breaks a slug, name, or field rule.
    #[error("{0}")]
    Invalid(String),
    /// The target of a rename already has tasks or mail.
    #[error("{0}")]
    Conflict(String),
    #[error(
        "the task store is unconfigured: set SURREALDB_HOST, SURREALDB_NAMESPACE, SURREALDB_NAME, SURREALDB_USER, and SURREALDB_PASSWORD in .env (docs/server.md)"
    )]
    Unconfigured,
    #[error("the task store failed: {0}")]
    Store(String),
}

/// Project metadata in the store. Reads are global: knowing a trusted root
/// lets a caller read any project by slug.
pub trait ProjectRepo: Send + Sync {
    /// Create an active project if missing. An existing record is unchanged.
    fn ensure<'a>(
        &'a self,
        slug: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Project, ProjectError>>;

    /// One project by slug.
    fn get<'a>(
        &'a self,
        slug: &'a str,
    ) -> BoxFuture<'a, Result<Project, ProjectError>>;

    /// Every project, ordered by slug.
    fn list(&self) -> BoxFuture<'_, Result<Vec<Project>, ProjectError>>;

    /// Apply the supplied metadata fields and advance `updated`.
    fn update<'a>(
        &'a self,
        slug: &'a str,
        patch: ProjectPatch,
    ) -> BoxFuture<'a, Result<Project, ProjectError>>;

    /// Move the project and every row that carries its slug from `from` to
    /// `to` in one transaction. A dry run runs the same refusals and returns
    /// the counts without writing.
    fn rename<'a>(
        &'a self,
        from: &'a str,
        to: &'a str,
        dry_run: bool,
    ) -> BoxFuture<'a, Result<ProjectRenamed, ProjectError>>;
}

pub(crate) fn check_slug(slug: &str) -> Result<(), ProjectError> {
    if valid_slug(slug) {
        Ok(())
    } else {
        Err(ProjectError::Invalid(format!(
            "invalid project slug {slug:?}: expected [a-z0-9-]{{1,32}} without edge hyphens"
        )))
    }
}

pub(crate) fn check_name(name: &str) -> Result<(), ProjectError> {
    if name.is_empty() {
        return Err(ProjectError::Invalid("the project name is empty".into()));
    }
    check_text(name, "the project name", MAX_NAME)
}

fn check_text(text: &str, what: &str, maximum: usize) -> Result<(), ProjectError> {
    let chars = text.chars().count();
    if chars > maximum {
        Err(ProjectError::Invalid(format!(
            "{what} is {chars} characters; the maximum is {maximum}"
        )))
    } else {
        Ok(())
    }
}

pub(crate) fn check_patch(patch: &ProjectPatch) -> Result<(), ProjectError> {
    if patch.name.is_none()
        && patch.description.is_none()
        && patch.status.is_none()
        && patch.remote.is_none()
    {
        return Err(ProjectError::Invalid("the patch is empty".into()));
    }
    if let Some(name) = &patch.name {
        check_name(name)?;
    }
    if let Some(description) = &patch.description {
        check_text(description, "the project description", MAX_DESCRIPTION)?;
    }
    if let Some(Some(remote)) = &patch.remote {
        if remote.is_empty() {
            return Err(ProjectError::Invalid(
                "the project remote is empty".into(),
            ));
        }
        check_text(remote, "the project remote", MAX_REMOTE)?;
    }
    Ok(())
}
