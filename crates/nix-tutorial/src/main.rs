//! nixos-duck: a guided NixOS tour in the terminal.
//!
//!   nixos-duck --lesson <manifest.json> [--headless]
//!
//! `nix run .#<lesson>` passes the manifest. `--headless` boots the VM, runs
//! the first step's checks and the console handshake, then shuts down: a
//! smoke test without a terminal UI.

mod checks;
mod engine;
mod keys;
mod manifest;
mod qmp;
mod session;
mod shell;
mod term;
mod ui;
mod vm;

use anyhow::{Context, bail};
use crossterm::event::{Event as TermEvent, EventStream, KeyCode, KeyEventKind};
use engine::{Command, Effect, Event, Model};
use futures::StreamExt;
use manifest::Manifest;
use session::SessionEvent;
use shell::Shell;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

struct Args {
    lesson: PathBuf,
    headless: bool,
}

fn parse_args() -> anyhow::Result<Args> {
    let mut lesson = None;
    let mut headless = false;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--lesson" => lesson = it.next().map(PathBuf::from),
            "--headless" => headless = true,
            "-h" | "--help" => {
                println!(
                    "usage: nixos-duck --lesson <manifest.json> [--headless]\n(try: nix run .#lesson-1)"
                );
                std::process::exit(0);
            }
            other => bail!("unknown argument {other:?}"),
        }
    }
    Ok(Args {
        lesson: lesson.context("--lesson <manifest.json> is required (try: nix run .#lesson-1)")?,
        headless,
    })
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = parse_args()?;
    let manifest = Arc::new(
        Manifest::load(&args.lesson)
            .with_context(|| format!("reading {}", args.lesson.display()))?,
    );
    let dirs = vm::Dirs::for_lesson(&manifest.lesson)?;
    let result = if args.headless {
        headless(&manifest, &dirs).await
    } else {
        tui(manifest.clone(), &dirs).await
    };
    vm::stop_group().await;
    result
}

/// Boot, prove the channels work, shut down. Prints what it observed.
async fn headless(m: &Manifest, d: &vm::Dirs) -> anyhow::Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let t0 = Instant::now();
    session::start(m, d, tx)?;
    println!(
        "launched {} (logs in {})",
        m.vm.display(),
        d.state.display()
    );

    let mut shell: Option<Shell> = None;
    let mut qmp: Option<qmp::Qmp> = None;
    let mut console: Option<mpsc::UnboundedSender<Vec<u8>>> = None;
    let mut parser = term::new_parser(30, 100);
    let mut seen = String::new();
    let deadline = Instant::now() + Duration::from_secs(300);
    let mut prompt_ok = false;
    let mut poked = Instant::now();

    // Wait until: root shell ready, QMP up, and the student console shows a prompt.
    while shell.is_none() || qmp.is_none() || !prompt_ok {
        if Instant::now() > deadline {
            bail!(
                "timed out (shell: {}, qmp: {}, prompt: {prompt_ok})",
                shell.is_some(),
                qmp.is_some()
            );
        }
        if let Some(c) = &console
            && poked.elapsed() > Duration::from_secs(2)
            && !prompt_ok
        {
            let _ = c.send(b"\r".to_vec());
            poked = Instant::now();
        }
        let Ok(Some(ev)) = tokio::time::timeout(Duration::from_millis(500), rx.recv()).await else {
            continue;
        };
        match ev {
            SessionEvent::ShellReady(s) => {
                println!("[{:>5.1}s] root shell ready", t0.elapsed().as_secs_f32());
                shell = Some(s)
            }
            SessionEvent::ShellLost(e) => bail!("root shell lost: {e}"),
            SessionEvent::VmExited(e) => bail!("VM exited early: {e}"),
            SessionEvent::QmpUp(q) => {
                println!("[{:>5.1}s] QMP connected", t0.elapsed().as_secs_f32());
                qmp = Some(q)
            }
            SessionEvent::ConsoleUp(c) => console = Some(c),
            SessionEvent::Console(bytes) => {
                parser.process(&bytes);
                let replies = std::mem::take(&mut parser.callbacks_mut().pending);
                if let (false, Some(c)) = (replies.is_empty(), &console) {
                    let _ = c.send(replies);
                }
                seen.push_str(&String::from_utf8_lossy(&bytes));
                if seen.contains("student@machine") {
                    if !prompt_ok {
                        println!(
                            "[{:>5.1}s] student console: logged in",
                            t0.elapsed().as_secs_f32()
                        );
                    }
                    prompt_ok = true;
                }
            }
            SessionEvent::QmpEvent(e) => println!("QMP event {e}"),
        }
    }
    let shell = shell.unwrap();

    let out = shell
        .run(checks::populate_command(m), Duration::from_secs(60))
        .await?;
    println!("populate ~/nixos: exit {}", out.status);
    let ls = shell
        .run("ls -la /home/student/nixos", Duration::from_secs(10))
        .await?;
    print!("{}", ls.stdout);
    shell
        .run(
            "stty -F /dev/ttyS1 rows 30 cols 100",
            Duration::from_secs(10),
        )
        .await?;
    let size = shell
        .run("stty -F /dev/ttyS1 size", Duration::from_secs(10))
        .await?;
    println!("ttyS1 size: {}", size.stdout.trim());
    match checks::run_step(&shell, &m.steps[0]).await {
        Ok(()) => println!("step 1 checks: PASS (unexpected at the start)"),
        Err(why) => println!("step 1 checks: not done yet, as expected ({why})"),
    }

    qmp.unwrap().quit().await?;
    loop {
        match tokio::time::timeout(Duration::from_secs(20), rx.recv()).await {
            Ok(Some(SessionEvent::VmExited(e))) => {
                println!("VM exited after QMP quit: {e}");
                break;
            }
            Ok(Some(_)) => continue,
            _ => bail!("VM did not exit after QMP quit"),
        }
    }
    // Give the wrapper/virtiofsd a moment to exit on their own.
    for _ in 0..30 {
        if !vm::group_alive() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    println!(
        "process group left behind: {}",
        if vm::group_alive() {
            "YES (will be killed)"
        } else {
            "none"
        }
    );
    Ok(())
}

