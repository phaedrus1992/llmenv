//! Commands that write a path through a form the option scan in `writers.rs` does not read
//! (#4061): `sed -i`, `git worktree add`, and the actions of `find`.
//!
//! Each function returns the paths that the command writes. A path that the command only reads is
//! not returned.

/// A path that says the check could not be made, so the caller denies the call. It cannot be a
/// real path, because it holds a NUL byte.
pub(super) const UNCHECKABLE: &str = "\0uncheckable";

/// The value-taking options of `sed`. The script of `-e` is not a file.
const SED_VALUE_OPTIONS: [&str; 4] = ["-e", "--expression", "-f", "--file"];

/// The paths that `sed` writes: with `-i` or `--in-place`, every file operand. `-i` may carry a
/// suffix, as in `-i.bak`, and the long form may take it, as in `--in-place=.bak`.
pub(super) fn sed_paths(args: &[&str], is_tmp: impl Fn(&str) -> bool) -> Vec<String> {
    if !sed_in_place(args) {
        return Vec::new();
    }
    let mut operands: Vec<&str> = Vec::new();
    let mut has_script_option = false;
    let mut iter = args.iter().copied();
    while let Some(arg) = iter.next() {
        if SED_VALUE_OPTIONS.contains(&arg) {
            has_script_option |= matches!(arg, "-e" | "--expression" | "-f" | "--file");
            iter.next();
        } else if arg == "--" {
            operands.extend(iter.by_ref().filter(|a| !a.is_empty()));
        } else if arg.starts_with('-') && arg.len() > 1 {
            // An attached script or file, as in `-e's/a/b/'` or `-fscript.sed`, is not a file.
            has_script_option |= arg.starts_with("-e")
                || arg.starts_with("-f")
                || arg.starts_with("--expression=")
                || arg.starts_with("--file=");
        } else {
            operands.push(arg);
        }
    }
    // Without -e or -f, the first operand is the script, and the rest are files. GNU getopt
    // permutes options and operands, so `sed /tmp/x -i s/a/b/` puts the file first; a first
    // operand that names a temp root is a file, not a script (#4061 review).
    let first_is_tmp = operands.first().is_some_and(|path| is_tmp(path));
    let files = if has_script_option || first_is_tmp {
        operands
    } else {
        operands.into_iter().skip(1).collect()
    };
    if files.is_empty() {
        // `sed -i ... $(mktemp)`: the splitter hoisted the file operand out, so the check cannot
        // see what the command writes.
        return vec![UNCHECKABLE.to_owned()];
    }
    files
        .into_iter()
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Whether `args` hold `-i` or `--in-place`. `-ni` and other clusters count, and so does the
/// attached suffix of `-i.bak`.
fn sed_in_place(args: &[&str]) -> bool {
    args.iter().any(|arg| {
        if let Some(long) = arg.strip_prefix("--") {
            let name = long.split_once('=').map_or(long, |(name, _)| name);
            // GNU getopt_long accepts an unambiguous prefix, as `--in-p`.
            return name.len() >= 2 && "in-place".starts_with(name);
        }
        arg.strip_prefix('-').is_some_and(|cluster| {
            // `-e` and `-f` take the rest of the cluster as their value, so a later `i` is text.
            for c in cluster.chars() {
                match c {
                    'i' => return true,
                    'e' | 'f' => return false,
                    _ => {}
                }
            }
            false
        })
    })
}

/// The paths that `git worktree` writes: the destination of `add`, and the new path of `move`.
pub(super) fn git_worktree_paths(args: &[&str]) -> Vec<String> {
    let mut iter = args.iter().copied();
    // Skip the global options before the subcommand, and their values.
    loop {
        match iter.next() {
            Some("-C") => {
                iter.next();
            }
            Some(arg) if crate::hook_run::shell_split::GIT_GLOBAL_VALUE_OPTIONS.contains(&arg) => {
                iter.next();
            }
            Some("worktree") => break,
            Some(arg) if arg.starts_with('-') => {}
            _ => return Vec::new(),
        }
    }
    match iter.next() {
        Some("add") => worktree_add(iter.collect()),
        Some("move") => worktree_move(iter.collect()),
        _ => Vec::new(),
    }
}

/// The `add` subcommand's options that take a value. The first other operand is the new folder.
/// `--track` is not here: it takes no value.
const WORKTREE_ADD_VALUE_OPTIONS: [&str; 3] = ["-b", "-B", "--reason"];

/// The destination folder of `git worktree add`.
fn worktree_add(args: Vec<&str>) -> Vec<String> {
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if WORKTREE_ADD_VALUE_OPTIONS.contains(&arg) {
            iter.next();
        } else if arg == "--" {
            return iter.next().map(str::to_owned).into_iter().collect();
        } else if arg.starts_with('-') {
        } else {
            return vec![arg.to_owned()];
        }
    }
    // `git worktree add $(mktemp -d)`: the splitter hoisted the folder out.
    vec![UNCHECKABLE.to_owned()]
}

