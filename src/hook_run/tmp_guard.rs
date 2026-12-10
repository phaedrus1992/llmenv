//! Deny a tool call that writes under `/tmp` (#4045).
//!
//! `TMPDIR` points at `state/tmp`, and `llmenv clean` removes old entries there. Nothing cleans
//! `/tmp`, so a scratch file written there stays for good. The guard reads only the call, so it
//! needs no state.
//!
//! The check reads a path as text. It does not expand a variable and it does not follow a
//! symlink. A command that changes into `/tmp` and then writes a relative path is not seen.

use crate::hook_run::shell_split::{nesting_reason, program, program_words, shell_segments};
use crate::hook_run::shell_tool::{SHELL_TOOLS, is_shell_tool};
use shell_writers::UNCHECKABLE;

/// The tools that write a file by path. Each takes the path in `tool_input`.
const WRITE_TOOLS: [&str; 4] = ["Write", "Edit", "MultiEdit", "NotebookEdit"];

/// The path roots that nothing cleans. A macOS `/tmp` is a link into `/private/tmp`, and
/// `/var/folders` holds the per-user temp folder of macOS. `/var/tmp` and `/dev/shm` are cleaned less often than `/tmp`, or not at all.
const TMP_ROOTS: [&[&str]; 7] = [
    &["tmp"],
    &["private", "tmp"],
    &["var", "folders"],
    &["private", "var", "folders"],
    &["var", "tmp"],
    &["private", "var", "tmp"],
    &["dev", "shm"],
];

/// The commands whose operands are all paths that the command creates or changes.
const WRITE_ALL_OPERANDS: [&str; 4] = ["tee", "touch", "mkdir", "mktemp"];

/// The commands whose last operand, or `-t` value, is the place that the command writes to. A
/// `ln` source is a read. `rsync` has its own rule, because its `-t` is a flag.
const WRITE_DESTINATION: [&str; 4] = ["cp", "mv", "install", "ln"];

/// The tool names that the hook matcher names: the shell tools and the file tools.
pub(crate) fn guarded_tools() -> Vec<&'static str> {
    SHELL_TOOLS.into_iter().chain(WRITE_TOOLS).collect()
}

/// The opencode `patch` tool. It has no Claude Code name, and it writes the files that its patch
/// text names.
const PATCH_TOOL: &str = "patch";

/// [`guarded_tools`] and the opencode `patch` tool.
pub(crate) fn opencode_tools() -> Vec<&'static str> {
    let mut tools = guarded_tools();
    tools.push(PATCH_TOOL);
    tools
}

/// The reason to deny the call, or `None` when the call may run.
///
/// A shell command that cannot be read is denied, so the guard fails closed.
pub(crate) fn deny_reason(payload: &serde_json::Value) -> Option<String> {
    let Some(tool) = payload.get("tool_name").and_then(|t| t.as_str()) else {
        return Some(unreadable_reason("the call has no tool name"));
    };
    let input = payload.get("tool_input");
    if is_shell_tool(tool) {
        return shell_reason(input);
    }
    if WRITE_TOOLS.contains(&tool) {
        return file_reason(input);
    }
    if tool == PATCH_TOOL {
        return patch_reason(input);
    }
    None
}

/// The reason to deny a call that cannot be checked. The deny is the safe side, and the text
/// names the cause.
pub(crate) fn unreadable_reason(cause: &str) -> String {
    format!(
        "llmenv blocked this call, because {cause}, so it cannot be checked for a write to \
         /tmp. Send the call in the form that the tool defines."
    )
}

/// The reason to deny an opencode `patch` call, or `None` when no file of its patch text is under a
/// temp root.
fn patch_reason(input: Option<&serde_json::Value>) -> Option<String> {
    let text = input
        .and_then(|i| i.get("patchText"))
        .and_then(|t| t.as_str());
    let Some(text) = text else {
        return Some(unreadable_reason("the patch text is missing from the call"));
    };
    crate::util::patch_paths::patch_paths(text)
        .into_iter()
        .find(|path| is_tmp_path(path))
        .map(reason_for)
}

