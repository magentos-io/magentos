//! Child processes the runner starts: a harness or a check.
//!
//! Each one runs in its own process group, so stopping it also stops the tools
//! it started. Its output goes to a log file; the runner counts the lines that
//! carry something, which is how a harness shows activity, and keeps the last
//! ones to quote a failure.

use std::{
    collections::VecDeque,
    fmt, io,
    path::PathBuf,
    process::{ExitStatus, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use tokio::{
    fs::{File, OpenOptions},
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::{mpsc, watch},
    task::JoinHandle,
    time::timeout,
};

use magentos_contracts::OutputSource;

use crate::{live::Live, messages::asks_for_reply, secrets::Redactor};

/// Lines of output kept to quote a failure.
pub const TAIL_LINES: usize = 80;
/// How long output may still arrive after the process exited, from tools it
/// left behind holding the pipe open.
const DRAIN: Duration = Duration::from_secs(2);
/// Longest piece of a line held in memory; a longer line is read in pieces.
const MAX_LINE: u64 = 1024 * 1024;

/// What to start.
#[derive(Clone, Default)]
pub struct Spec {
    /// The program.
    pub program: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Directory it runs in.
    pub cwd: PathBuf,
    /// Variables added to the inherited environment.
    pub env: Vec<(String, String)>,
    /// Inherited variables removed from its environment.
    pub env_remove: Vec<String>,
    /// Text written to its standard input, which is then closed.
    pub stdin: Option<String>,
    /// Leave standard input open after `stdin`, for [`Process::take_input`].
    pub keep_stdin: bool,
    /// Replaces secret values in its output before the log and the tail
    /// see it.
    pub redactor: Redactor,
    /// File its standard output and error are appended to.
    pub log: PathBuf,
    /// Where its output is also shown while it runs.
    pub live: Option<(Live, OutputSource)>,
}

/// Shows variable names only: values can be secrets.
impl fmt::Debug for Spec {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Spec")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("cwd", &self.cwd)
            .field(
                "env",
                &self.env.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            )
            .field("env_remove", &self.env_remove)
            .field("log", &self.log)
            .finish_non_exhaustive()
    }
}

/// A started process.
pub struct Process {
    child: Child,
    input: Option<mpsc::UnboundedSender<String>>,
    turns: watch::Receiver<Turns>,
    lines: Arc<AtomicU64>,
    tail: Arc<Mutex<VecDeque<String>>>,
    copiers: Vec<JoinHandle<()>>,
}

impl Process {
    /// Starts `spec`.
    pub async fn spawn(spec: &Spec) -> io::Result<Self> {
        if let Some(parent) = spec.log.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&spec.log)
            .await?;
        let log = Arc::new(tokio::sync::Mutex::new(log));

        let mut command = Command::new(&spec.program);
        command
            .args(&spec.args)
            .current_dir(&spec.cwd)
            .envs(spec.env.iter().map(|(name, value)| (name, value)))
            .stdin(if spec.stdin.is_some() || spec.keep_stdin {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for name in &spec.env_remove {
            command.env_remove(name);
        }
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command.spawn().map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("cannot start {}: {error}", spec.program),
            )
        })?;

        let mut input = None;
        if let Some(mut stdin) = child.stdin.take() {
            let (sender, mut more) = mpsc::unbounded_channel::<String>();
            if let Some(first) = spec.stdin.clone() {
                let _ = sender.send(first);
            }
            // Otherwise dropping the sender closes it after the first text.
            input = spec.keep_stdin.then_some(sender);
            tokio::spawn(async move {
                while let Some(text) = more.recv().await {
                    // A harness that exits without reading its input is not
                    // an error of the runner's.
                    if stdin.write_all(text.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
        let (turned, turns) = watch::channel(Turns::default());
        let turned = Arc::new(turned);
        let lines = Arc::new(AtomicU64::new(0));
        let tail = Arc::new(Mutex::new(VecDeque::new()));
        let mut copiers = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            copiers.push(tokio::spawn(copy(
                stdout,
                log.clone(),
                lines.clone(),
                tail.clone(),
                spec.redactor.clone(),
                spec.live.clone(),
                turned.clone(),
            )));
        }
        if let Some(stderr) = child.stderr.take() {
            copiers.push(tokio::spawn(copy(
                stderr,
                log,
                lines.clone(),
                tail.clone(),
                spec.redactor.clone(),
                spec.live.clone(),
                turned.clone(),
            )));
        }
        Ok(Self {
            child,
            input,
            turns,
            lines,
            tail,
            copiers,
        })
    }

    /// The standard input kept open by [`Spec::keep_stdin`], and the turns
    /// the harness ended. Dropping the sender closes the input; the caller
    /// must, or the harness waits for more.
    pub fn take_input(
        &mut self,
    ) -> Option<(mpsc::UnboundedSender<String>, watch::Receiver<Turns>)> {
        self.input.take().map(|input| (input, self.turns.clone()))
    }

    /// The count of non-blank output lines so far, shared with the process.
    pub fn lines(&self) -> Arc<AtomicU64> {
        self.lines.clone()
    }

    /// The last lines of output.
    pub fn tail(&self) -> String {
        let tail = self
            .tail
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        tail.iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Waits for the process to exit and its output to be written.
    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        let status = self.child.wait().await?;
        for copier in self.copiers.drain(..) {
            let abort = copier.abort_handle();
            if timeout(DRAIN, copier).await.is_err() {
                abort.abort();
            }
        }
        Ok(status)
    }

    /// Asks the whole process group to stop, then kills it after `grace`.
    pub async fn terminate(&mut self, grace: Duration) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        let pid = self.child.id();
        signal_group(pid, false).await;
        if timeout(grace, self.child.wait()).await.is_err() {
            signal_group(pid, true).await;
            let _ = self.child.kill().await;
        }
        let _ = self.wait().await;
    }
}

#[cfg(unix)]
async fn signal_group(pid: Option<u32>, kill: bool) {
    use nix::{
        sys::signal::{Signal, killpg},
        unistd::Pid,
    };

    let Some(pid) = pid.and_then(|pid| i32::try_from(pid).ok()) else {
        return;
    };
    let signal = if kill {
        Signal::SIGKILL
    } else {
        Signal::SIGTERM
    };
    // The group may already be gone; there is nothing left to stop then.
    let _ = killpg(Pid::from_raw(pid), signal);
}

#[cfg(not(unix))]
async fn signal_group(pid: Option<u32>, _kill: bool) {
    // Windows has no signals to ask politely: `taskkill /T` ends the process
    // and everything it started.
    if let Some(pid) = pid {
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
}

/// The turns a `stream-json` harness ended so far.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Turns {
    /// How many.
    pub ended: u64,
    /// Whether the last one ended on a question for the people watching.
    pub asks: bool,
    /// What the model said to end the last one.
    pub reply: String,
}

/// When `line` is the `result` that ends a turn of `stream-json` output,
/// what the model said to end it.
fn ends_a_turn(line: &str) -> Option<String> {
    if !line.contains("\"result\"") {
        return None;
    }
    let value = serde_json::from_str::<serde_json::Value>(line).ok()?;
    (value["type"] == "result").then(|| value["result"].as_str().unwrap_or_default().to_owned())
}

async fn copy(
    reader: impl AsyncRead + Unpin,
    log: Arc<tokio::sync::Mutex<File>>,
    lines: Arc<AtomicU64>,
    tail: Arc<Mutex<VecDeque<String>>>,
    redactor: Redactor,
    live: Option<(Live, OutputSource)>,
    turned: Arc<watch::Sender<Turns>>,
) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut reader)
            .take(MAX_LINE)
            .read_until(b'\n', &mut line)
            .await
        {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if !redactor.is_empty() {
            let redacted = redactor
                .redact(&String::from_utf8_lossy(&line))
                .into_owned();
            line = redacted.into_bytes();
        }
        // A full disk must not stop the harness; the log is best effort.
        let _ = log.lock().await.write_all(&line).await;
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end();
        if text.trim().is_empty() {
            continue;
        }
        lines.fetch_add(1, Ordering::Relaxed);
        if let Some(reply) = ends_a_turn(text) {
            turned.send_modify(|turns| {
                turns.ended += 1;
                turns.asks = asks_for_reply(&reply);
                turns.reply = reply;
            });
        }
        if let Some((live, source)) = &live {
            live.line(*source, text);
        }
        let mut tail = tail.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if tail.len() == TAIL_LINES {
            tail.pop_front();
        }
        tail.push_back(text.to_owned());
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::Instant;

    use super::*;

    fn spec(script: &str) -> Spec {
        let dir = std::env::temp_dir().join(format!("magentos-process-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Spec {
            program: "sh".to_owned(),
            args: vec!["-c".to_owned(), script.to_owned()],
            log: dir.join("out.log"),
            cwd: dir,
            ..Spec::default()
        }
    }

    #[tokio::test]
    async fn output_is_logged_counted_and_kept() {
        let spec = Spec {
            env: vec![("GREETING".to_owned(), "hello".to_owned())],
            stdin: Some("from stdin\n".to_owned()),
            ..spec("echo $GREETING; echo; cat; echo oops >&2; exit 3")
        };
        let mut process = Process::spawn(&spec).await.unwrap();

        let status = process.wait().await.unwrap();

        assert_eq!(status.code(), Some(3));
        assert_eq!(process.lines().load(Ordering::Relaxed), 3);
        let log = std::fs::read_to_string(&spec.log).unwrap();
        assert!(log.contains("hello\n\nfrom stdin\n"));
        assert!(process.tail().contains("oops"));
    }

    #[tokio::test]
    async fn removed_variables_do_not_reach_the_process() {
        let spec = Spec {
            env_remove: vec!["HOME".to_owned()],
            ..spec("echo home=${HOME:-none}")
        };
        let mut process = Process::spawn(&spec).await.unwrap();
        process.wait().await.unwrap();

        assert_eq!(process.tail(), "home=none");
    }

    #[tokio::test]
    async fn terminate_stops_the_whole_group() {
        let mut process = Process::spawn(&spec("sleep 60 & sleep 60; wait"))
            .await
            .unwrap();
        let started = Instant::now();

        process.terminate(Duration::from_secs(5)).await;

        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
