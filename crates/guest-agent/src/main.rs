//! Placeholder. The agent will own `/dev/virtio-ports/org.nixtutorial.agent`
//! (the kernel allows one opener per port), answer `protocol::Request`s, and
//! relay shell-hook notifications from a local unix socket. See DESIGN.md §4.

fn main() -> anyhow::Result<()> {
    let hello = protocol::Message::Hello { agent_version: env!("CARGO_PKG_VERSION").into() };
    println!("{}", serde_json::to_string(&hello)?);
    Ok(())
}