/// The reason to deny a file tool call, or `None` when its path is not under a temp root.
fn file_reason(input: Option<&serde_json::Value>) -> Option<String> {
    let path = ["file_path", "notebook_path"]
        .iter()
        .find_map(|key| input?.get(key)?.as_str());
    match path {
        Some(path) => is_tmp_path(path).then(|| reason_for(path)),
        None => Some(unreadable_reason("the file path is missing from the call")),
    }
}

/// The reason to deny a shell call, or `None` when the command writes nowhere under a temp root.
fn shell_reason(input: Option<&serde_json::Value>) -> Option<String> {
    let command = input
        .and_then(|i| i.get("command"))
        .and_then(|c| c.as_str());
    let Some(command) = command else {
        return Some(unreadable_reason(
            "the shell command is missing from the call",
        ));
    };
    match shell_write_in_tmp(command) {
        Ok(found) => found.map(|path| reason_for(&path)),
        Err(reason) => Some(reason),
    }
}

/// The message that a deny gives the model: the path, the rule, and the fix.
fn reason_for(found: &str) -> String {
    format!(
        "llmenv blocked this call, because it writes to {found}. \
         Use \"$TMPDIR\" for scratch files. /tmp is not cleaned up."
    )
}

/// The first path under a temp root that the command writes, or an error text when the command
/// cannot be split. `Ok(None)` means the command writes nowhere under a temp root.
///
/// The scan follows the segments in order, so a `cd` into a temp root makes a later relative write
/// a write there (#4061). An assignment in the command is resolved into the paths that follow it,
/// and a path that still holds a variable is denied, because it cannot be checked.
fn shell_write_in_tmp(command: &str) -> Result<Option<String>, String> {
    // Decode an ANSI-C quoted word first, because the splitter drops its quotes.
    let command = shell_writers::decode_ansi_c_words(command);
    let segments = shell_segments(&space_redirects(&command)).map_err(|_| {
        unreadable_reason(&format!(
            "the command is nested too deeply ({})",
            nesting_reason()
        ))
    })?;
    let mut vars = std::collections::HashMap::new();
    // The folder that the shell is in, from the hook's own folder and each `cd` so far.
    let mut cwd: Option<String> = std::env::current_dir()
        .ok()
        .map(|dir| normalized(&dir.to_string_lossy()));
    // Whether a `popd` or an unknown `cd` moved the shell to a folder that cannot be known.
    let mut cwd_unknown = false;
    for (index, words) in segments.iter().enumerate() {
        let next = segments
            .get(index + 1)
            .and_then(|words| words.first())
            .map(String::as_str);
        // Only the words before the program are assignments, and the arguments of export and kin.
        for word in words
            .iter()
            .take_while(|word| shell_writers::assignment(word).is_some())
        {
            record_assignment(word, &mut vars);
        }
        let args = program_words(words);
        if let Some((first, tail)) = args.split_first() {
            let name = program(first);
            if matches!(
                name,
                "export" | "declare" | "local" | "readonly" | "typeset"
            ) {
                for word in tail {
                    record_assignment(word, &mut vars);
                }
            }
        }
        for path in written_paths(words, next) {
            if path == UNCHECKABLE {
                return Err(unreadable_reason(
                    "the write target is missing, or a command substitution builds it, so llmenv \
                     cannot read it; write the literal path",
                ));
            }
            if path == TOO_DEEP {
                return Err(unreadable_reason(
                    "the write is in a find action nested too deeply to read",
                ));
            }
            let resolved = shell_writers::resolve_vars(&path, &vars);
            if resolved.is_empty() {
                return Err(unreadable_reason(
                    "the write target is empty after its variables are read; write the literal \
                     path",
                ));
            }
            if resolved.contains('$') {
                return Err(unreadable_reason(&format!(
                    "the path {resolved} is built from a variable that llmenv cannot resolve; \
                     write the literal path"
                )));
            }
            if is_tmp_path(&resolved) {
                return Ok(Some(resolved));
            }
            if !resolved.starts_with('/') {
                if cwd_unknown {
                    return Err(unreadable_reason(
                        "the shell moved to a folder that llmenv cannot know before this relative \
                         write; use an absolute path",
                    ));
                }
                if let Some(base) = &cwd {
                    let joined = normalized(&format!("{base}/{resolved}"));
                    if is_tmp_path(&joined) {
                        return Ok(Some(joined));
                    }
                }
            }
        }
        if let Some((first, tail)) = args.split_first() {
            let name = program(first);
            if name == "popd" {
                cwd_unknown = true;
            } else if let Some(destination) =
                shell_writers::cd_destination(name, tail).or_else(|| pushd_destination(name, tail))
            {
                match destination {
                    // `cd -` returns to `$OLDPWD`, which the guard cannot know.
                    Some("-") => cwd_unknown = true,
                    Some(path) => {
                        let resolved = shell_writers::resolve_vars(path, &vars);
                        if resolved.contains('$') {
                            return Err(unreadable_reason(&format!(
                                "the cd destination {resolved} uses a variable that llmenv cannot \
                                 resolve; use an absolute path"
                            )));
                        }
                        cwd = if resolved.starts_with('/') {
                            Some(normalized(&resolved))
                        } else {
                            cwd.as_deref()
                                .map(|base| normalized(&format!("{base}/{resolved}")))
                        };
                        cwd_unknown = cwd.is_none();
                    }
                    None => {
                        cwd = std::env::var("HOME")
                            .ok()
                            .filter(|home| !home.is_empty())
                            .map(|home| normalized(&home));
                        cwd_unknown = cwd.is_none();
                    }
                }
            }
        }
    }
    Ok(None)
}