/// The new folder of `git worktree move <worktree> <new-path>`. The first operand is the worktree
/// that moves, which is not written.
fn worktree_move(args: Vec<&str>) -> Vec<String> {
    let mut operands: Vec<&str> = Vec::new();
    let mut options_done = false;
    for arg in args {
        if arg == "--" && !options_done {
            options_done = true;
        } else if options_done || !arg.starts_with('-') {
            operands.push(arg);
        }
    }
    operands
        .get(1)
        .map(|path| vec![(*path).to_owned()])
        .unwrap_or_default()
}

/// One command that a `find` action runs.
pub(super) struct FindAction {
    /// The action is `-execdir` or `-okdir`, which runs in the file's folder.
    pub(super) in_file_dir: bool,
    pub(super) words: Vec<String>,
}

/// The paths that `find` writes: the file of `-fprint`, `-fprint0`, `-fls`, and `-fprintf`, the
/// command of each `-exec`, `-execdir`, `-ok`, and `-okdir`, and the start paths that `{}` stands
/// for.
///
/// An inner command ends at `;` or `+`.
pub(super) fn find_paths(args: &[&str]) -> (Vec<String>, Vec<FindAction>, Vec<String>) {
    let mut iter = args.iter().copied().peekable();
    // The start paths, after the global options and before the expression.
    let mut starts: Vec<String> = Vec::new();
    while let Some(arg) = iter.peek().copied() {
        match arg {
            "-H" | "-L" | "-P" => {
                iter.next();
            }
            "-D" => {
                iter.next();
                iter.next();
            }
            _ if arg.starts_with('-') || arg == "(" || arg == "!" || arg == "," => break,
            _ => {
                starts.push(arg.to_owned());
                iter.next();
            }
        }
    }
    let mut files = Vec::new();
    let mut actions: Vec<FindAction> = Vec::new();
    while let Some(arg) = iter.next() {
        match arg {
            "-fprint" | "-fprint0" | "-fls" => {
                files.extend(iter.next().map(str::to_owned));
            }
            "-fprintf" => {
                // The first word is the file, the rest is the format.
                files.extend(iter.next().map(str::to_owned));
            }
            "-exec" | "-execdir" | "-ok" | "-okdir" => {
                let in_file_dir = arg == "-execdir" || arg == "-okdir";
                let mut words: Vec<String> = Vec::new();
                for word in iter.by_ref() {
                    if word == ";" || word == "+" {
                        break;
                    }
                    words.push(word.to_owned());
                }
                if !words.is_empty() {
                    actions.push(FindAction { in_file_dir, words });
                }
            }
            _ => {}
        }
    }
    (files, actions, starts)
}

/// `command` with every ANSI-C quoted word (`$'...'`) that holds no space decoded in place, so a
/// path written that way reads as the shell reads it. A word with a space or a control character
/// stays as it is, because the splitter cannot keep the space inside one word.
pub(super) fn decode_ansi_c_words(command: &str) -> String {
    let mut out = String::with_capacity(command.len());
    let mut chars = command.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        if c == '$' && command[index + 1..].starts_with('\'') {
            let after = index + 2;
            if let Some(end) = command[after..].find('\'') {
                let body = &command[after..after + end];
                let decoded = decode_ansi_c(&format!("$'{body}'"));
                if let Some(decoded) = decoded
                    && !decoded.chars().any(char::is_whitespace)
                    && !decoded.chars().any(char::is_control)
                {
                    out.push_str(&decoded);
                    // Skip the body and the closing quote.
                    for _ in 0..body.len() + 1 {
                        chars.next();
                    }
                    continue;
                }
            }
        }
        out.push(c);
    }
    out
}

