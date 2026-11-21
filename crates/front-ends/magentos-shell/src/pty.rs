//! One terminal and the program running in it, behind async channels.
//!
//! `portable-pty` reads and writes blocking, so each direction runs on a
//! blocking thread of its own, and so does the wait for the program to end.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::{mpsc, oneshot};

/// Bytes read from the terminal at once.
const READ_CHUNK: usize = 16 * 1024;
/// Chunks of output waiting for the socket before the reader waits too.
const OUTPUT_BACKLOG: usize = 64;

/// What a session runs, and the environment it runs with. Nothing of the
/// server's own environment reaches it.
pub struct Launch {
    /// The program, such as `/bin/bash`.
    pub program: PathBuf,
    /// Its working and home directory.
    pub home: PathBuf,
    /// Every variable it sees.
    pub env: BTreeMap<String, OsString>,
    /// Terminal width in columns.
    pub cols: u16,
    /// Terminal height in rows.
    pub rows: u16,
}

/// A running program in its terminal.
pub struct Pty {
    master: Box<dyn MasterPty + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    /// Keystrokes for the program.
    pub input: mpsc::UnboundedSender<Vec<u8>>,
    /// What the program writes; closed when the terminal has nothing more.
    pub output: mpsc::Receiver<Vec<u8>>,
}

/// The program's exit code once it ends, `None` when a signal ended it.
pub type Exit = oneshot::Receiver<Option<u32>>;

impl Pty {
    /// Starts `launch.program` in a new terminal.
    pub fn spawn(launch: Launch) -> std::io::Result<(Self, Exit)> {
        let pair = native_pty_system()
            .openpty(size(launch.cols, launch.rows))
            .map_err(other)?;
        let mut command = CommandBuilder::new(&launch.program);
        command.env_clear();
        for (name, value) in &launch.env {
            command.env(name, value);
        }
        command.cwd(&launch.home);
        let mut child = pair.slave.spawn_command(command).map_err(other)?;
        // The program holds the terminal now; keeping our copy of its side
        // open would keep the output from ever ending.
        drop(pair.slave);

        let killer = child.clone_killer();
        let mut reader = pair.master.try_clone_reader().map_err(other)?;
        let mut writer = pair.master.take_writer().map_err(other)?;

        let (output_tx, output) = mpsc::channel(OUTPUT_BACKLOG);
        tokio::task::spawn_blocking(move || {
            let mut buffer = vec![0; READ_CHUNK];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        if output_tx.blocking_send(buffer[..read].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });

        let (input, mut input_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        tokio::task::spawn_blocking(move || {
            while let Some(bytes) = input_rx.blocking_recv() {
                if writer
                    .write_all(&bytes)
                    .and_then(|()| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        });

        let (exit_tx, exit) = oneshot::channel();
        tokio::task::spawn_blocking(move || {
            let code = child.wait().ok().and_then(|status| {
                // portable-pty reports a signal as exit code 1 with the
                // signal's name; only a plain exit has a meaningful code.
                status.signal().is_none().then(|| status.exit_code())
            });
            let _ = exit_tx.send(code);
        });

        Ok((
            Self {
                master: pair.master,
                killer,
                input,
                output,
            },
            exit,
        ))
    }

    /// Tells the program the terminal changed size.
    pub fn resize(&self, cols: u16, rows: u16) {
        if let Err(error) = self.master.resize(size(cols, rows)) {
            tracing::debug!(%error, "resizing the terminal failed");
        }
    }
}

impl Drop for Pty {
    /// Ends the program. Closing the terminal, which follows, hangs up on
    /// whatever it started in the foreground.
    fn drop(&mut self) {
        let _ = self.killer.kill();
    }
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn other(error: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(error.to_string())
}

/// A session's home directory, removed with everything in it when dropped.
pub struct Home(PathBuf);

impl Home {
    /// Creates a fresh, private directory under `parent`.
    pub fn create(parent: &Path) -> std::io::Result<Self> {
        let path = parent.join(format!("magentos-shell-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self(path))
    }

    /// Where it is.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            tracing::warn!(%error, home = %self.0.display(), "removing a session's home failed");
        }
    }
}