enum Work {
    Checked {
        step: usize,
        result: Result<(), String>,
    },
    Answered {
        step: usize,
        question: usize,
        correct: bool,
    },
    Note(String),
}

async fn tui(m: Arc<Manifest>, d: &vm::Dirs) -> anyhow::Result<()> {
    let mut terminal = ratatui::init();
    // Restore the terminal (ratatui::init's hook) and kill the VM on panic.
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        vm::signal_group(libc::SIGKILL);
        prev(info);
    }));
    crossterm::execute!(std::io::stdout(), crossterm::event::EnableBracketedPaste)?;
    let res = tui_loop(&mut terminal, m, d).await;
    let _ = crossterm::execute!(std::io::stdout(), crossterm::event::DisableBracketedPaste);
    ratatui::restore();
    res
}

async fn tui_loop(
    terminal: &mut ratatui::DefaultTerminal,
    m: Arc<Manifest>,
    d: &vm::Dirs,
) -> anyhow::Result<()> {
    let (stx, mut srx) = mpsc::unbounded_channel();
    let (wtx, mut wrx) = mpsc::unbounded_channel::<Work>();
    session::start(&m, d, stx)?;

    let t0 = Instant::now();
    let mut model = Model::new(&m);
    let size = terminal.size()?;
    let (mut rows, mut cols) =
        ui::console_size(ratatui::layout::Rect::new(0, 0, size.width, size.height));
    let mut parser = term::new_parser(rows, cols);
    let mut shell: Option<Shell> = None;
    let mut qmp: Option<qmp::Qmp> = None;
    let mut console: Option<mpsc::UnboundedSender<Vec<u8>>> = None;
    let mut prefix = false;
    let mut scroll: u16 = 0;
    let mut pushed_size: Option<(u16, u16)> = None;
    let mut resize_at: Option<Instant> = None;
    let mut events = EventStream::new();
    let mut tick = tokio::time::interval(Duration::from_millis(250));

    let send_console = |console: &Option<mpsc::UnboundedSender<Vec<u8>>>, b: Vec<u8>| {
        if let Some(c) = console {
            let _ = c.send(b);
        }
    };

    loop {
        let mut fx: Vec<Effect> = Vec::new();
        tokio::select! {
            ev = events.next() => {
                let Some(Ok(ev)) = ev else { bail!("terminal input closed") };
                match ev {
                    TermEvent::Key(k) if k.kind == KeyEventKind::Press => {
                        if model.input.is_some() && !prefix {
                            let e = match k.code {
                                KeyCode::Enter => Some(Event::InputSubmit),
                                KeyCode::Esc => Some(Event::InputCancel),
                                KeyCode::Backspace => Some(Event::InputBackspace),
                                KeyCode::Char(c) if !keys::is_prefix(&k) => Some(Event::InputChar(c)),
                                _ => None,
                            };
                            if let Some(e) = e { fx.extend(model.update(e)); }
                            if keys::is_prefix(&k) { prefix = true; }
                        } else if prefix {
                            prefix = false;
                            let cmd = match k.code {
                                _ if keys::is_prefix(&k) => { send_console(&console, vec![0x1d]); None }
                                KeyCode::Char('a') => Some(Command::Answer),
                                KeyCode::Char('n') => { scroll = 0; Some(Command::Next) }
                                KeyCode::Char('p') => { scroll = 0; Some(Command::Prev) }
                                KeyCode::Char('q') => Some(Command::Quit),
                                KeyCode::Char('j') | KeyCode::Down | KeyCode::PageDown => { scroll = scroll.saturating_add(5); None }
                                KeyCode::Char('k') | KeyCode::Up | KeyCode::PageUp => { scroll = scroll.saturating_sub(5); None }
                                _ => None,
                            };
                            if let Some(c) = cmd { fx.extend(model.update(Event::Command(c))); }
                        } else if keys::is_prefix(&k) {
                            prefix = true;
                        } else if let Some(bytes) = keys::encode(&k, parser.screen().application_cursor()) {
                            send_console(&console, bytes);
                            if k.code == KeyCode::Enter {
                                fx.extend(model.update(Event::Enter(t0.elapsed())));
                            }
                        }
                    }
                    TermEvent::Paste(s) => {
                        let mut b = Vec::new();
                        let bracketed = parser.screen().bracketed_paste();
                        if bracketed { b.extend_from_slice(b"\x1b[200~"); }
                        b.extend_from_slice(s.replace('\n', "\r").as_bytes());
                        if bracketed { b.extend_from_slice(b"\x1b[201~"); }
                        send_console(&console, b);
                    }
                    TermEvent::Resize(w, h) => {
                        (rows, cols) = ui::console_size(ratatui::layout::Rect::new(0, 0, w, h));
                        parser.screen_mut().set_size(rows, cols);
                        resize_at = Some(Instant::now() + Duration::from_millis(300));
                    }
                    _ => {}
                }
            }
            Some(ev) = srx.recv() => match ev {
                SessionEvent::ShellReady(s) => {
                    shell = Some(s);
                    pushed_size = None;
                    resize_at = Some(Instant::now());
                    fx.extend(model.update(Event::ShellReady));
                    // A getty that drew its prompt before we connected: ask again.
                    send_console(&console, b"\r".to_vec());
                }
                SessionEvent::ShellLost(e) => {
                    shell = None;
                    fx.extend(model.update(Event::VmGone(format!("root shell lost: {e}"))));
                }
                SessionEvent::VmExited(e) => {
                    shell = None;
                    fx.extend(model.update(Event::VmGone(e)));
                }
                SessionEvent::ConsoleUp(c) => {
                    let _ = c.send(b"\r".to_vec());
                    console = Some(c);
                }
                SessionEvent::Console(bytes) => {
                    parser.process(&bytes);
                    let replies = std::mem::take(&mut parser.callbacks_mut().pending);
                    if !replies.is_empty() { send_console(&console, replies); }
                }
                SessionEvent::QmpUp(q) => qmp = Some(q),
                SessionEvent::QmpEvent(e) => {
                    if e == "SHUTDOWN" || e == "GUEST_PANICKED" {
                        model.status = format!("VM event: {e}");
                    }
                }
            },
            Some(w) = wrx.recv() => {
                let e = match w {
                    Work::Checked { step, result } => Some(Event::Checked { step, result }),
                    Work::Answered { step, question, correct } => Some(Event::Answered { step, question, correct }),
                    Work::Note(n) => { model.status = n; None }
                };
                if let Some(e) = e { fx.extend(model.update(e)); }
            }
            _ = tick.tick() => {
                fx.extend(model.update(Event::Tick(t0.elapsed())));
                if let (Some(at), Some(sh)) = (resize_at, &shell)
                    && Instant::now() >= at
                {
                    resize_at = None;
                    if pushed_size != Some((rows, cols)) {
                        pushed_size = Some((rows, cols));
                        let sh = sh.clone();
                        tokio::spawn(async move {
                            let _ = sh.run(format!("stty -F /dev/ttyS1 rows {rows} cols {cols}"), Duration::from_secs(10)).await;
                        });
                    }
                }
            }
        }

        for e in fx {
            match e {
                Effect::Quit => {
                    if let Some(q) = &mut qmp {
                        let _ = q.quit().await;
                    }
                    return Ok(());
                }
                Effect::Populate => {
                    if let Some(sh) = shell.clone() {
                        let (wtx, cmd) = (wtx.clone(), checks::populate_command(&m));
                        tokio::spawn(async move {
                            if let Err(e) = sh.run(cmd, Duration::from_secs(60)).await {
                                let _ = wtx
                                    .send(Work::Note(format!("could not set up ~/nixos: {e:#}")));
                            }
                        });
                    }
                }
                Effect::RunChecks(step) => {
                    let (Some(sh), wtx, m) = (shell.clone(), wtx.clone(), m.clone()) else {
                        continue;
                    };
                    tokio::spawn(async move {
                        let result = checks::run_step(&sh, &m.steps[step]).await;
                        let _ = wtx.send(Work::Checked { step, result });
                    });
                }
                Effect::CheckAnswer {
                    step,
                    question,
                    answer,
                } => {
                    let (Some(sh), wtx, m) = (shell.clone(), wtx.clone(), m.clone()) else {
                        continue;
                    };
                    tokio::spawn(async move {
                        let q = &m.steps[step].questions[question];
                        let correct = match checks::expected_answer(&sh, &q.answer_from).await {
                            Ok(expected) => checks::answers_match(&answer, &expected),
                            Err(_) => false,
                        };
                        let _ = wtx.send(Work::Answered {
                            step,
                            question,
                            correct,
                        });
                    });
                }
            }
        }

        terminal.draw(|f| {
            ui::draw(
                f,
                &ui::View {
                    manifest: &m,
                    model: &model,
                    screen: parser.screen(),
                    prefix_pending: prefix,
                    scroll,
                    console_connected: console.is_some(),
                },
            )
        })?;
    }
}
