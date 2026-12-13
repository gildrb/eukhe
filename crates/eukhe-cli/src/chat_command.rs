//! `chat`: the chat memory from the command line -- the view the agent sees,
//! its status, the browse page, and history imports. Reading never takes
//! ownership of the chat (a short-lived command must not run the
//! compactor); an import first makes sure the daemon runs, so its
//! always-on supervisor owns the chat and summarizes the imported history
//! in the background.

use std::path::PathBuf;

use crate::public_command::{finish, parse_subcommand, run_parsed, ArgumentError, CommandOptions};

/// The parsed `chat` invocation.
#[derive(Debug, PartialEq, Eq)]
enum ChatCommand {
    View,
    Status { json: bool },
    Browse { out: Option<String> },
    ImportSessions { paths: Vec<String> },
}

/// Parse the subcommand and its flags.
fn parse_chat_command(args: &[String]) -> Result<ChatCommand, ArgumentError> {
    let (
        spec,
        CommandOptions {
            json,
            out,
            mut operands,
        },
    ) = parse_subcommand("chat", args)?;
    match (spec.path[1], operands.as_slice()) {
        ("view", []) if !json && out.is_none() => Ok(ChatCommand::View),
        ("status", []) if out.is_none() => Ok(ChatCommand::Status { json }),
        ("browse", []) if !json => Ok(ChatCommand::Browse { out }),
        ("import", [kind, _, ..]) if kind == "sessions" && !json && out.is_none() => {
            operands.remove(0);
            Ok(ChatCommand::ImportSessions { paths: operands })
        }
        _ => Err(ArgumentError::Usage(spec.usage)),
    }
}

/// Run the `chat` command; returns the process exit code.
pub fn run_chat_command(args: &[String]) -> i32 {
    run_parsed("chat", parse_chat_command(args), |command| {
        let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        else {
            eprintln!("Error: could not start the chat runtime.");
            return 1;
        };
        finish(runtime.block_on(run(command)))
    })
}

async fn run(command: ChatCommand) -> anyhow::Result<()> {
    let agent_dir = crate::config::get_agent_dir();
    let dir = eukhe_core::memory::chat_dir(&agent_dir);
    match command {
        ChatCommand::View => {
            let view = eukhe_core::memory::read_view(&dir).await?;
            println!("{}", view.text);
            Ok(())
        }
        ChatCommand::Status { json } => {
            let view = eukhe_core::memory::read_view(&dir).await?;
            if json {
                let document = serde_json::json!({
                    "dir": dir,
                    "messages": view.messages,
                    "summaries": view.summaries,
                    "viewLines": view.view_lines,
                    "viewBytes": view.view_bytes,
                    "unsummarized": view.unsummarized,
                    "owner": view.live,
                });
                crate::json_out::print_json_document(&document).map_err(anyhow::Error::msg)?;
            } else {
                println!("Chat:          {}", dir.display());
                println!("Messages:      {}", view.messages);
                println!("Summaries:     {}", view.summaries);
                println!(
                    "View:          {} lines, {} bytes",
                    view.view_lines, view.view_bytes
                );
                println!("Unsummarized:  {}", view.unsummarized);
                println!(
                    "Owner:         {}",
                    if view.live {
                        "running"
                    } else {
                        "none (the next session takes over)"
                    }
                );
            }
            Ok(())
        }
        ChatCommand::Browse { out } => {
            let out = out.map_or_else(
                || dir.join("browse.html"),
                |out| crate::config::expand_tilde_path(&out),
            );
            let summary = eukhe_core::memory::write_browse_page(&dir, &out).await?;
            println!(
                "Wrote {} ({} messages, {} summaries, view {} lines{})",
                out.display(),
                summary.messages,
                summary.nodes,
                summary.view_lines,
                if summary.live_view { ", live" } else { "" }
            );
            Ok(())
        }
        ChatCommand::ImportSessions { paths } => {
            let paths: Vec<PathBuf> = paths
                .iter()
                .map(|path| crate::config::expand_tilde_path(path))
                .collect();
            let memory = open_through_daemon(&agent_dir).await?;
            let report = eukhe_core::memory::import_sessions(&memory, &paths).await?;
            println!(
                "Imported {} messages from {} sessions ({} skipped)",
                report.count, report.sessions, report.skipped
            );
            Ok(())
        }
    }
}

/// Start the daemon when it is not running (its supervisor claims the chat
/// at boot), then open the chat: as the supervisor's client, or as the
/// owner when another process held the chat first.
async fn open_through_daemon(
    agent_dir: &std::path::Path,
) -> anyhow::Result<eukhe_core::memory::Memory> {
    let socket = eukhe_client::paths::resolve_daemon_socket_path(None);
    let cwd = std::env::current_dir()?;
    let ready = crate::interactive_mode::ensure_daemon_running(
        &socket,
        &cwd,
        eukhe_client::daemon_build::Caller::Interactive,
    )
    .await?;
    if let Some(notice) = ready.notice() {
        eprintln!("{notice}");
    }
    eukhe_core::memory::Memory::open(
        eukhe_core::memory::chat_dir(agent_dir),
        std::sync::Arc::new(eukhe_core::memory::SettingsSummarizer::in_process(
            agent_dir.to_path_buf(),
        )),
    )
    .await
}
