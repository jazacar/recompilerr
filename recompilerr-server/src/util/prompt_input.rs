//! Gives a prompt to an AI CLI through its standard input. Never pass one as an argument: Linux
//! refuses to start a process with an argument over 128 KiB, and every user can read the arguments.

use std::future::Future;
use std::pin::pin;
use std::process::{Output, Stdio};

use tokio::io::AsyncWriteExt;
use tokio::process::{ChildStdin, Command};

/// Like `Command::output`, for a command that reads `prompt`.
pub async fn output_with_prompt(cmd: &mut Command, prompt: &str) -> std::io::Result<Output> {
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    let stdin = child.stdin.take();
    write_while(stdin, prompt, child.wait_with_output()).await
}

/// Writes `prompt` while `process` runs, and closes `stdin` after it. The end of `process` also ends
/// the writing: a program that ends early, or that never reads, must not block it.
pub async fn write_while<T>(
    stdin: Option<ChildStdin>,
    prompt: &str,
    process: impl Future<Output = T>,
) -> T {
    let write = async move {
        if let Some(mut stdin) = stdin {
            // It only fails if nothing reads it any more, and then the process tells why
            let _ = stdin.write_all(prompt.as_bytes()).await;
        }
    };
    let mut process = pin!(process);
    tokio::select! {
        result = &mut process => result,
        () = write => process.await,
    }
}