/// `path` as text with `.` and `..` resolved, so a `cd` can be followed.
fn normalized(path: &str) -> String {
    crate::util::normalize_path(std::path::Path::new(path))
        .to_string_lossy()
        .into_owned()
}

/// Record `NAME=value` in `vars`, with the value resolved through the variables already seen.
fn record_assignment(word: &str, vars: &mut std::collections::HashMap<String, String>) {
    if let Some((name, value)) = shell_writers::assignment(word) {
        let value = shell_writers::resolve_vars(value, vars);
        vars.insert(name.to_owned(), value);
    }
}

/// Where `pushd` goes in this segment, in the same shape as [`shell_writers::cd_destination`].
fn pushd_destination<'a>(program: &str, args: &[&'a str]) -> Option<Option<&'a str>> {
    (program == "pushd").then(|| args.iter().find(|arg| !arg.starts_with('-')).copied())
}

/// `command` with a space on each side of every unquoted `>`, so `echo hi>/tmp/x` reads
/// as `echo hi > /tmp/x`. The splitter keeps `hi>/tmp/x` as one word, and a redirect is then not
/// seen. A `>` inside quotes stays as it is.
fn space_redirects(command: &str) -> String {
    let mut out = String::with_capacity(command.len() + 8);
    let mut quote: Option<char> = None;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => {
                quote = None;
                out.push(c);
            }
            (Some('\''), c) => out.push(c),
            (_, '\\') => {
                out.push(c);
                out.extend(chars.next());
            }
            (Some(_), c) => out.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                out.push(c);
            }
            (None, '>') => out.push_str(" > "),
            (None, c) => out.push(c),
        }
    }
    out
}

/// The paths that one command segment writes: redirect targets, and the operands of the commands
/// that write. `next` is the first word of the segment after this one.
fn written_paths<'a>(words: &'a [String], next: Option<&'a str>) -> Vec<String> {
    written_paths_at(words, next, 0)
}

/// A path that says the check could not go deeper, so the caller denies the call. It cannot be a
/// real path, because it holds a NUL byte. `shell_writers` has the same marker for the forms it
/// reads.
const TOO_DEEP: &str = "\0too-deep";

/// The deepest `find -exec` chain that the guard reads. A deeper one is denied, so the check stops
/// rather than missing a write.
const MAX_EXEC_DEPTH: usize = 3;

