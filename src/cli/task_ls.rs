//! `llmenv task ls` (#3595).

use std::path::Path;

use super::{
    ColorMode, TaskCommand, TaskListFormat, current_project_tag, render_task_ls_human,
    should_use_color,
};
use crate::task::{self, Task, TaskState};

/// The flags that hide or pick tasks by whether they are finished.
#[derive(clap::Args, Debug, Clone, Copy)]
pub(super) struct Hiding {
    /// Hide completed (`done`) tasks. Alias: `--active`.
    #[arg(long, visible_alias = "active")]
    hide_done: bool,
    /// Show only the abandoned tasks. `ls` hides them otherwise (#4253).
    #[arg(long)]
    abandoned: bool,
}

/// List the tasks of the store, filtered by the flags of the command.
pub(super) fn run(state_dir: &Path, command: TaskCommand, color: ColorMode) -> anyhow::Result<()> {
    let TaskCommand::Ls {
        format,
        session,
        all,
        state,
        hiding,
        current_project,
    } = command
    else {
        return Err(anyhow::anyhow!(
            "this is a bug in llmenv: `task ls` was routed to the wrong handler. Fix: report it \
             with the command line"
        ));
    };
    // #1124: force a deliberate choice instead of silently listing every session's tasks.
    // --current-project alone doesn't count: it narrows by project, not by session.
    if session.is_none() && !all {
        anyhow::bail!(
            "llmenv task ls requires either --session <id> or --all \
             — pass --all to deliberately list every session's tasks"
        );
    }
    let (mut tasks, sessions) = ls_scoped(state_dir, session.as_deref(), current_project)?;
    let states: Vec<TaskState> = state.iter().copied().map(Into::into).collect();
    tasks = task::filter_by_state(tasks, &states);
    // An abandoned task is history, so `ls` hides it. `--abandoned` lists it (#4253).
    tasks.retain(|t| t.abandoned_at.is_some() == hiding.abandoned);
    if hiding.hide_done {
        tasks.retain(|t| t.state != TaskState::Done);
    }
    ls_print(state_dir, tasks, sessions, format.as_ref(), color)
}

/// The tasks of the store that the project and session flags keep, with the session read of the
/// project filter. One strict read of the session files serves the filter and the renderer
/// (#3479).
fn ls_scoped(
    state_dir: &Path,
    session: Option<&str>,
    current_project: bool,
) -> anyhow::Result<(Vec<Task>, Option<Vec<task::session::Session>>)> {
    let read = task::store_read::try_list_tasks_counted(state_dir)?;
    report_skipped(&read);
    let mut tasks = read.tasks;
    let mut sessions = None;
    if current_project {
        let project = current_project_tag()?;
        let read = task::session::list_sessions_strict(state_dir)?;
        tasks = task::filter_tasks_for_project(&read, &project, tasks);
        sessions = Some(read);
    }
    if let Some(session_id) = session {
        tasks.retain(|t| t.session.as_deref() == Some(session_id));
    }
    Ok((tasks, sessions))
}

/// Say on stderr that the list is shorter than the store. The notice of a skipped file reaches hook
/// output only, so without this line a person sees a short list with no reason (#3883). The first
/// problem holds text from the task file, so it is stripped of control characters.
fn report_skipped(read: &task::store_read::ReadTasks) {
    let Some((count, first)) = read.skipped() else {
        return;
    };
    eprintln!(
        "[llmenv] task ls: {count} item(s) of the task store could not be loaded, so they are not \
         listed, whatever the filters. First: {}. Fix: repair or remove the file.",
        super::style::sanitize_for_terminal(first)
    );
}

fn ls_print(
    state_dir: &Path,
    mut tasks: Vec<Task>,
    sessions: Option<Vec<task::session::Session>>,
    format: Option<&TaskListFormat>,
    color: ColorMode,
) -> anyhow::Result<()> {
    match format {
        Some(TaskListFormat::Json) => {
            // Stable order even at second-precision timestamp ties, so scripts that parse the
            // JSON get deterministic output.
            tasks.sort_by(crate::task::queue_order);
            println!("{}", serde_json::to_string(&tasks)?);
        }
        None => {
            use std::io::IsTerminal;
            let use_color = should_use_color(Some(color), std::io::stdout().is_terminal());
            print!(
                "{}",
                render_task_ls_human(state_dir, sessions, tasks, use_color)?
            );
        }
    }
    Ok(())
}
