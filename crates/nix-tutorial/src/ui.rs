//! Rendering. Left: lesson (step list, markdown, questions). Right: the VM
//! console. Bottom: status and keys.

use crate::engine::{Model, VmPhase};
use crate::manifest::Manifest;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Paragraph, Wrap};
use tui_term::widget::PseudoTerminal;

pub struct Areas {
    pub lesson: Rect,
    pub console: Rect,
    pub status: Rect,
}

pub fn layout(area: Rect) -> Areas {
    let [main, status] = Layout::vertical([Constraint::Min(5), Constraint::Length(2)]).areas(area);
    let [lesson, console] =
        Layout::horizontal([Constraint::Percentage(42), Constraint::Percentage(58)]).areas(main);
    Areas {
        lesson,
        console,
        status,
    }
}

/// Inner size of the console pane (rows, cols): the guest tty is sized to it.
pub fn console_size(area: Rect) -> (u16, u16) {
    let inner = Block::bordered().inner(layout(area).console);
    (inner.height.max(2), inner.width.max(10))
}

pub struct View<'a> {
    pub manifest: &'a Manifest,
    pub model: &'a Model,
    pub screen: &'a vt100::Screen,
    pub prefix_pending: bool,
    pub scroll: u16,
    pub console_connected: bool,
}

pub fn draw(f: &mut Frame, v: &View) {
    let a = layout(f.area());
    draw_lesson(f, a.lesson, v);
    draw_console(f, a.console, v);
    draw_status(f, a.status, v);
}

fn draw_lesson(f: &mut Frame, area: Rect, v: &View) {
    let m = v.model;
    let step_idx = m.viewing;
    let step = &v.manifest.steps[step_idx];
    let block = Block::bordered()
        .title(format!(" 🦆 {} ", v.manifest.title).bold())
        .border_style(Style::new().fg(Color::Yellow));
    let inner = block.inner(area);
    f.render_widget(block, area);

    // Step list.
    let steps: Vec<Line> = v
        .manifest
        .steps
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let (mark, style) = if m.step_done(i) {
                ("✓", Style::new().fg(Color::Green))
            } else if i == m.current {
                (
                    "▶",
                    Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
                )
            } else {
                ("·", Style::new().fg(Color::DarkGray))
            };
            let mut line = Line::from(vec![Span::styled(
                format!(" {mark} {}. {}", i + 1, s.title),
                style,
            )]);
            if i == step_idx {
                line = line.add_modifier(Modifier::REVERSED);
            }
            line
        })
        .collect();

    // Questions (with status) and the input line.
    let st = &m.steps[step_idx];
    let mut q_lines: Vec<Line> = Vec::new();
    if !step.questions.is_empty() {
        q_lines.push(Line::from("Questions (Ctrl-] a to answer):".bold()));
        for (i, q) in step.questions.iter().enumerate() {
            let (mark, color) = if st.answered[i] {
                ("✓", Color::Green)
            } else {
                ("?", Color::Cyan)
            };
            q_lines.push(Line::from(vec![
                Span::styled(format!(" {mark} "), Style::new().fg(color)),
                Span::raw(q.prompt.clone()),
            ]));
        }
        if let Some(input) = &m.input {
            q_lines.push(Line::from(vec![
                Span::styled(" > ", Style::new().fg(Color::Yellow).bold()),
                Span::raw(input.text.clone()),
                Span::styled("▏", Style::new().fg(Color::Yellow)),
                Span::styled(
                    "  (Enter submit · Esc cancel)",
                    Style::new().fg(Color::DarkGray),
                ),
            ]));
        }
    }
    if step_idx == m.current
        && let Some(why) = &st.last
    {
        q_lines.push(Line::from(Span::styled(
            format!("⏳ {why}"),
            Style::new().fg(Color::DarkGray),
        )));
    }

    let q_height = (q_lines.len() as u16 + 2).min(inner.height / 2);
    let [list, text, questions] = Layout::vertical([
        Constraint::Length(steps.len() as u16 + 1),
        Constraint::Min(3),
        Constraint::Length(if q_lines.is_empty() { 0 } else { q_height }),
    ])
    .areas(inner);

    f.render_widget(Paragraph::new(steps), list);
    let md: Text = tui_markdown::from_str(&step.text);
    f.render_widget(
        Paragraph::new(md)
            .wrap(Wrap { trim: false })
            .scroll((v.scroll, 0)),
        text,
    );
    if !q_lines.is_empty() {
        f.render_widget(
            Paragraph::new(q_lines)
                .wrap(Wrap { trim: false })
                .block(Block::new().borders(ratatui::widgets::Borders::TOP)),
            questions,
        );
    }
}

fn draw_console(f: &mut Frame, area: Rect, v: &View) {
    let title = if v.console_connected {
        " VM console: student@machine "
    } else {
        " VM console (connecting…) "
    };
    let block = Block::bordered()
        .title(title)
        .border_style(Style::new().fg(Color::Cyan));
    f.render_widget(PseudoTerminal::new(v.screen).block(block), area);
}

fn draw_status(f: &mut Frame, area: Rect, v: &View) {
    let m = v.model;
    let (vm, color) = match &m.vm {
        VmPhase::Booting => ("● booting".to_string(), Color::Yellow),
        VmPhase::Ready => ("● VM ready".to_string(), Color::Green),
        VmPhase::Gone(_) => ("● VM stopped".to_string(), Color::Red),
    };
    let checking = if m.checking { "  ⟳ checking" } else { "" };
    let keys = if v.prefix_pending {
        "menu: a answer · n/p next/prev step · j/k scroll · q quit · Ctrl-] send Ctrl-]".to_string()
    } else {
        "Ctrl-] menu (a answer · n/p step · j/k scroll · q quit)".to_string()
    };
    let lines = vec![
        Line::from(vec![
            Span::styled(vm, Style::new().fg(color).bold()),
            Span::styled(checking, Style::new().fg(Color::Cyan)),
            Span::raw("  "),
            Span::raw(m.status.clone()),
        ]),
        Line::from(Span::styled(
            keys,
            if v.prefix_pending {
                Style::new().fg(Color::Black).bg(Color::Yellow)
            } else {
                Style::new().fg(Color::DarkGray)
            },
        )),
    ];
    f.render_widget(Paragraph::new(lines), area);
}
