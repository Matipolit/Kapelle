//! Runs of Claude Code that aren't a conversation: asking what models
//! there are, and getting one piece of text out of a model.

use std::path::Path;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::time::timeout;

use super::{ClaudeAdapter, STREAMING, last_lines, wire};
use crate::agent::{AgentError, TextRequest};
use crate::model::{ModelInfo, SlashCommand};

/// Claude Code answers `initialize` in about a second.
const DESCRIBE_TIMEOUT: Duration = Duration::from_secs(30);
const TEXT_TIMEOUT: Duration = Duration::from_secs(120);

/// The account and the models: a streaming run that is sent `initialize`
/// and nothing else, so nothing is billed.
pub(super) async fn describe(adapter: &ClaudeAdapter) -> Result<(String, Vec<ModelInfo>), AgentError> {
    let folder = adapter.scratch_folder().map_err(|err| adapter.start_error(err))?.to_path_buf();
    initialize(adapter, &folder, wire::providers_from_initialize)
        .await
        .map_err(|err| if err.0.is_empty() { AgentError("Claude Code ended without listing its models.".into()) } else { err })
}

/// The commands Claude Code takes in a folder: they depend on the folder
/// (its `.claude/commands`, its skills). The same free run, there.
pub(super) async fn commands(adapter: &ClaudeAdapter, folder: &Path) -> Result<Vec<SlashCommand>, AgentError> {
    let pick = |line: &str| serde_json::from_str::<serde_json::Value>(line).ok().and_then(|event| wire::commands_from_initialize(&event));
    initialize(adapter, folder, pick)
        .await
        .map_err(|err| if err.0.is_empty() { AgentError("Claude Code ended without listing its commands.".into()) } else { err })
}

/// Starts Claude Code in `folder`, sends it `initialize`, and gives what
/// `pick` finds in its stdout. An empty error: it ended saying nothing.
async fn initialize<T>(adapter: &ClaudeAdapter, folder: &Path, pick: impl Fn(&str) -> Option<T>) -> Result<T, AgentError> {
    let mut command = adapter.command();
    command.args(STREAMING).args(["--permission-mode", "manual", "--model", "default"]).current_dir(folder);
    let mut child = command.spawn().map_err(|err| adapter.start_error(err))?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let mut lines = BufReader::new(child.stdout.take().expect("stdout is piped")).lines();
    let stderr = crate::task::spawn(last_lines(child.stderr.take().expect("stderr is piped")));
    let answer = timeout(DESCRIBE_TIMEOUT, async {
        stdin.write_all(format!("{}\n", wire::initialize_line()).as_bytes()).await.ok()?;
        stdin.flush().await.ok()?;
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(found) = pick(&line) {
                return Some(found);
            }
        }
        None
    })
    .await;
    // Closing stdin ends the run.
    drop(stdin);
    if timeout(adapter.graces.close, child.wait()).await.is_err() {
        let _ = child.start_kill();
    }
    match answer {
        Ok(Some(found)) => Ok(found),
        Ok(None) => Err(AgentError(stderr.await.unwrap_or_default())),
        Err(_) => Err(AgentError("Claude Code didn't answer.".into())),
    }
}

/// One answer from `request.model` to `request.input`, with no tools, none
/// of the user's settings, and nothing kept in Claude Code's history.
pub(super) async fn generate_text(adapter: &ClaudeAdapter, request: TextRequest) -> Result<String, AgentError> {
    let mut command = adapter.command();
    command
        .args(["-p", "--model", &request.model, "--output-format", "json", "--tools", ""])
        .args(["--system-prompt", &request.instructions])
        .args(["--no-session-persistence", "--strict-mcp-config", "--setting-sources", ""])
        .current_dir(adapter.scratch_folder().map_err(|err| adapter.start_error(err))?);
    let mut child = command.spawn().map_err(|err| adapter.start_error(err))?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let run = async {
        // A process that ends early closes the pipe; its output says why.
        let _ = stdin.write_all(request.input.as_bytes()).await;
        drop(stdin);
        child.wait_with_output().await
    };
    let output = match timeout(TEXT_TIMEOUT, run).await {
        Ok(Ok(output)) => output,
        Ok(Err(err)) => return Err(AgentError(format!("Claude Code couldn't be read: {err}"))),
        Err(_) => return Err(AgentError("Claude Code took too long.".into())),
    };
    let answer: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
    match answer["result"].as_str() {
        Some(text) if output.status.success() && answer["is_error"].as_bool() != Some(true) => Ok(text.to_string()),
        said => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let why = stderr.lines().last().or(said).filter(|why| !why.is_empty()).unwrap_or("Claude Code gave no answer.");
            Err(AgentError(why.to_string()))
        }
    }
}