/// [`written_paths`] at `depth` levels of `find -exec`.
fn written_paths_at(words: &[String], next: Option<&str>, depth: usize) -> Vec<String> {
    // Bash decodes an ANSI-C quoted word before the command sees it, so `$'/tmp/x'` is `/tmp/x`.
    let decoded: Vec<String> = words
        .iter()
        .map(|word| shell_writers::decode_ansi_c(word).unwrap_or_else(|| word.clone()))
        .collect();
    let words = decoded.as_slice();
    let mut paths: Vec<String> = (0..words.len())
        .filter_map(|i| redirect_target(words, i, next))
        .map(str::to_owned)
        .collect();
    let args = program_words(words);
    let Some((first, tail)) = args.split_first() else {
        return paths;
    };
    let name = program(first);
    if WRITE_ALL_OPERANDS.contains(&name) {
        let operands = all_operands(name, tail);
        if operands.is_empty() && matches!(name, "touch" | "mkdir" | "tee") {
            // `touch $(mktemp)`: the splitter hoists the substitution and leaves no operand.
            paths.push(UNCHECKABLE.to_string());
        }
        paths.extend(operands.into_iter().map(str::to_owned));
    } else if WRITE_DESTINATION.contains(&name) {
        let installs_dir =
            name == "install" && tail.iter().any(|arg| *arg == "-d" || *arg == "--directory");
        if !installs_dir && (missing_destination(tail) || target_value_missing(tail)) {
            // `cp a $(mktemp)`: the splitter hoisted the destination or the `-t` value out.
            paths.push(UNCHECKABLE.to_string());
        }
        paths.extend(destination(tail).map(str::to_owned));
    } else if name == "rsync" {
        if tail.iter().filter(|arg| !arg.starts_with('-')).count() < 2 {
            paths.push(UNCHECKABLE.to_string());
        }
        paths.extend(rsync_destination(tail).map(str::to_owned));
    }
    paths.extend(writers::written_by_option(name, tail));
    match name {
        "sed" => paths.extend(shell_writers::sed_paths(tail, is_tmp_path)),
        "git" => paths.extend(shell_writers::git_worktree_paths(tail)),
        "find" => {
            let (files, actions, starts) = shell_writers::find_paths(tail);
            paths.extend(files);
            // `{}` stands for a start path, so a start under /tmp makes the write a write there.
            let in_tmp_start = starts.iter().find(|start| is_tmp_path(start));
            for action in actions {
                if depth >= MAX_EXEC_DEPTH {
                    paths.push(TOO_DEEP.to_string());
                    continue;
                }
                let inner: Vec<String> = action
                    .words
                    .iter()
                    .map(|word| match (word.as_str(), in_tmp_start) {
                        // `program_words` trims a leading `{`, so `{}` arrives as `}`.
                        ("{}" | "}", Some(start)) => (*start).clone(),
                        _ => word.clone(),
                    })
                    .collect();
                // A shell that find starts cannot be read here, so the call is denied.
                let inner_args = program_words(&inner);
                let shell = inner_args
                    .first()
                    .map(|first| program(first))
                    .is_some_and(|name| {
                        matches!(name, "sh" | "bash" | "zsh" | "dash" | "ksh" | "eval")
                    });
                if shell {
                    paths.push(UNCHECKABLE.to_string());
                    continue;
                }
                // An `-execdir` command runs in the file's folder, so a relative write there is
                // under the start path, which the guard cannot follow.
                if action.in_file_dir && in_tmp_start.is_some() {
                    paths.push(UNCHECKABLE.to_string());
                }
                paths.extend(written_paths_at(&inner, None, depth + 1));
            }
        }
        _ => {}
    }
    paths
}

/// Whether a `-t` or `--target-directory` option is present without its value, which happens when
/// a command substitution held the value and the splitter hoisted it out.
fn target_value_missing(args: &[&str]) -> bool {
    args.iter().enumerate().any(|(index, arg)| {
        let is_target = *arg == "-t" || arg.starts_with("--target-dir");
        if !is_target {
            return false;
        }
        let has_inline_value = *arg == "-t" && arg.len() > 2 || arg.contains('=');
        if has_inline_value {
            return false;
        }
        args.get(index + 1).is_none()
    })
}