/// `word` with ANSI-C quoting (`$'...'`) decoded, or `None` when it is not such a word. Bash
/// decodes the escapes before the command sees the argument, so `$'/tmp/x'` writes `/tmp/x`.
pub(super) fn decode_ansi_c(word: &str) -> Option<String> {
    let body = word.strip_prefix("$'")?.strip_suffix('\'')?;
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('a') => out.push('\u{7}'),
            Some('b') => out.push('\u{8}'),
            Some('f') => out.push('\u{c}'),
            Some('v') => out.push('\u{b}'),
            Some('\\') => out.push('\\'),
            Some('\'') => out.push('\''),
            Some('"') => out.push('"'),
            Some('x') => {
                let mut hex = String::new();
                for _ in 0..2 {
                    match chars.clone().next() {
                        Some(d) if d.is_ascii_hexdigit() => {
                            hex.push(d);
                            chars.next();
                        }
                        _ => break,
                    }
                }
                if hex.is_empty() {
                    out.push_str("\\x");
                } else {
                    out.push(char::from(u8::from_str_radix(&hex, 16).ok()?));
                }
            }
            Some(d) if d.is_digit(8) => {
                let mut digits = String::from(d);
                for _ in 0..2 {
                    match chars.clone().next() {
                        Some(n) if n.is_digit(8) => {
                            digits.push(n);
                            chars.next();
                        }
                        _ => break,
                    }
                }
                out.push(char::from(u8::from_str_radix(&digits, 8).ok()?));
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    Some(out)
}

/// `word` with its `$NAME`, `${NAME}`, and `${NAME:-default}` references replaced from `vars`,
/// then from the process environment. A name that neither holds is left in place, so the caller
/// can tell that the path is not known.
pub(super) fn resolve_vars(word: &str, vars: &std::collections::HashMap<String, String>) -> String {
    let mut out = String::with_capacity(word.len());
    let mut chars = word.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        let rest = &word[index + 1..];
        let (name, default, empty_uses_default, consumed) =
            if let Some(braced) = rest.strip_prefix('{') {
                match braced.find('}') {
                    Some(end) => {
                        let content = &braced[..end];
                        let (name, default, empty_uses_default) = split_default(content);
                        if !is_var_name(name) {
                            out.push('$');
                            continue;
                        }
                        // `consumed` counts the characters after the `$`: `{content}`.
                        (name, default, empty_uses_default, end + 2)
                    }
                    None => {
                        out.push('$');
                        continue;
                    }
                }
            } else {
                let len = rest
                    .char_indices()
                    .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '_'))
                    .map_or(rest.len(), |(i, _)| i);
                if len == 0 || !rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
                    out.push('$');
                    continue;
                }
                (&rest[..len], None, false, len)
            };
        let value = vars.get(name).cloned().or_else(|| std::env::var(name).ok());
        match value {
            Some(value) if !empty_uses_default || !value.is_empty() => out.push_str(&value),
            _ => match default {
                Some(default) => out.push_str(&resolve_vars(default, vars)),
                None => {
                    out.push('$');
                    out.push_str(&word[index + 1..index + 1 + consumed]);
                }
            },
        }
        // Skip the characters of the reference after the `$`.
        for _ in 0..consumed {
            chars.next();
        }
    }
    out
}

/// The name, the default, and whether an empty value also takes the default of `${...}`:
/// `${NAME}`, `${NAME:-default}`, or `${NAME-default}`.
fn split_default(content: &str) -> (&str, Option<&str>, bool) {
    if let Some((name, default)) = content.split_once(":-") {
        (name, Some(default), true)
    } else if let Some((name, default)) = content.split_once('-') {
        (name, Some(default), false)
    } else {
        (content, None, false)
    }
}

