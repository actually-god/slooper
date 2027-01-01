//! v3580 (card t_1d2cbd0b): run a `.slscript` file on the open project from
//! inside slooper (docs/SCRIPTING-DESIGN.md §11).
//!
//! The action picks a file, makes the dry run `--dry-run --live` makes, and
//! asks. Only the accepted answer runs it. The run is `script_cli::execute`, as
//! for `--run-script`, on its own thread. That thread never touches `App`:
//! [`App::script_frame`] answers one call per frame on the UI thread through
//! the MCP dispatcher, so the read-only setting holds and a call sees what the
//! frame after the previous one did. No socket opens, and MCP may stay off.

use super::{App, ConfirmEffect, PendingConfirm};
use crate::mcp::script::{self, ExitCode, LogMode, Mode, Plan, Transport, TransportError};
use crate::mcp::script_cli::{execute, Cli, InProcess, Outcome};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};

/// What the user is asked about, and exactly what runs if they accept: a file
/// edited in the meantime changes nothing.
#[derive(Clone)]
pub(crate) struct ScriptJob {
    path: PathBuf,
    file: String,
    text: String,
    /// The highest mode the dry run found. The run may not go above it.
    mode: Mode,
}

enum Msg {
    Call(Value),
    Done(Outcome),
}

/// A script in progress. Dropping it stops the script: a call that was not
/// answered yet never runs.
pub(crate) struct ScriptRun {
    path: PathBuf,
    file: String,
    calls: Receiver<Msg>,
    replies: Sender<Result<Value, TransportError>>,
}

/// The script thread's end of the two channels.
struct ToUi {
    calls: Sender<Msg>,
    replies: Receiver<Result<Value, TransportError>>,
}

impl Transport for ToUi {
    fn send(&mut self, req: &Value) -> Result<Value, TransportError> {
        let gone = || TransportError::Failed("the script was stopped".into());
        self.calls.send(Msg::Call(req.clone())).map_err(|_| gone())?;
        crate::wake::ping();
        self.replies.recv().map_err(|_| gone())?
    }
}

impl ScriptRun {
    fn start(job: ScriptJob, tools: Vec<crate::mcp::ToolDef>) -> std::io::Result<ScriptRun> {
        let (calls_tx, calls) = channel();
        let (replies, replies_rx) = channel();
        let (path, file) = (job.path, job.file.clone());
        std::thread::Builder::new().name("slscript".into()).spawn(move || {
            let cli = Cli { max_mode: job.mode, log: LogMode::None, ..Cli::new(job.file) };
            let mut ui = ToUi { calls: calls_tx, replies: replies_rx };
            let out = execute(&cli, &job.text, &tools, &mut ui);
            let _ = ui.calls.send(Msg::Done(out));
            crate::wake::ping();
        })?;
        Ok(ScriptRun { path, file, calls, replies })
    }

    /// Answer the call that waits, if any. `Some` = the script is over.
    fn step(&self, app: &mut App) -> Option<Outcome> {
        match self.calls.try_recv() {
            Ok(Msg::Call(req)) => {
                let _ = self.replies.send(InProcess(app).send(&req));
                None
            }
            Ok(Msg::Done(out)) => Some(out),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Outcome {
                stdout: String::new(),
                stderr: format!("error: {}: the script runner crashed", self.file),
                exit: ExitCode::Transport.code(),
            }),
        }
    }
}

/// "It makes 3 calls: mixer.set (2), mixer.get.", in the order of first use.
fn plan_line(plan: &Plan) -> String {
    let mut tools: Vec<(&str, usize)> = Vec::new();
    for s in &plan.steps {
        match tools.iter_mut().find(|(t, _)| *t == s.tool) {
            Some((_, n)) => *n += 1,
            None => tools.push((&s.tool, 1)),
        }
    }
    // The question names the first few tools, then counts the rest.
    let shown = 6;
    let named: Vec<String> = tools
        .iter()
        .take(shown)
        .map(|(t, n)| if *n == 1 { t.to_string() } else { format!("{t} ({n})") })
        .collect();
    let more = match tools.len().saturating_sub(shown) {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    let max = plan.max_calls();
    // A loop over a live list is planned once; how often it runs is not known.
    let up_to = if max > plan.steps.len() { "up to " } else { "" };
    match max {
        0 => "It makes no calls.".into(),
        1 => format!("It makes 1 call: {}.", named.join(", ")),
        _ => format!("It makes {up_to}{max} calls: {}{more}.", named.join(", ")),
    }
}

fn mode_line(mode: Mode) -> &'static str {
    match mode {
        Mode::Read => "It only reads. Nothing changes.",
        Mode::Write => "It can change the project and your settings, and write files. Undo may not cover every change.",
        Mode::Destructive => {
            "It can delete or replace things, such as clips or the whole project. Undo may not cover every change."
        }
    }
}

