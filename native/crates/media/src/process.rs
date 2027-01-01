use super::Cancellation;
use std::{
    io::Read,
    process::{Child, ChildStdout, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

pub(super) fn number(n: f64) -> String {
    format!("{n:.8}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

pub(super) fn bounded(input: impl Read, max: usize) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    input
        .take(max as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() > max {
        Err("Media output exceeded its size limit".into())
    } else {
        Ok(data)
    }
}

pub fn diagnostics(mut input: impl Read) -> String {
    const MAX: usize = 4096 * 4;
    let mut bytes = Vec::with_capacity(MAX + 4096);
    let mut buffer = [0; 4096];
    while let Ok(n) = input.read(&mut buffer) {
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..n]);
        if bytes.len() > MAX {
            bytes.drain(..bytes.len() - MAX);
        }
    }
    let text = String::from_utf8_lossy(&bytes);
    let first = text.char_indices().rev().nth(4095).map_or(0, |p| p.0);
    text[first..].trim().to_owned()
}

fn abort(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// The only owner of the child handle is the monitor. A cancellation or an
/// output limit breaks blocked pipe I/O *before* we join either reader.
pub(super) fn run<T: Send>(
    cmd: &mut Command,
    timeout: Duration,
    cancel: &Cancellation,
    consume: impl FnOnce(ChildStdout) -> Result<T, String> + Send,
) -> Result<T, String> {
    cancel.check()?;
    let start = Instant::now();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start media process: {e}"))?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let failed = AtomicBool::new(false);
    thread::scope(|scope| {
        let errors = thread::Builder::new()
            .spawn_scoped(scope, || diagnostics(stderr))
            .map_err(|e| {
                abort(&mut child);
                e.to_string()
            })?;
        let output = thread::Builder::new()
            .spawn_scoped(scope, || {
                let result = consume(stdout);
                if result.is_err() {
                    failed.store(true, Ordering::Release);
                }
                result
            })
            .map_err(|e| {
                abort(&mut child);
                e.to_string()
            })?;
        let status = loop {
            if let Err(e) = cancel.check() {
                break Err(e);
            }
            if start.elapsed() >= timeout {
                break Err("Media process timed out".to_string());
            }
            if failed.load(Ordering::Acquire) {
                // The reader owns the original error in this branch only.
                break Ok(None);
            }
            match child.try_wait() {
                Ok(Some(status)) => break Ok(Some(status)),
                Ok(None) => thread::sleep(Duration::from_millis(5)),
                Err(e) => break Err(e.to_string()),
            }
        };
        if !matches!(status, Ok(Some(_))) {
            abort(&mut child);
        }
        let result = output.join().map_err(|_| "Media reader failed")?;
        let tail = errors
            .join()
            .map_err(|_| "Media diagnostics reader failed")?;
        cancel.check()?;
        // Killing a timed-out process can itself cause the reader to report
        // unexpected EOF. Preserve the monitor decision made before abort.
        let status = status?;
        let value = result?;
        if let Some(status) = status && !status.success() {
            return Err(if tail.is_empty() {
                format!("Media process exited with {status}")
            } else {
                tail
            });
        }
        Ok(value)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_diagnostics_and_numeric_format() {
        let data = "声".repeat(7000) + "tail";
        let msg = diagnostics(data.as_bytes());
        assert_eq!(msg.chars().count(), 4096);
        assert!(msg.ends_with("tail"));
        assert!(bounded(&[0; 5][..], 4).is_err());
        assert_eq!(number(0.0), "0");
        assert_eq!(number(1600.0), "1600");
        assert_eq!(number(2.0 / 3.0), "0.66666667");
    }
}
