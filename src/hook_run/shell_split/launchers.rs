//! The programs that run one of their arguments as a command, other than a shell and `eval`:
//! `env -S`, `trap`, `su`, `runuser`, `script`, `flock`, `watch`, and `ssh`, and a shell that reads
//! its commands from standard input (#4353). The splitter reads that text as a command, so a write
//! behind one of them is seen.

use super::options::{Spec, has, parse, values};
use super::{SHELLS, Segment, program, program_words, skip_keywords, skip_wrappers};

/// The programs that [`launched_command`] reads. The wrapper skip stops at each of them, so
/// `flock` and `script`, which are also wrappers, keep their `-c` script.
const LAUNCHERS: [&str; READERS.len()] = {
    let mut names = [""; READERS.len()];
    let mut index = 0;
    while index < READERS.len() {
        names[index] = READERS[index].0;
        index += 1;
    }
    names
};

/// The names of the option that gives a command to run: `-c`, `--command`, and `--session-command`.
const COMMAND_OPTIONS: [&str; 3] = ["c", "command", "session-command"];

const TRAP: Spec = Spec {
    short_values: "",
    long: &[],
    stop_at_operand: true,
};

const SU: Spec = Spec {
    short_values: "cgGsw",
    long: &[
        ("command", true),
        ("session-command", true),
        ("group", true),
        ("supp-group", true),
        ("shell", true),
        ("whitelist-environment", true),
        ("fast", false),
        ("login", false),
        ("preserve-environment", false),
        ("pty", false),
    ],
    stop_at_operand: false,
};

const RUNUSER: Spec = Spec {
    short_values: "cgGsuw",
    long: &[
        ("command", true),
        ("session-command", true),
        ("group", true),
        ("supp-group", true),
        ("user", true),
        ("shell", true),
        ("login", false),
        ("preserve-environment", false),
        ("pty", false),
    ],
    stop_at_operand: false,
};

/// The options of `script`. `-t` takes a time on BSD and macOS, and `-I`, `-O`, `-B`, and `-T`
/// name the log files of util-linux.
const SCRIPT: Spec = Spec {
    short_values: "cEIOBTmot",
    long: &[
        ("command", true),
        ("echo", true),
        ("log-in", true),
        ("log-out", true),
        ("log-io", true),
        ("log-timing", true),
        ("logging-format", true),
        ("output-limit", true),
        ("append", false),
        ("return", false),
        ("flush", false),
        ("force", false),
        ("quiet", false),
        ("timing", false),
    ],
    stop_at_operand: true,
};

const FLOCK: Spec = Spec {
    short_values: "cwE",
    long: &[
        ("command", true),
        ("timeout", true),
        ("wait", true),
        ("conflict-exit-code", true),
        ("shared", false),
        ("exclusive", false),
        ("unlock", false),
        ("nonblock", false),
        ("nb", false),
        ("close", false),
        ("no-fork", false),
        ("verbose", false),
    ],
    stop_at_operand: true,
};

const WATCH: Spec = Spec {
    short_values: "nq",
    long: &[
        ("interval", true),
        ("equexit", true),
        ("differences", false),
        ("errexit", false),
        ("exec", false),
        ("precise", false),
        ("chgexit", false),
        ("beep", false),
        ("color", false),
        ("no-color", false),
        ("no-title", false),
        ("no-wrap", false),
    ],
    stop_at_operand: true,
};

const SSH: Spec = Spec {
    short_values: "BbcDEeFIiJLlmOoPpQRSWw",
    long: &[],
    stop_at_operand: true,
};

/// The options of a shell. `-o` and `-O` take a value, and so do two long options.
const SHELL: Spec = Spec {
    short_values: "oO",
    long: &[("rcfile", true), ("init-file", true)],
    stop_at_operand: true,
};

/// The `ssh` options whose value is a command that runs on this host.
const SSH_LOCAL_COMMANDS: [&str; 3] = ["proxycommand", "localcommand", "knownhostscommand"];