#[cfg(not(test))]
pub(super) fn pick_script(app: &App, title: &str) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title(title)
        .add_filter("slooper script", &["slscript"]);
    if let Some(d) = app.pick_dir("script") {
        dlg = dlg.set_directory(d);
    }
    dlg.pick_file()
}

/// A pin cannot open the file dialog; it says here what the dialog answers.
#[cfg(test)]
pub(super) fn pick_script(_app: &App, _title: &str) -> Option<PathBuf> {
    TEST_PICK.take()
}

#[cfg(test)]
thread_local! {
    pub(super) static TEST_PICK: std::cell::Cell<Option<PathBuf>> = const { std::cell::Cell::new(None) };
}

impl App {
    pub(super) fn script_running(&self) -> bool {
        self.script_run.is_some()
    }

    /// Path and file name of the script that runs.
    pub(super) fn running_script(&self) -> Option<(&Path, &str)> {
        self.script_run.as_ref().map(|r| (r.path.as_path(), r.file.as_str()))
    }

    /// The "run script file" action: pick a file and ask, or stop the script
    /// that runs.
    pub(super) fn run_script_action(&mut self) {
        if let Some(run) = self.script_run.take() {
            self.status = format!("stopped {}: what it already changed stays", run.file);
            return;
        }
        if self.pending_confirm.is_some() {
            return;
        }
        let Some(path) = pick_script(self, "Run script file") else { return };
        self.note_dir("script", &path);
        self.ask_to_run_script(&path);
    }

    /// Dry-run `path` and raise the question, or say why it cannot run.
    pub(super) fn ask_to_run_script(&mut self, path: &Path) {
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                self.status = format!("error: {file}: cannot read script: {e}");
                return;
            }
        };
        let tools = self.mcp_tools.clone();
        // The question names the mode, so the cap is the user's answer to it.
        let dry = Cli { dry_run: true, live: true, max_mode: Mode::Destructive, ..Cli::new(file.clone()) };
        let out = execute(&dry, &text, &tools, &mut InProcess(self));
        let plan = script::parse(&text).and_then(|s| script::plan(&s, &tools, &dry.vars, dry.max_mode));
        let plan = match plan {
            Ok(p) if out.exit == 0 => p,
            _ => {
                self.status = out.stderr.trim_end().into();
                return;
            }
        };
        let what = match plan.name.as_str() {
            "" => file.clone(),
            name => format!("\u{201c}{name}\u{201d} ({file})"),
        };
        self.pending_confirm = Some(PendingConfirm {
            ask: crate::kit::ConfirmAsk {
                kind: "script_run",
                title: "Run this script?",
                body: format!("{what}\n{}\n{}", plan_line(&plan), mode_line(plan.mode_required)),
                note: Some("Run only scripts you trust. The same action stops a running script.".into()),
                confirm_label: "Run",
                alt_label: None,
                alt_hover: None,
                never_warn_label: None,
                never_warn: false,
            },
            effect: ConfirmEffect::RunScript(ScriptJob { path: path.into(), file, text, mode: plan.mode_required }),
        });
    }

    /// The accepted question.
    pub(super) fn start_script(&mut self, job: ScriptJob) {
        let file = job.file.clone();
        self.status = match ScriptRun::start(job, self.mcp_tools.clone()) {
            Ok(run) => {
                self.script_run = Some(run);
                format!("running {file}\u{2026}")
            }
            Err(e) => format!("error: {file}: cannot start the script: {e}"),
        };
    }

    /// Once per frame: one call of the running script. The last frame says how
    /// it ended, a failure in the words `--run-script` prints.
    pub(super) fn script_frame(&mut self) {
        let Some(run) = self.script_run.take() else { return };
        let Some(out) = run.step(self) else {
            self.script_run = Some(run);
            return;
        };
        self.status = if out.exit == 0 {
            let steps = serde_json::from_str::<Value>(&out.stdout).map_or(0, |v| v["steps"].as_u64().unwrap_or(0));
            format!("{} finished: {steps} step{}", run.file, if steps == 1 { "" } else { "s" })
        } else {
            out.stderr.trim_end().into()
        };
    }
}
