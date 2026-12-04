//! The lesson manifest written by `lib.lessonManifest` (nix/lib.nix).

use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub lesson: String,
    pub title: String,
    /// The node's `run-machine-vm` script.
    pub vm: PathBuf,
    /// Test vlans the node is plugged into (QEMU_VDE_SOCKET_<n>).
    #[serde(default)]
    pub vlans: Vec<u32>,
    pub vde_switch: Option<PathBuf>,
    /// Template for ~/nixos/flake.nix.
    pub student_flake: PathBuf,
    /// Starting ~/nixos/configuration.nix.
    pub start: PathBuf,
    #[serde(default)]
    pub home: Vec<HomeEntry>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HomeEntry {
    /// Name under ~/nixos.
    pub name: String,
    /// Store path (visible in the guest through the shared store).
    pub path: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub title: String,
    /// Markdown.
    pub text: String,
    #[serde(default)]
    pub checks: Vec<String>,
    #[serde(default)]
    pub host_http: Vec<HostHttp>,
    #[serde(default)]
    pub questions: Vec<Question>,
}

impl Step {
    /// Does this step have anything to check automatically?
    pub fn has_checks(&self) -> bool {
        !self.checks.is_empty() || !self.host_http.is_empty()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct HostHttp {
    pub port: u16,
    pub path: String,
    pub contains: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub prompt: String,
    /// Guest command whose trimmed output is the expected answer.
    pub answer_from: String,
}

impl Manifest {
    pub fn load(path: &std::path::Path) -> anyhow::Result<Self> {
        let raw = std::fs::read_to_string(path)?;
        Ok(serde_json::from_str(&raw)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lesson_shape() {
        let m: Manifest = serde_json::from_str(
            r##"{"lesson":"lesson-1","title":"T","vm":"/x/run-machine-vm",
                "studentFlake":"/x/flake.nix","start":"/x/start.nix",
                "home":[{"name":"www","path":"/x/www"}],
                "steps":[{"title":"a","text":"# A","checks":["true"],"hostHttp":[],"questions":[]},
                         {"title":"b","text":"# B","questions":[{"prompt":"p","answerFrom":"echo x"}]}]}"##,
        )
        .unwrap();
        assert_eq!(m.steps.len(), 2);
        assert!(m.steps[0].has_checks());
        assert!(!m.steps[1].has_checks());
        assert_eq!(m.steps[1].questions[0].answer_from, "echo x");
    }
}