/// Whether `name` is a shell variable name.
fn is_var_name(name: &str) -> bool {
    !name.is_empty()
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A `NAME=value` assignment word, as `(NAME, value)`.
pub(super) fn assignment(word: &str) -> Option<(&str, &str)> {
    let (name, value) = word.split_once('=')?;
    is_var_name(name).then_some((name, value))
}

/// Where `cd` goes in this segment, or `None` when the segment runs no `cd`. The value is the
/// first operand, and `Some(None)` means a `cd` with no operand, which goes home.
pub(super) fn cd_destination<'a>(program: &str, args: &[&'a str]) -> Option<Option<&'a str>> {
    (program == "cd").then(|| {
        args.iter()
            .find(|arg| **arg == "-")
            .copied()
            .or_else(|| args.iter().find(|arg| !arg.starts_with('-')).copied())
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn tmp(path: &str) -> bool {
        path.starts_with("/tmp") || path.starts_with("/private/tmp")
    }

    fn owned(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| (*v).to_owned()).collect()
    }

    #[test]
    fn sed_in_place_writes_its_file_operands() {
        assert_eq!(
            sed_paths(&["-i", "s/a/b/", "/tmp/x"], tmp),
            owned(&["/tmp/x"])
        );
        assert_eq!(
            sed_paths(&["-i.bak", "-e", "s/a/b/", "/tmp/x"], tmp),
            owned(&["/tmp/x"])
        );
        assert_eq!(
            sed_paths(&["--in-place=.bak", "s/a/b/", "/tmp/x", "/home/y"], tmp),
            owned(&["/tmp/x", "/home/y"])
        );
    }

    #[test]
    fn sed_without_in_place_writes_nothing() {
        assert!(sed_paths(&["s/a/b/", "/tmp/x"], tmp).is_empty());
        // The `i` of the script of `-e` is text, not an in-place option.
        assert!(sed_paths(&["-e", "i hello", "/tmp/x"], tmp).is_empty());
        // An in-place run with no file operand: the file was hoisted out of the command.
        assert_eq!(
            sed_paths(&["-i", "s/a/b/"], tmp),
            vec![UNCHECKABLE.to_owned()]
        );
    }

    #[test]
    fn git_worktree_add_writes_its_folder() {
        assert_eq!(
            git_worktree_paths(&["worktree", "add", "/tmp/wt"]),
            owned(&["/tmp/wt"])
        );
        assert_eq!(
            git_worktree_paths(&["-C", "/repo", "worktree", "add", "-b", "b", "/tmp/wt"]),
            owned(&["/tmp/wt"])
        );
        assert!(git_worktree_paths(&["worktree", "list"]).is_empty());
        assert!(git_worktree_paths(&["status"]).is_empty());
    }

    #[test]
    fn find_reports_its_file_actions_and_inner_commands() {
        let (files, actions, _starts) = find_paths(&[
            ".", "-name", "*.md", "-exec", "touch", "/tmp/x", ";", "-fprint", "/tmp/y",
        ]);
        assert_eq!(files, owned(&["/tmp/y"]));
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].words, owned(&["touch", "/tmp/x"]));
        assert!(!actions[0].in_file_dir);
    }

    #[test]
    fn resolve_vars_handles_braced_and_default_forms() {
        let mut vars = std::collections::HashMap::new();
        vars.insert("X".to_string(), "/tmp".to_string());
        assert_eq!(resolve_vars("${X}/y", &vars), "/tmp/y");
        assert_eq!(resolve_vars("$X/y", &vars), "/tmp/y");
        assert_eq!(resolve_vars("${LLMENV_UNSET_X:-/tmp}/y", &vars), "/tmp/y");
        assert_eq!(
            resolve_vars("${LLMENV_UNSET_X}/y", &vars),
            "${LLMENV_UNSET_X}/y"
        );
    }

    #[test]
    fn ansi_c_quoting_is_decoded() {
        assert_eq!(decode_ansi_c("$'/tmp/x'").as_deref(), Some("/tmp/x"));
        assert_eq!(decode_ansi_c("$'/tmp/a\\tb'").as_deref(), Some("/tmp/a\tb"));
        assert_eq!(decode_ansi_c("$'/tmp/\\x41'").as_deref(), Some("/tmp/A"));
        assert_eq!(decode_ansi_c("/tmp/x"), None);
    }
}
