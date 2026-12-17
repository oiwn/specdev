//! The task pipeline's legal status and stage moves. The CLI and server share
//! this table so scheduling and validation agree.

use std::fmt;
use std::str::FromStr;

use crate::task::{Stage, Status};

impl Status {
    /// The one exclusive slot: only an in-progress task holds it. Tasks in
    /// approval wait for the user and don't stop the next task starting.
    pub fn holds_slot(self) -> bool {
        self == Self::InProgress
    }
}

/// Where a task stands: status plus stage (stage only while in progress).
/// Renders as `ready` or `in-progress/verify`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub status: Status,
    pub stage: Option<Stage>,
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.stage {
            Some(stage) => write!(f, "{}/{}", self.status, stage),
            None => write!(f, "{}", self.status),
        }
    }
}

impl FromStr for Position {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (status, stage) = match value.split_once('/') {
            Some((status, stage)) => (status, Some(stage)),
            None => (value, None),
        };
        Ok(Self {
            status: Status::from_str(status).map_err(|error| error.to_string())?,
            stage: stage
                .map(|stage| {
                    Stage::from_str(stage).map_err(|error| error.to_string())
                })
                .transpose()?,
        })
    }
}

/// Whether `advance` may move a task from `from` to `to`. Blocking is not an
/// advance: it is the `Blocked` event, legal from any open status.
pub fn is_legal(from: Position, to: Position) -> bool {
    use Stage::*;
    use Status::*;
    matches!(
        (from.status, from.stage, to.status, to.stage),
        (Draft, None, Ready, None)
            | (Ready, None, Draft, None)
            | (Ready, None, InProgress, Some(Implement))
            | (InProgress, Some(Implement), InProgress, Some(Verify))
            | (InProgress, Some(Verify), InProgress, Some(Review | Fix))
            | (InProgress, Some(Review), InProgress, Some(Fix))
            | (InProgress, Some(Fix), InProgress, Some(Verify))
            | (InProgress, Some(Review), Approval, None)
            | (Approval, None, InProgress, Some(Fix))
            | (Approval, None, Done, None)
            | (Blocked, None, Draft | Ready, None)
            | (Blocked, None, InProgress, Some(_))
    )
}

/// Every position, in workflow order.
pub fn all_positions() -> Vec<Position> {
    use Stage::*;
    use Status::*;
    let at = |status, stage| Position { status, stage };
    vec![
        at(Draft, None),
        at(Ready, None),
        at(InProgress, Some(Implement)),
        at(InProgress, Some(Verify)),
        at(InProgress, Some(Review)),
        at(InProgress, Some(Fix)),
        at(Approval, None),
        at(Done, None),
        at(Blocked, None),
        at(Dropped, None),
    ]
}

/// The positions `advance` may move to from `from`.
pub fn targets(from: Position) -> Vec<Position> {
    all_positions()
        .into_iter()
        .filter(|&to| is_legal(from, to))
        .collect()
}

/// The happy-path successor `advance` takes without `--to`. `None` where the
/// move is a decision (approval, blocked) or there is nowhere to go (done).
pub fn next(from: Position) -> Option<Position> {
    use Stage::*;
    use Status::*;
    let to = match (from.status, from.stage) {
        (Draft, _) => (Ready, None),
        (Ready, _) => (InProgress, Some(Implement)),
        (InProgress, Some(Implement | Fix)) => (InProgress, Some(Verify)),
        (InProgress, Some(Verify)) => (InProgress, Some(Review)),
        (InProgress, Some(Review)) => (Approval, None),
        _ => return None,
    };
    Some(Position {
        status: to.0,
        stage: to.1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(value: &str) -> Position {
        value.parse().unwrap()
    }

    #[test]
    fn positions_parse_and_display() {
        for value in ["draft", "in-progress/verify", "approval"] {
            assert_eq!(pos(value).to_string(), value);
        }
        assert!("in-progress/coding".parse::<Position>().is_err());
        assert!("doing".parse::<Position>().is_err());
    }

    #[test]
    fn legal_moves() {
        for (from, to) in [
            ("draft", "ready"),
            ("ready", "draft"),
            ("ready", "in-progress/implement"),
            ("in-progress/implement", "in-progress/verify"),
            ("in-progress/verify", "in-progress/review"),
            ("in-progress/verify", "in-progress/fix"),
            ("in-progress/review", "in-progress/fix"),
            ("in-progress/fix", "in-progress/verify"),
            ("in-progress/review", "approval"),
            ("approval", "in-progress/fix"),
            ("approval", "done"),
            ("blocked", "draft"),
            ("blocked", "ready"),
            ("blocked", "in-progress/review"),
        ] {
            assert!(is_legal(pos(from), pos(to)), "{from} → {to}");
        }
    }

    #[test]
    fn illegal_moves() {
        for (from, to) in [
            ("draft", "in-progress/implement"),
            ("ready", "approval"),
            ("in-progress/implement", "in-progress/review"),
            ("in-progress/verify", "approval"),
            ("in-progress/fix", "in-progress/review"),
            ("approval", "ready"),
            ("done", "draft"),
            ("draft", "blocked"),
            ("blocked", "approval"),
            ("in-progress/implement", "in-progress/implement"),
        ] {
            assert!(!is_legal(pos(from), pos(to)), "{from} → {to}");
        }
        assert!(targets(pos("dropped")).is_empty());
        assert_eq!(next(pos("dropped")), None);
    }

    #[test]
    fn targets_and_default_successor() {
        let show = |positions: Vec<Position>| -> Vec<String> {
            positions.iter().map(ToString::to_string).collect()
        };
        assert_eq!(
            show(targets(pos("in-progress/verify"))),
            ["in-progress/review", "in-progress/fix"]
        );
        assert_eq!(show(targets(pos("approval"))), ["in-progress/fix", "done"]);
        assert!(targets(pos("done")).is_empty());

        // Every default successor is legal; decisions have none.
        for position in all_positions() {
            if let Some(successor) = next(position) {
                assert!(is_legal(position, successor), "{position} → {successor}");
            }
        }
        assert_eq!(
            next(pos("in-progress/fix")),
            Some(pos("in-progress/verify"))
        );
        assert_eq!(next(pos("approval")), None);
        assert_eq!(next(pos("blocked")), None);
        assert_eq!(next(pos("done")), None);
    }

    #[test]
    fn only_in_progress_holds_the_slot() {
        for status in [
            Status::Draft,
            Status::Ready,
            Status::InProgress,
            Status::Approval,
            Status::Done,
            Status::Blocked,
            Status::Dropped,
        ] {
            assert_eq!(
                status.holds_slot(),
                status == Status::InProgress,
                "{status}"
            );
        }
    }
}
