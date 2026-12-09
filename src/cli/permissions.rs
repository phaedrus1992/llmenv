//! `llmenv permissions suggest`: the calls that prompted or were refused, read from the session
//! log, with a proposed rule for each (#4286).
//!
//! The report only reads. A proposal is for the user to add to the config. llmenv never writes a
//! rule that this report names.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use serde_json::Value;

use crate::util::strip_unsafe_chars;

#[cfg(test)]
mod tests;

/// The interpreters that auto mode drops when a rule has a wildcard in place of the script path.
const INTERPRETERS: [&str; 8] = [
    "bash", "sh", "zsh", "python", "python3", "node", "ruby", "perl",
];

/// The text that every permission record holds. A line without it cannot be one, so the reader
/// skips the JSON parse for it.
const RECORD_MARK: &str = "\"permission\"";

#[derive(Debug, clap::Args)]
pub(crate) struct PermissionsArgs {
    #[command(subcommand)]
    command: PermissionsCommand,
}

#[derive(Debug, clap::Subcommand)]
enum PermissionsCommand {
    /// List the calls that prompted or were refused, grouped by rule shape, with a count of each
    Suggest {
        /// The session log file. Default: the default session log of this machine.
        #[arg(long)]
        log: Option<PathBuf>,
    },
}

/// One kind of permission event: what happened, to which tool, on which command shape or path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Group {
    outcome: String,
    tool: String,
    target: String,
}

/// The permission events of one log, counted by group.
#[derive(Debug, Default, PartialEq, Eq)]
struct Summary {
    groups: BTreeMap<Group, u64>,
    /// Lines that held a permission record mark and were not valid JSON.
    unreadable: u64,
}

/// Run `llmenv permissions`.
///
/// # Errors
/// The session log cannot be found or read.
pub(crate) fn run_permissions(args: &PermissionsArgs) -> anyhow::Result<()> {
    match &args.command {
        PermissionsCommand::Suggest { log } => run_suggest(log.as_deref()),
    }
}

fn run_suggest(log: Option<&Path>) -> anyhow::Result<()> {
    let path = match log {
        Some(path) => path.to_path_buf(),
        None => crate::session_log::file_sink::default_file_path()?,
    };
    let file = crate::paths::bounded::open_regular(&path)
        .with_context(|| format!("cannot open the session log {}", path.display()))?
        .with_context(|| {
            format!(
                "no session log at {}. Fix: turn on session_log.file, or pass --log <file>.",
                path.display()
            )
        })?;
    let summary = summarize(std::io::BufReader::new(file))
        .with_context(|| format!("cannot read the session log {}", path.display()))?;
    println!("{}", render(&summary, &path));
    Ok(())
}

/// Count the permission events in the lines of `reader`.
fn summarize(reader: impl std::io::BufRead) -> std::io::Result<Summary> {
    let mut summary = Summary::default();
    for line in reader.lines() {
        let line = line?;
        if !line.contains(RECORD_MARK) {
            continue;
        }
        match group_of(&line) {
            Ok(Some(group)) => *summary.groups.entry(group).or_default() += 1,
            Ok(None) => {}
            Err(_) => summary.unreadable += 1,
        }
    }
    Ok(summary)
}

/// The group of a log line, or `None` when the line is not a permission event.
fn group_of(line: &str) -> Result<Option<Group>, serde_json::Error> {
    let value: Value = serde_json::from_str(line)?;
    let record = &value["fields"]["permission"];
    let Some(outcome) = record["outcome"].as_str() else {
        return Ok(None);
    };
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    Ok(Some(Group {
        outcome: outcome.to_owned(),
        tool: text(&value["tool_name"]),
        target: text(&record["target"]),
    }))
}

/// The rule to propose for a group, or the reason that none is proposed.
fn propose_rule(tool: &str, target: &str) -> Result<String, &'static str> {
    match tool {
        "Bash" => propose_bash(target),
        "Read" => propose_read(target),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            Err("no rule that lets a tree be edited is proposed")
        }
        "Agent" | "Monitor" => Err("auto mode drops a rule for this tool; use autoMode.allow"),
        _ => Err("no rule shape is known for this tool"),
    }
}

fn propose_bash(shape: &str) -> Result<String, &'static str> {
    let words: Vec<&str> = shape.split_whitespace().collect();
    match words.as_slice() {
        [] => Err("the call has no plain command shape"),
        [one] if INTERPRETERS.contains(one) => {
            Err("auto mode drops an interpreter rule with no script path")
        }
        ["uv", "run"] => Err("auto mode drops `Bash(uv run *)`"),
        _ => Ok(format!("Bash({} *)", words.join(" "))),
    }
}

fn propose_read(path: &str) -> Result<String, &'static str> {
    let plain = !path.contains(['*', '?', '[', ']', '(', ')', '{', '}']);
    if path.starts_with('/') && plain {
        Ok(format!("Read(/{path})"))
    } else {
        Err("the path is not absolute and plain")
    }
}

/// The report text: one entry for each group, the most frequent first.
fn render(summary: &Summary, path: &Path) -> String {
    if summary.groups.is_empty() {
        return format!(
            "No permission events in {}. The log records them when session logging is on and \
             the settings were rendered by llmenv 3.14.2 or later.",
            path.display()
        );
    }
    let mut groups: Vec<(&Group, u64)> = summary.groups.iter().map(|(g, n)| (g, *n)).collect();
    groups.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let mut out = format!("Permission events in {}:\n", path.display());
    for (group, count) in groups {
        let tool = strip_unsafe_chars(&group.tool);
        let target = strip_unsafe_chars(&group.target);
        let proposal = match propose_rule(&group.tool, &group.target) {
            Ok(rule) => format!("proposed: {}", strip_unsafe_chars(&rule)),
            Err(reason) => format!("no proposal: {reason}"),
        };
        out.push_str(&format!(
            "{count:>6}  {:<9} {tool} {target}\n        {proposal}\n",
            group.outcome
        ));
    }
    if summary.unreadable > 0 {
        out.push_str(&format!(
            "Skipped {} line(s) that were not valid JSON.\n",
            summary.unreadable
        ));
    }
    out.push_str(
        "A proposal is not a rule. Add it to your config yourself. llmenv never writes a rule \
         from this report.",
    );
    out
}
