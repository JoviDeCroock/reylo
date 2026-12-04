//! The shell a `$(command)` in the project file runs in on Windows, which has no `sh`: Deno's
//! `deno_task_shell`, in this process, which reads sh's syntax (pipes, `&&`, `;`, variables, globs,
//! redirects) and has `cat`, `cp`, `rm`, `echo`, `head` and more of its own, so that a command
//! written for `sh -c` on macOS and Linux runs here too. `reylo shell -c <command>` runs it for the
//! type check's TypeScript side, so that every `$(…)` runs in this one shell.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use deno_task_shell::{KillSignal, ShellPipeReader, ShellPipeWriter, ShellState};

/// How a run ended: its exit code, or None where it ran past its time.
pub struct Ended {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs `command` in `cwd` with `env` alone, its standard input `NUL`, and what it printed kept;
/// past `timeout` it is stopped and its output left. Refused where the shell can't read it.
///
/// It runs on a thread of its own, with a runtime of its own, so that a caller inside a runtime
/// (an analysis running a token's command again) can run it, and the caller waits no longer than
/// `timeout`, past it and a moment for the stop: a process the command started that holds its
/// output open (a `.cmd` shim's child) is left to finish on that thread.
pub fn output(command: &str, cwd: &Path, env: &HashMap<String, String>, timeout: Duration) -> Result<Ended, String> {
    let list = deno_task_shell::parser::parse(command).map_err(|e| format!("which Reylo's shell can't read: {}", first_line(&e.to_string())))?;
    let cwd = std::path::absolute(cwd).map_err(|e| format!("which could not start: {e}"))?;
    let env: HashMap<OsString, OsString> = env.iter().map(|(k, v)| (OsString::from(k), OsString::from(v))).collect();
    let (send, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(run_in(list, env, cwd, timeout));
    });
    match ended.recv_timeout(timeout + Duration::from_secs(5)) {
        Ok(ended) => ended,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Ok(Ended { code: None, stdout: vec![], stderr: vec![] }),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err("which stopped Reylo's shell unexpectedly".into()),
    }
}

fn run_in(list: deno_task_shell::parser::SequentialList, env: HashMap<OsString, OsString>, cwd: std::path::PathBuf, timeout: Duration) -> Result<Ended, String> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| format!("which could not start: {e}"))?;
    let stdin = std::fs::File::open("NUL").map_err(|e| format!("which could not start: {e}"))?;
    let (out_reader, out_writer) = deno_task_shell::pipe();
    let (err_reader, err_writer) = deno_task_shell::pipe();
    // Read on threads of their own, never the runtime's, which then stops without waiting on them.
    let stdout = read_all(out_reader);
    let stderr = read_all(err_reader);
    // The shell's state is not Send, so it runs on this thread alone.
    // Past the timeout the run is dropped, and with its state the shell's job object, which stops
    // the process it started.
    let code = tokio::task::LocalSet::new().block_on(&rt, async {
        let state = ShellState::new(env, cwd, HashMap::new(), KillSignal::default());
        let run = deno_task_shell::execute_with_pipes(list, state, ShellPipeReader::from_std(stdin), out_writer, err_writer);
        tokio::select! {
            code = run => Some(code),
            _ = tokio::time::sleep(timeout) => None,
        }
    });
    rt.shutdown_background();
    let Some(code) = code else { return Ok(Ended { code: None, stdout: vec![], stderr: vec![] }) };
    Ok(Ended { code: Some(code), stdout: stdout.join().unwrap_or_default(), stderr: stderr.join().unwrap_or_default() })
}

/// `reylo shell -c <command>`: runs it with this process's environment, directory and standard
/// streams, and exits with its code.
pub fn run(command: &str) -> i32 {
    let list = match deno_task_shell::parser::parse(command) {
        Ok(list) => list,
        Err(e) => {
            eprintln!("reylo shell can't read {command}: {}", first_line(&e.to_string()));
            return 2;
        }
    };
    let (Ok(rt), Ok(cwd)) = (tokio::runtime::Builder::new_current_thread().enable_all().build(), std::env::current_dir()) else { return 1 };
    let env: HashMap<OsString, OsString> = std::env::vars_os().collect();
    tokio::task::LocalSet::new().block_on(&rt, async {
        let state = ShellState::new(env, cwd, HashMap::new(), KillSignal::default());
        deno_task_shell::execute_with_pipes(list, state, ShellPipeReader::stdin(), ShellPipeWriter::stdout(), ShellPipeWriter::stderr()).await
    })
}

/// A parse error's reason, without the snippet it draws under it.
fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or(text).trim_end()
}

/// Everything a pipe's writers write until the last of them closes.
fn read_all(mut reader: ShellPipeReader) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut buf = [0u8; 8192];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&buf[..n]);
        }
        bytes
    })
}
