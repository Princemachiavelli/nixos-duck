//! The lesson state machine. Pure: no I/O, no clocks (time comes in events),
//! so it is unit-testable. The runtime turns `Effect`s into work and feeds
//! results back as `Event`s.

use crate::manifest::Manifest;
use std::time::Duration;

/// How often the current step is re-checked while the student works.
pub const RECHECK: Duration = Duration::from_secs(5);
/// After Enter in the console (a command probably ran), check sooner.
pub const AFTER_ENTER: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, PartialEq)]
pub enum VmPhase {
    Booting,
    Ready,
    Gone(String),
}

#[derive(Debug, Clone, Default)]
pub struct StepState {
    pub checks_ok: bool,
    pub answered: Vec<bool>,
    /// Last check outcome message (why it's not done yet).
    pub last: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Input {
    pub question: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Answer,
    Next,
    Prev,
    Quit,
}

#[derive(Debug, Clone)]
pub enum Event {
    ShellReady,
    VmGone(String),
    /// Periodic; `now` is time since start.
    Tick(Duration),
    /// The student pressed Enter in the console.
    Enter(Duration),
    Checked {
        step: usize,
        result: Result<(), String>,
    },
    Answered {
        step: usize,
        question: usize,
        correct: bool,
    },
    Command(Command),
    InputChar(char),
    InputBackspace,
    InputSubmit,
    InputCancel,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Populate,
    RunChecks(usize),
    CheckAnswer {
        step: usize,
        question: usize,
        answer: String,
    },
    Quit,
}

pub struct Model {
    pub steps: Vec<StepState>,
    has_checks: Vec<bool>,
    /// First step not yet done (== steps.len() when the lesson is complete).
    pub current: usize,
    /// Step shown in the lesson pane.
    pub viewing: usize,
    pub vm: VmPhase,
    pub checking: bool,
    next_check: Duration,
    now: Duration,
    pub input: Option<Input>,
    pub status: String,
    pub quit: bool,
    populated: bool,
}

impl Model {
    pub fn new(m: &Manifest) -> Self {
        Model {
            steps: m
                .steps
                .iter()
                .map(|s| StepState {
                    answered: vec![false; s.questions.len()],
                    ..Default::default()
                })
                .collect(),
            has_checks: m.steps.iter().map(|s| s.has_checks()).collect(),
            current: 0,
            viewing: 0,
            vm: VmPhase::Booting,
            checking: false,
            next_check: Duration::ZERO,
            now: Duration::ZERO,
            input: None,
            status: "Booting the VM…".into(),
            quit: false,
            populated: false,
        }
    }

    pub fn step_done(&self, i: usize) -> bool {
        let s = &self.steps[i];
        (!self.has_checks[i] || s.checks_ok) && s.answered.iter().all(|a| *a)
    }

    pub fn finished(&self) -> bool {
        self.current >= self.steps.len()
    }

    fn first_unanswered(&self, step: usize) -> Option<usize> {
        self.steps[step].answered.iter().position(|a| !a)
    }

    /// Move `current` past completed steps; the lesson pane follows if it
    /// was showing the current step.
    fn advance(&mut self) {
        let following = self.viewing == self.current;
        while !self.finished() && self.step_done(self.current) {
            self.current += 1;
        }
        if following {
            self.viewing = self.current.min(self.steps.len() - 1);
        }
        self.next_check = self.now; // check the new step right away
        if self.finished() {
            self.status = "🦆 Lesson complete! Quack.".into();
        }
    }

