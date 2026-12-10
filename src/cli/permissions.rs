//! `llmenv permissions suggest`: the calls that prompted or were refused, read from the session
//! log, with a proposed rule for each (#4286).
//!
//! The report only reads. A proposal is for the user to add to the config. llmenv never writes a
//! rule that this report names.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use serde_json::Value;

use crate::hook_run::log_content::is_known_shape;
use crate::util::strip_unsafe_chars;

#[cfg(test)]
mod tests;

/// The text that every permission record holds. A line without it cannot be one, so the reader
/// skips the JSON parse for it.
const RECORD_MARK: &str = "\"permission\"";

/// What the report prints for a value that the record lacks.
const MISSING: &str = "<none>";

#[derive(Debug, clap::Subcommand)]
pub(crate) enum PermissionsCommand {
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
    /// Lines that held a permission record mark and were not a valid record.
    unreadable: u64,
    /// The first such line, as `(line number, reason)`, so the user can find it.
    first_unreadable: Option<(usize, String)>,
}

/// Run `llmenv permissions`.
///
/// # Errors
/// The session log cannot be found or read.
pub(crate) fn run_permissions(command: &PermissionsCommand) -> anyhow::Result<()> {
    let PermissionsCommand::Suggest { log } = command;
    println!("{}", suggest_report(log.as_deref())?);
    Ok(())
}

/// The report text for `log`, or for the default session log.
fn suggest_report(log: Option<&Path>) -> anyhow::Result<String> {
    let path = match log {
        Some(path) => path.to_path_buf(),
        None => crate::session_log::file_sink::default_file_path()?,
    };
    let file = open_log(&path)?;
    let summary = summarize(std::io::BufReader::new(file))
        .with_context(|| format!("cannot read the session log {}", path.display()))?;
    Ok(render(&summary, &path))
}

fn open_log(path: &Path) -> anyhow::Result<std::fs::File> {
    crate::paths::bounded::open_regular(path)
        .with_context(|| format!("cannot open the session log {}", path.display()))?
        .with_context(|| {
            format!(
                "no session log at {}. Fix: turn on session_log.file, or pass --log <file>.",
                path.display()
            )
        })
}

/// Count the permission events in the lines of `reader`. A line with bytes that are not UTF-8 is
/// read with the bad bytes replaced, so one damaged line does not end the report.
///
/// # Errors
/// A read error, with the number of the line that it stopped at.
fn summarize(reader: impl std::io::BufRead) -> std::io::Result<Summary> {
    let mut summary = Summary::default();
    for (index, bytes) in reader.split(b'\n').enumerate() {
        let number = index + 1;
        let bytes =
            bytes.map_err(|e| std::io::Error::new(e.kind(), format!("line {number}: {e}")))?;
        let line = String::from_utf8_lossy(&bytes);
        if !line.contains(RECORD_MARK) {
            continue;
        }
        match classify(&line) {
            Ok(Some(group)) => *summary.groups.entry(group).or_default() += 1,
            Ok(None) => {}
            Err(reason) => {
                summary.unreadable += 1;
                summary.first_unreadable.get_or_insert((number, reason));
            }
        }
    }
    Ok(summary)
}

/// The group of a log line. `Ok(None)` for a line that is no permission event. `Err` names what
/// is wrong with a line that holds a permission record mark and is not a valid record.
fn classify(line: &str) -> Result<Option<Group>, String> {
    let value: Value = serde_json::from_str(line).map_err(|e| format!("not valid JSON: {e}"))?;
    let record = &value["fields"]["permission"];
    if record.is_null() {
        return Ok(None);
    }
    let outcome = match record["outcome"].as_str() {
        Some(outcome @ ("prompted" | "denied")) => outcome,
        _ => return Err("the permission record has no outcome of prompted or denied".to_owned()),
    };
    let Some(tool) = value["tool_name"].as_str().filter(|t| !t.is_empty()) else {
        return Err("the permission record has no tool name".to_owned());
    };
    Ok(Some(Group {
        outcome: outcome.to_owned(),
        tool: tool.to_owned(),
        target: record["target"].as_str().unwrap_or_default().to_owned(),
    }))
}

/// The rule to propose for a group, or the reason that none is proposed.
fn propose_rule(tool: &str, target: &str) -> Result<String, &'static str> {
    match tool {
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            Err("no rule that lets a tree be edited is proposed")
        }
        "Agent" | "Monitor" => Err("auto mode drops a rule for this tool; use autoMode.allow"),
        "Bash" | "Read" if target.is_empty() => {
            Err("the record has no command or path for this tool")
        }
        "Bash" => propose_bash(target),
        "Read" => propose_read(target),
        _ => Err("no rule shape is known for this tool"),
    }
}

/// Subcommands that run any program that the user names. A rule for one of them allows that
/// program too.
const EXECUTING_SUBCOMMANDS: [&str; 4] = ["run", "exec", "x", "dlx"];

/// A proposal needs a program that takes a subcommand, or a script runner with a plain script
/// path, as the log writer records them. One word covers every use of the program, such as `rm`
/// or `curl`, which is too wide for a rule.
fn propose_bash(shape: &str) -> Result<String, &'static str> {
    let words: Vec<&str> = shape.split(' ').filter(|w| !w.is_empty()).collect();
    match words.as_slice() {
        [] => Err("the call has no plain command shape"),
        [_] => Err("one word covers every use of the program; write a narrower rule by hand"),
        ["uv", "run"] => Err("auto mode drops `Bash(uv run *)`"),
        [_, sub] if EXECUTING_SUBCOMMANDS.contains(sub) => {
            Err("the subcommand runs any program that its arguments name")
        }
        _ if !is_known_shape(shape) => {
            Err("the shape is not a known program with a subcommand or a script path")
        }
        _ => Ok(format!("Bash({shape} *)")),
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
    let mut out = if summary.groups.is_empty() {
        format!(
            "No permission events in {}. The log records them when a session-log sink is on, its \
             level includes info, and the settings were rendered by llmenv 3.15.0 or later.\n",
            path.display()
        )
    } else {
        format!("Permission events in {}:\n", path.display())
    };
    let mut groups: Vec<(&Group, u64)> = summary.groups.iter().map(|(g, n)| (g, *n)).collect();
    groups.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    for (group, count) in groups {
        out.push_str(&render_group(group, count));
    }
    if let Some((line, reason)) = &summary.first_unreadable {
        out.push_str(&format!(
            "Skipped {} line(s) that are not valid permission records. The first is line {line}: \
             {}\n",
            summary.unreadable,
            strip_unsafe_chars(reason)
        ));
    }
    out.push_str(
        "A proposal is not a rule. Add it to your config yourself. llmenv never writes a rule \
         from this report.",
    );
    out
}

fn render_group(group: &Group, count: u64) -> String {
    let shown = |text: &str| {
        if text.is_empty() {
            MISSING.to_owned()
        } else {
            strip_unsafe_chars(text)
        }
    };
    let proposal = match propose_rule(&group.tool, &group.target) {
        Ok(rule) => format!("proposed: {}", strip_unsafe_chars(&rule)),
        Err(reason) => format!("no proposal: {reason}"),
    };
    format!(
        "{count:>6}  {:<9} {} {}\n        {proposal}\n",
        group.outcome,
        shown(&group.tool),
        shown(&group.target)
    )
}
