//! Host <-> guest-agent wire protocol: one JSON object per line on
//! `/dev/virtio-ports/org.nixtutorial.agent`.
//!
//! The host *asks*, the agent *answers*. Unsolicited agent messages are hints
//! ("something changed, re-probe"), never grading facts. See DESIGN.md §4.

use serde::{Deserialize, Serialize};

/// Host -> guest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Ask for a fresh snapshot of the facts the lesson checks need.
    Probe { id: u64, facts: Vec<FactQuery> },
    /// Tell the agent the console pane size so it can `TIOCSWINSZ` the tty.
    Resize { rows: u16, cols: u16 },
}

/// A single fact the host wants evaluated inside the guest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FactQuery {
    UnitActive { unit: String },
    CurrentSystem,
    FileSha256 { path: String },
}

/// Guest -> host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Message {
    Hello { agent_version: String },
    ProbeResult { id: u64, facts: Vec<Fact> },
    /// Hint only: the host should re-probe, not trust the payload.
    Changed { what: ChangeHint },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Fact {
    UnitActive { unit: String, active: bool },
    CurrentSystem { store_path: String },
    FileSha256 { path: String, sha256: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeHint {
    CurrentSystem,
    ShellCommand,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_wire_format_is_tagged() {
        let r = Request::Resize { rows: 40, cols: 120 };
        assert_eq!(
            serde_json::to_string(&r).unwrap(),
            r#"{"op":"resize","rows":40,"cols":120}"#
        );
    }

    #[test]
    fn message_roundtrip() {
        let m = Message::ProbeResult {
            id: 7,
            facts: vec![Fact::UnitActive { unit: "nginx.service".into(), active: true }],
        };
        let s = serde_json::to_string(&m).unwrap();
        assert_eq!(serde_json::from_str::<Message>(&s).unwrap(), m);
    }
}