/// The first launcher of a segment, with its arguments, after the group openers, env assignments,
/// and wrappers that come before it.
fn launcher_head(words: &[String]) -> Option<(String, Vec<String>)> {
    let words: Vec<&str> = words
        .iter()
        .map(|w| w.trim_start_matches(['(', '{']))
        .filter(|w| !w.is_empty())
        .collect();
    let words = skip_wrappers(skip_keywords(&words), &LAUNCHERS);
    let (first, tail) = words.split_first()?;
    let name = program(first);
    LAUNCHERS.contains(&name).then(|| {
        (
            name.to_owned(),
            tail.iter().map(|word| (*word).to_owned()).collect(),
        )
    })
}

/// The command that a segment hands to another program to run: the script of `trap`, the `-c`
/// value of `su` and its kin, the command of `watch`, or the remote command of `ssh`. `None` when
/// the segment runs no such command.
pub(super) fn launched_command(words: &[String]) -> Option<String> {
    let (name, args) = launcher_head(words)?;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (_, read) = READERS.iter().find(|(known, _)| *known == name)?;
    read(&args)
}

/// A function that reads the command that the arguments of one launcher give.
type Reader = fn(&[&str]) -> Option<String>;

/// The reader of each launcher in [`LAUNCHERS`].
const READERS: [(&str, Reader); 7] = [
    ("trap", trap_script),
    ("su", |args| option_script(args, &SU)),
    ("runuser", |args| option_script(args, &RUNUSER)),
    ("script", |args| option_script(args, &SCRIPT)),
    ("flock", flock_script),
    ("watch", watch_script),
    ("ssh", ssh_script),
];