/// The target of the redirect that starts at `words[i]`: `>x`, `2>x`, `>>x`, `&>x` (the `&` has
/// split the segment already), `>|x`, or a `>` word with the target in the next word.
fn redirect_target<'a>(words: &'a [String], i: usize, next: Option<&'a str>) -> Option<&'a str> {
    let word = words
        .get(i)?
        .trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = word.strip_prefix('>')?;
    let rest = rest.strip_prefix(['>', '|', '&']).unwrap_or(rest);
    if rest.is_empty() {
        // A `>` with no target word writes to a target that the splitter hoisted out, such as a
        // command substitution, or the command is not valid. Either way it cannot be checked.
        return Some(
            words
                .get(i + 1)
                .map(String::as_str)
                .or(next)
                .unwrap_or(UNCHECKABLE),
        );
    }
    Some(rest)
}

/// Every operand of a command that writes all of them. An option with an attached value, such as
/// `--tmpdir=/tmp`, gives the value. `touch -r FILE` reads `FILE`, so that value is skipped.
fn all_operands<'a>(name: &str, args: &[&'a str]) -> Vec<&'a str> {
    let mut operands = Vec::new();
    let mut iter = args.iter().copied();
    while let Some(arg) = iter.next() {
        if name == "touch" && matches!(arg, "-r" | "--reference") {
            iter.next();
        } else if let Some((_, value)) = arg.strip_prefix("--").and_then(|a| a.split_once('=')) {
            operands.push(value);
        } else if !arg.starts_with('-') {
            operands.push(arg);
        }
    }
    operands
}

/// The short options of `cp`, `mv`, `install`, and `ln` that take a value, other than `-t`. A value
/// must not be read as a cluster that holds a `t`.
const DESTINATION_VALUE_OPTIONS: [char; 5] = ['S', 'm', 'o', 'g', 'Z'];

/// Whether a `cp`, `mv`, or `ln` has fewer than the two operands it needs, which happens when a
/// command substitution held one and the splitter hoisted it out. A `-t` value is the
/// destination, so such a command is checked normally.
fn missing_destination(args: &[&str]) -> bool {
    let has_target = args.iter().any(|arg| {
        *arg == "-t"
            || (arg.starts_with("-t") && !arg.starts_with("--"))
            || arg.starts_with("--target-dir")
    });
    if has_target {
        return false;
    }
    let mut operands = 0;
    let mut options_done = false;
    for arg in args {
        if *arg == "--" && !options_done {
            options_done = true;
        } else if options_done || !arg.starts_with('-') {
            operands += 1;
        }
    }
    operands < 2
}

/// The place that `cp`, `mv`, `install`, or `ln` writes to: the `-t` or `--target-directory` value,
/// else the last operand. A `-t` can be attached (`-t/tmp`) or stand in a cluster (`-rt`). The
/// sources are reads, so they are not returned.
fn destination<'a>(args: &[&'a str]) -> Option<&'a str> {
    let target = writers::option_values(
        args,
        &['t'],
        &DESTINATION_VALUE_OPTIONS,
        &["target-directory"],
    );
    if let Some(target) = target.last() {
        return Some(target);
    }
    last_operand(args)
}

/// The last word that is not an option. A word after `--` is an operand even with a dash.
fn last_operand<'a>(args: &[&'a str]) -> Option<&'a str> {
    let mut last = None;
    let mut options_done = false;
    for arg in args.iter().copied() {
        if arg == "--" && !options_done {
            options_done = true;
        } else if options_done || !arg.starts_with('-') {
            last = Some(arg);
        }
    }
    last
}

/// The place that `rsync` writes to: the last operand. Its `-t` keeps the times and takes no value,
/// so no option names the destination. A remote destination, such as `host:/tmp/x`, is not a
/// path of this host, so it does not start with a slash.
fn rsync_destination<'a>(args: &[&'a str]) -> Option<&'a str> {
    last_operand(args)
}

/// Whether `path` is under a temp root. The check is on the text of the path, with `.` and `..`
/// resolved, and it ignores the case of a name, because a macOS volume ignores it.
fn is_tmp_path(path: &str) -> bool {
    if !path.starts_with('/') {
        return false;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            name => parts.push(name),
        }
    }
    TMP_ROOTS.iter().any(|root| {
        parts.len() >= root.len()
            && parts
                .iter()
                .zip(root.iter())
                .all(|(part, name)| part.eq_ignore_ascii_case(name))
    })
}

mod shell_writers;
mod writers;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod writer_tests;

#[cfg(test)]
mod prop_tests;