    pub fn update(&mut self, ev: Event) -> Vec<Effect> {
        let mut fx = Vec::new();
        match ev {
            Event::ShellReady => {
                self.vm = VmPhase::Ready;
                self.status = "VM ready. Follow the lesson on the left.".into();
                if !self.populated {
                    self.populated = true;
                    fx.push(Effect::Populate);
                }
                self.advance(); // steps without checks/questions complete immediately
            }
            Event::VmGone(why) => {
                self.status = format!("VM stopped: {why}");
                self.vm = VmPhase::Gone(why);
            }
            Event::Tick(now) => {
                self.now = now;
                if self.vm == VmPhase::Ready
                    && !self.checking
                    && !self.finished()
                    && self.has_checks[self.current]
                    && now >= self.next_check
                {
                    self.checking = true;
                    self.next_check = now + RECHECK;
                    fx.push(Effect::RunChecks(self.current));
                }
            }
            Event::Enter(now) => {
                self.now = now;
                self.next_check = self.next_check.min(now + AFTER_ENTER);
            }
            Event::Checked { step, result } => {
                self.checking = false;
                if step == self.current && !self.finished() {
                    match result {
                        Ok(()) => {
                            self.steps[step].checks_ok = true;
                            self.steps[step].last = None;
                            if self.step_done(step) {
                                self.status = format!("✅ Step {} done: {}", step + 1, "nice!");
                            } else {
                                self.status =
                                    "Checks pass. Now answer the questions (Ctrl-] a).".into();
                            }
                            self.advance();
                        }
                        Err(why) => self.steps[step].last = Some(why),
                    }
                }
            }
            Event::Answered {
                step,
                question,
                correct,
            } => {
                if correct {
                    self.steps[step].answered[question] = true;
                    self.status = "✅ Correct!".into();
                    if let Some(next) = self.first_unanswered(step) {
                        self.input = Some(Input {
                            question: next,
                            text: String::new(),
                        });
                    }
                    self.advance();
                } else {
                    self.status = "❌ Not quite. Look again, then try once more.".into();
                    self.input = Some(Input {
                        question,
                        text: String::new(),
                    });
                }
            }
            Event::Command(c) => match c {
                Command::Answer => {
                    let step = self.viewing;
                    match self.first_unanswered(step) {
                        Some(q) if step <= self.current => {
                            self.input = Some(Input {
                                question: q,
                                text: String::new(),
                            })
                        }
                        Some(_) => self.status = "Finish the earlier steps first.".into(),
                        None => self.status = "No open questions in this step.".into(),
                    }
                }
                Command::Next => {
                    if self.viewing + 1 < self.steps.len() && self.viewing < self.current {
                        self.viewing += 1;
                    }
                }
                Command::Prev => self.viewing = self.viewing.saturating_sub(1),
                Command::Quit => {
                    self.quit = true;
                    fx.push(Effect::Quit);
                }
            },
            Event::InputChar(c) => {
                if let Some(i) = &mut self.input {
                    i.text.push(c);
                }
            }
            Event::InputBackspace => {
                if let Some(i) = &mut self.input {
                    i.text.pop();
                }
            }
            Event::InputCancel => self.input = None,
            Event::InputSubmit => {
                if let Some(i) = self.input.take() {
                    self.status = "Checking your answer…".into();
                    fx.push(Effect::CheckAnswer {
                        step: self.viewing,
                        question: i.question,
                        answer: i.text,
                    });
                }
            }
        }
        fx
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> Manifest {
        serde_json::from_str(
            r#"{"lesson":"l","title":"T","vm":"/v","studentFlake":"/f","start":"/s",
                "steps":[
                  {"title":"one","text":"","checks":["a"]},
                  {"title":"two","text":"","questions":[{"prompt":"q1","answerFrom":"x"},{"prompt":"q2","answerFrom":"y"}]},
                  {"title":"three","text":"","hostHttp":[{"port":1,"path":"/","contains":"x"}]}
                ]}"#,
        )
        .unwrap()
    }

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn boot_populates_once_and_checks_current_step() {
        let mut m = Model::new(&manifest());
        assert!(
            m.update(Event::Tick(secs(1))).is_empty(),
            "no checks while booting"
        );
        assert_eq!(m.update(Event::ShellReady), vec![Effect::Populate]);
        assert_eq!(m.update(Event::Tick(secs(2))), vec![Effect::RunChecks(0)]);
        // In flight: no second run.
        assert!(m.update(Event::Tick(secs(3))).is_empty());
        assert!(m.update(Event::ShellReady).is_empty(), "populate only once");
    }

    #[test]
    fn failing_check_retries_later_and_enter_hurries_it() {
        let mut m = Model::new(&manifest());
        m.update(Event::ShellReady);
        m.update(Event::Tick(secs(10)));
        m.update(Event::Checked {
            step: 0,
            result: Err("nope".into()),
        });
        assert_eq!(m.steps[0].last.as_deref(), Some("nope"));
        assert!(m.update(Event::Tick(secs(11))).is_empty(), "waits RECHECK");
        m.update(Event::Enter(secs(11)));
        assert_eq!(m.update(Event::Tick(secs(13))), vec![Effect::RunChecks(0)]);
    }

    #[test]
    fn question_step_needs_all_answers_and_never_runs_checks() {
        let mut m = Model::new(&manifest());
        m.update(Event::ShellReady);
        m.update(Event::Tick(secs(1)));
        m.update(Event::Checked {
            step: 0,
            result: Ok(()),
        });
        assert_eq!((m.current, m.viewing), (1, 1));
        assert!(
            m.update(Event::Tick(secs(30))).is_empty(),
            "question step has no checks"
        );

        m.update(Event::Command(Command::Answer));
        assert_eq!(
            m.input,
            Some(Input {
                question: 0,
                text: String::new()
            })
        );
        for c in "caddy".chars() {
            m.update(Event::InputChar(c));
        }
        let fx = m.update(Event::InputSubmit);
        assert_eq!(
            fx,
            vec![Effect::CheckAnswer {
                step: 1,
                question: 0,
                answer: "caddy".into()
            }]
        );

        m.update(Event::Answered {
            step: 1,
            question: 0,
            correct: false,
        });
        assert_eq!(m.current, 1, "wrong answer does not advance");
        m.update(Event::Answered {
            step: 1,
            question: 0,
            correct: true,
        });
        assert_eq!(
            m.input.as_ref().map(|i| i.question),
            Some(1),
            "next question opens"
        );
        assert_eq!(m.current, 1);
        m.update(Event::Answered {
            step: 1,
            question: 1,
            correct: true,
        });
        assert_eq!(m.current, 2);
        assert_eq!(m.update(Event::Tick(secs(31))), vec![Effect::RunChecks(2)]);
        m.update(Event::Checked {
            step: 2,
            result: Ok(()),
        });
        assert!(m.finished());
        assert_eq!(m.viewing, 2, "stays on the last step");
    }

    #[test]
    fn stale_check_results_are_ignored() {
        let mut m = Model::new(&manifest());
        m.update(Event::ShellReady);
        m.update(Event::Checked {
            step: 2,
            result: Ok(()),
        });
        assert!(!m.steps[2].checks_ok);
    }

    #[test]
    fn cannot_browse_past_current_step() {
        let mut m = Model::new(&manifest());
        m.update(Event::Command(Command::Next));
        assert_eq!(m.viewing, 0);
    }
}