/// The files that a launcher writes itself: the log files of `script`, which are its first operand
/// and the value of `-I`, `-O`, `-B`, and `-T` and their long forms.
pub(in crate::hook_run) fn launcher_writes(words: &[String]) -> Vec<String> {
    let Some((name, args)) = launcher_head(words) else {
        return Vec::new();
    };
    if name != "script" {
        return Vec::new();
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (options, operands) = parse(&args, &SCRIPT);
    let logs = [
        "I",
        "O",
        "B",
        "T",
        "log-in",
        "log-out",
        "log-io",
        "log-timing",
    ];
    let mut files: Vec<String> = values(&options, &logs)
        .into_iter()
        .map(str::to_owned)
        .collect();
    files.extend(operands.first().map(|file| (*file).to_owned()));
    files
}

/// The command string of `env -S` (`--split-string`), which `env` splits into words and runs. The
/// scan reads only the words that `env` takes before its command, so a `-S` in a command's own
/// arguments, such as `git commit -S`, is not read as one.
pub(super) fn env_split_string(words: &[String]) -> Option<String> {
    let mut rest = words
        .iter()
        .map(|w| w.trim_start_matches(['(', '{']))
        .skip_while(|w| w.contains('=') && !w.starts_with('-'));
    if program(rest.next()?) != "env" {
        return None;
    }
    while let Some(word) = rest.next() {
        match word {
            "-S" | "--split-string" => return rest.next().map(str::to_owned),
            "-u" | "--unset" | "-C" | "--chdir" => {
                rest.next();
            }
            _ => match attached_split_string(word) {
                Some(value) => return Some(value.to_owned()),
                // The first word that is no option and no assignment is the command of `env`.
                None if !word.starts_with('-') && !word.contains('=') => return None,
                None => {}
            },
        }
    }
    None
}

/// The value of `-SVALUE` or `--split-string=VALUE`.
fn attached_split_string(word: &str) -> Option<&str> {
    word.strip_prefix("-S")
        .or_else(|| word.strip_prefix("--split-string="))
}

/// The text that a shell reads from standard input, when the text is known: a here string, or the
/// text that `echo` or `printf` in the segment `previous` prints. `words` is the shell segment. A
/// shell with a `-c` script or a script file operand reads no commands from input.
pub(super) fn piped_script(previous: Option<&Segment>, words: &[String]) -> Option<String> {
    let words = program_words(words);
    let (first, tail) = words.split_first()?;
    if !SHELLS.contains(&program(first)) {
        return None;
    }
    if let Some(text) = here_string(tail) {
        return Some(text);
    }
    let (options, operands) = parse(tail, &SHELL);
    let has_operand = operands.iter().any(|word| !is_redirect_word(word));
    let reads_input = has(&options, &["s"]) || !has_operand;
    if has(&options, &["c"]) || !reads_input {
        return None;
    }
    printed_text(previous?)
}

/// The text of a here string (`<<< TEXT`) in `args`.
fn here_string(args: &[&str]) -> Option<String> {
    let index = args.iter().position(|arg| arg.starts_with("<<<"))?;
    let attached = &args[index].strip_prefix("<<<")?;
    let text = if attached.is_empty() {
        args.get(index + 1)?
    } else {
        attached
    };
    Some((*text).to_owned())
}

/// Whether `word` is a redirect, such as `<file`, `>out`, or `2>&1`.
fn is_redirect_word(word: &str) -> bool {
    word.trim_start_matches(|c: char| c.is_ascii_digit())
        .starts_with(['<', '>'])
}

/// The text that the segment `previous` prints, when it is `echo` or `printf`. The sequence `\n`
/// in the text counts as a line end, because both programs print it as one.
fn printed_text(previous: &Segment) -> Option<String> {
    let words = program_words(&previous.words);
    let (first, tail) = words.split_first()?;
    let operands: Vec<&str> = match program(first) {
        "echo" => tail
            .iter()
            .copied()
            .skip_while(|word| matches!(*word, "-n" | "-e" | "-E" | "-ne" | "-en"))
            .collect(),
        "printf" => tail.to_vec(),
        _ => return None,
    };
    (!operands.is_empty()).then(|| operands.join("\n").replace("\\n", "\n"))
}

/// The value of the `-c`, `--command`, or `--session-command` option of `args`, read with `spec`.
fn option_script(args: &[&str], spec: &Spec) -> Option<String> {
    let (options, _) = parse(args, spec);
    values(&options, &COMMAND_OPTIONS)
        .first()
        .map(|script| (*script).to_owned())
}

/// The first operand of `trap` after its options: the command that runs on the signal. `trap -`
/// resets a handler, and `trap -l` and `trap -p` only list, so those give `None`.
fn trap_script(args: &[&str]) -> Option<String> {
    let (_, operands) = parse(args, &TRAP);
    let script = operands.first()?;
    (*script != "-").then(|| (*script).to_owned())
}

/// The script of `flock FILE -c CMD`, or of `flock -c CMD FILE`. `flock FILE CMD ARGS` runs its
/// command without a shell, and the wrapper skip reads that form.
fn flock_script(args: &[&str]) -> Option<String> {
    let (options, operands) = parse(args, &FLOCK);
    if let Some(script) = values(&options, &COMMAND_OPTIONS).first() {
        return Some((*script).to_owned());
    }
    // The first operand is the lock file. `-c` can follow it.
    match operands.get(1..)? {
        ["-c" | "--command", script, ..] => Some((*script).to_owned()),
        _ => None,
    }
}

/// The command of `watch`. It joins its operands with spaces and gives them to `sh -c`.
fn watch_script(args: &[&str]) -> Option<String> {
    let (_, operands) = parse(args, &WATCH);
    (!operands.is_empty()).then(|| operands.join(" "))
}

/// The commands that `ssh` runs: the words after the host, which the remote shell reads, and the
/// command of each option that runs one on this host.
fn ssh_script(args: &[&str]) -> Option<String> {
    let (options, operands) = parse(args, &SSH);
    let mut scripts: Vec<String> = values(&options, &["o"])
        .into_iter()
        .filter_map(local_command)
        .collect();
    if let Some(remote) = operands.get(1..).filter(|rest| !rest.is_empty()) {
        scripts.push(remote.join(" "));
    }
    (!scripts.is_empty()).then(|| scripts.join("\n"))
}

/// The command of an `-o ProxyCommand=CMD`, `LocalCommand`, or `KnownHostsCommand` value. The name
/// does not depend on case, and a space can stand for the `=`.
fn local_command(option: &str) -> Option<String> {
    let (name, command) = option.split_once(['=', ' ', '\t'])?;
    let name = name.to_ascii_lowercase();
    SSH_LOCAL_COMMANDS
        .contains(&name.as_str())
        .then(|| command.trim_start_matches(['=', ' ', '\t']).to_owned())
}
