//! Running a step's checks and answering questions.

use crate::manifest::{HostHttp, Manifest, Step};
use crate::shell::{Shell, quote};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const CHECK_TIMEOUT: Duration = Duration::from_secs(30);

/// All guest checks exit 0 and all host fetches match. On failure, returns
/// which check failed (for the status line).
pub async fn run_step(shell: &Shell, step: &Step) -> Result<(), String> {
    for c in &step.checks {
        match shell.run(c.clone(), CHECK_TIMEOUT).await {
            Ok(o) if o.status == 0 => {}
            Ok(o) => return Err(format!("not yet: `{}` (exit {})", short(c), o.status)),
            Err(e) => return Err(format!("check could not run: {e:#}")),
        }
    }
    for h in &step.host_http {
        host_http(h).await?;
    }
    Ok(())
}

/// Plain HTTP/1.0 GET from the host through a forwarded port.
pub async fn host_http(h: &HostHttp) -> Result<(), String> {
    let url = format!("http://127.0.0.1:{}{}", h.port, h.path);
    let fetch = async {
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", h.port)).await?;
        s.write_all(format!("GET {} HTTP/1.0\r\nHost: localhost\r\n\r\n", h.path).as_bytes())
            .await?;
        let mut body = Vec::new();
        s.read_to_end(&mut body).await?;
        Ok::<_, std::io::Error>(String::from_utf8_lossy(&body).into_owned())
    };
    match tokio::time::timeout(Duration::from_secs(4), fetch).await {
        Ok(Ok(body)) if body.contains(&h.contains) => Ok(()),
        Ok(Ok(_)) => Err(format!(
            "not yet: {url} answered, but without the expected content"
        )),
        Ok(Err(e)) => Err(format!("not yet: {url}: {e}")),
        Err(_) => Err(format!("not yet: {url} timed out (firewall?)")),
    }
}

/// Compare the student's answer with the guest's. Whitespace-insensitive at
/// the ends; a trailing slash is ignored (paths).
pub fn answers_match(given: &str, expected: &str) -> bool {
    let norm = |s: &str| s.trim().trim_end_matches('/').to_string();
    !expected.trim().is_empty() && norm(given) == norm(expected)
}

pub async fn expected_answer(shell: &Shell, answer_from: &str) -> anyhow::Result<String> {
    Ok(shell
        .run(answer_from.to_string(), CHECK_TIMEOUT)
        .await?
        .stdout
        .trim()
        .to_string())
}

/// Copy the lesson's starting files into ~/nixos, once (never overwrite the
/// student's work). Store paths are visible in the guest (shared store).
pub fn populate_command(m: &Manifest) -> String {
    let dst = "/home/student/nixos";
    let mut cmd = format!(
        "if [ ! -e {dst}/configuration.nix ]; then \
         install -d -o student -g users {dst} && \
         install -m 0644 {} {dst}/configuration.nix && \
         install -m 0644 {} {dst}/flake.nix",
        quote(&m.start.to_string_lossy()),
        quote(&m.student_flake.to_string_lossy()),
    );
    for h in &m.home {
        cmd += &format!(
            " && cp -r --no-preserve=mode {} {}",
            quote(&h.path.to_string_lossy()),
            quote(&format!("{dst}/{}", h.name))
        );
    }
    cmd += &format!(" && chown -R student:users {dst}; fi");
    cmd
}

fn short(s: &str) -> String {
    // Hide /nix/store/<hash>-curl-…/bin/ noise in status messages.
    let s = s
        .split_whitespace()
        .map(|w| {
            if w.starts_with("/nix/store/") {
                w.rsplit('/').next().unwrap_or(w)
            } else {
                w
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    if s.len() > 60 {
        format!("{}…", &s[..s.floor_char_boundary(60)])
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers() {
        assert!(answers_match(" caddy\n", "caddy"));
        assert!(answers_match("/nix/store/abc-www/", "/nix/store/abc-www"));
        assert!(!answers_match("root", "caddy"));
        assert!(!answers_match("", ""));
    }

    #[test]
    fn short_hides_store_prefixes() {
        assert_eq!(
            short("/nix/store/xyz-curl/bin/curl -fsS http://x"),
            "curl -fsS http://x"
        );
    }
}
