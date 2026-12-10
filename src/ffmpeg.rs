//! Running ffmpeg as a child process.
//!
//! Pipes are serviced by plain OS threads, not Tokio tasks: on Windows, Tokio's
//! async child pipes stall after the first picture and the live view freezes.

use std::io::{BufRead, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{SyncSender, TrySendError};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub fn command(ffmpeg: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(ffmpeg);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// `ffmpeg -version` first line, or None when ffmpeg cannot be run.
pub fn version(ffmpeg: &str) -> Option<String> {
    let output = command(ffmpeg).arg("-version").output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines().next().map(|line| line.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Push {
    Queued,
    Full,
    Gone,
}

/// A long-running ffmpeg with bytes in on stdin and a callback for stdout chunks.
pub struct Pipe {
    child: Child,
    input: Option<SyncSender<Vec<u8>>>,
}

impl Pipe {
    pub fn spawn(
        ffmpeg: &str,
        args: &[String],
        label: &str,
        mut on_output: impl FnMut(&[u8]) + Send + 'static,
    ) -> std::io::Result<Self> {
        let mut child = command(ffmpeg)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().expect("stdin");
        let mut stdout = child.stdout.take().expect("stdout");
        if let Some(stderr) = child.stderr.take() {
            let label = label.to_string();
            std::thread::spawn(move || {
                for line in std::io::BufReader::new(stderr).lines() {
                    match line {
                        Ok(line) if !line.trim().is_empty() => {
                            tracing::debug!(target: "ffmpeg", "[{label}] {line}")
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            });
        }
        let (input, queue) = std::sync::mpsc::sync_channel::<Vec<u8>>(64);
        std::thread::spawn(move || {
            while let Ok(chunk) = queue.recv() {
                if stdin.write_all(&chunk).is_err() || stdin.flush().is_err() {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 65_536];
            loop {
                match stdout.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => on_output(&buf[..n]),
                }
            }
        });
        Ok(Self {
            child,
            input: Some(input),
        })
    }

    /// Queue bytes for ffmpeg without waiting. When ffmpeg falls behind the
    /// chunk is dropped and `Full` is returned, so the caller can resync.
    pub fn push(&self, chunk: Vec<u8>) -> Push {
        match &self.input {
            Some(input) => match input.try_send(chunk) {
                Ok(()) => Push::Queued,
                Err(TrySendError::Full(_)) => Push::Full,
                Err(TrySendError::Disconnected(_)) => Push::Gone,
            },
            None => Push::Gone,
        }
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        self.input.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Run ffmpeg to completion on a blocking thread.
pub async fn run(ffmpeg: &str, args: Vec<String>) -> Result<(), String> {
    let ffmpeg = ffmpeg.to_string();
    tokio::task::spawn_blocking(move || {
        let output = command(&ffmpeg)
            .args(&args)
            .stdin(Stdio::null())
            .output()
            .map_err(|err| err.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            let err = String::from_utf8_lossy(&output.stderr);
            Err(err
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("ffmpeg failed")
                .to_string())
        }
    })
    .await
    .map_err(|err| err.to_string())?
}

/// Pull complete JPEG images out of an MJPEG byte stream.
pub fn take_jpegs(buf: &mut Vec<u8>) -> Vec<Vec<u8>> {
    let mut images = Vec::new();
    loop {
        let Some(start) = buf.windows(2).position(|pair| pair == [0xFF, 0xD8]) else {
            if buf.len() > 1 {
                let keep = buf.len() - 1;
                buf.drain(..keep);
            }
            break;
        };
        if start > 0 {
            buf.drain(..start);
        }
        let Some(end) = buf.windows(2).position(|pair| pair == [0xFF, 0xD9]) else {
            break;
        };
        images.push(buf.drain(..end + 2).collect());
    }
    if buf.len() > 10_000_000 {
        buf.clear();
    }
    images
}

pub fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}
