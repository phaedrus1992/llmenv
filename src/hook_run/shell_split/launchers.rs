//! The programs that run one of their arguments as a command, other than a shell and `eval`:
//! `env -S`, `trap`, `su`, `runuser`, `script`, `flock`, `watch`, and `ssh` (#4353). The splitter
//! reads that argument as a command, so a write behind one of them is seen.

use super::{program, skip_keywords, skip_wrappers};

/// The programs that [`launched_command`] reads. The wrapper skip stops at each of them, so
/// `flock`, which is also a wrapper, keeps its `-c` script.
const LAUNCHERS: [&str; 7] = ["trap", "su", "runuser", "script", "flock", "watch", "ssh"];

/// The command that a segment hands to another program to run: the script of `trap`, the `-c`
/// value of `su` and its kin, the command of `watch`, or the remote command of `ssh`. `None` when
/// the segment runs no such command.
pub(super) fn launched_command(words: &[String]) -> Option<String> {
    let words: Vec<&str> = words
        .iter()
        .map(|w| w.trim_start_matches(['(', '{']))
        .filter(|w| !w.is_empty())
        .collect();
    let words = skip_wrappers(skip_keywords(&words), &LAUNCHERS);
    let (first, tail) = words.split_first()?;
    launched_script(program(first), tail)
}

fn launched_script(name: &str, args: &[&str]) -> Option<String> {
    match name {
        "trap" => trap_script(args),
        "su" => command_option(args, "gGsw", &["group", "supp-group", "shell"]),
        "runuser" => command_option(args, "gGsuw", &["group", "supp-group", "shell", "user"]),
        "script" => command_option(args, "EIOBTmo", &["echo", "log-in", "log-out", "log-io"]),
        "flock" => flock_script(args),
        "watch" => watch_script(args),
        "ssh" => ssh_script(args),
        _ => None,
    }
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
            _ => {
                if let Some(value) = word
                    .strip_prefix("-S")
                    .or_else(|| word.strip_prefix("--split-string="))
                {
                    return Some(value.to_owned());
                }
                if !word.starts_with('-') && !word.contains('=') {
                    return None;
                }
            }
        }
    }
    None
}

/// The first operand of `trap` after its options: the command that runs on the signal. `trap -`
/// resets a handler, and `trap -l` and `trap -p` only list, so those give `None`.
fn trap_script(args: &[&str]) -> Option<String> {
    args.iter()
        .find(|arg| !(arg.starts_with('-') && arg.len() > 1))
        .filter(|arg| **arg != "-")
        .map(|arg| (*arg).to_owned())
}

/// The value of the `-c` or `--command` option in `args`. `short_values` lists the other short
/// options that take a value, and `long_values` the long ones. The value can be attached
/// (`-cCMD`, `--command=CMD`), or stand in the next word, and a short cluster such as `-lc` ends
/// with it. A long name can be cut short, as `--comm`.
fn command_option(args: &[&str], short_values: &str, long_values: &[&str]) -> Option<String> {
    let mut iter = args.iter().copied();
    while let Some(arg) = iter.next() {
        if let Some(long) = arg.strip_prefix("--") {
            let (name, attached) = long
                .split_once('=')
                .map_or((long, None), |(n, v)| (n, Some(v)));
            if name.len() >= 2 && "command".starts_with(name) {
                return attached.or_else(|| iter.next()).map(str::to_owned);
            }
            if attached.is_none() && long_values.contains(&name) {
                iter.next();
            }
        } else if let Some(cluster) = arg.strip_prefix('-') {
            for (index, flag) in cluster.char_indices() {
                if flag != 'c' && !short_values.contains(flag) {
                    continue;
                }
                let attached = &cluster[index + flag.len_utf8()..];
                let value = if attached.is_empty() {
                    iter.next()
                } else {
                    Some(attached)
                };
                return if flag == 'c' {
                    value.map(str::to_owned)
                } else {
                    // The value of another option is not the script. Keep reading the words.
                    command_option(&iter.collect::<Vec<_>>(), short_values, long_values)
                };
            }
        }
    }
    None
}

/// The script of `flock FILE -c CMD`, or of `flock -c CMD FILE`. `flock FILE CMD ARGS` runs its
/// command without a shell, and the wrapper skip reads that form.
fn flock_script(args: &[&str]) -> Option<String> {
    let mut iter = args.iter().copied();
    while let Some(arg) = iter.next() {
        match arg {
            "-c" | "--command" => return iter.next().map(str::to_owned),
            "-w" | "--timeout" | "--wait" | "-E" | "--conflict-exit-code" => {
                iter.next();
            }
            _ if arg.starts_with("--command=") => {
                return arg.strip_prefix("--command=").map(str::to_owned);
            }
            _ if arg.starts_with('-') && arg.len() > 1 => {
                // A cluster such as `-xc` ends with the option that takes the next word.
                let short = !arg.starts_with("--");
                if short && arg.ends_with('c') {
                    return iter.next().map(str::to_owned);
                }
                if short && arg.ends_with(['w', 'E']) {
                    iter.next();
                }
            }
            // The lock file. Only an option right after it can still be `-c`.
            _ => {
                return match iter.next() {
                    Some("-c" | "--command") => iter.next().map(str::to_owned),
                    _ => None,
                };
            }
        }
    }
    None
}

/// The command of `watch`. It joins its operands with spaces and gives them to `sh -c`.
fn watch_script(args: &[&str]) -> Option<String> {
    let mut iter = args.iter().copied();
    while let Some(arg) = iter.next() {
        match arg {
            "--" => return join_rest(None, iter),
            "-n" | "--interval" => {
                iter.next();
            }
            _ if arg.starts_with('-') && arg.len() > 1 => {
                if !arg.starts_with("--") && arg.ends_with('n') {
                    iter.next();
                }
            }
            _ => return join_rest(Some(arg), iter),
        }
    }
    None
}

/// The short options of `ssh` that take a value.
const SSH_VALUE_OPTIONS: &str = "BbcDEeFIiJLlmOoPpQRSWw";

/// The command that `ssh` runs: the words after the host, which the remote shell reads. The
/// `ProxyCommand` and `LocalCommand` options of `-o` run a command on this host.
fn ssh_script(args: &[&str]) -> Option<String> {
    let mut iter = args.iter().copied();
    let mut scripts: Vec<String> = Vec::new();
    while let Some(arg) = iter.next() {
        let Some(cluster) = arg.strip_prefix('-').filter(|cluster| !cluster.is_empty()) else {
            scripts.extend(join_rest(None, iter));
            break;
        };
        let Some((index, flag)) = cluster
            .char_indices()
            .find(|(_, flag)| SSH_VALUE_OPTIONS.contains(*flag))
        else {
            continue;
        };
        let attached = &cluster[index + flag.len_utf8()..];
        let value = if attached.is_empty() {
            iter.next().unwrap_or_default()
        } else {
            attached
        };
        if flag == 'o' {
            scripts.extend(local_command(value));
        }
    }
    (!scripts.is_empty()).then(|| scripts.join("\n"))
}

/// The command of an `-o ProxyCommand=CMD` or `-o LocalCommand=CMD` value. The name does not
/// depend on case, and a space can stand for the `=`.
fn local_command(option: &str) -> Option<String> {
    let (name, command) = option.split_once(['=', ' ', '\t'])?;
    ["proxycommand", "localcommand"]
        .iter()
        .any(|known| name.eq_ignore_ascii_case(known))
        .then(|| command.trim_start_matches(['=', ' ', '\t']).to_owned())
}

/// `first`, if any, and the rest of `words`, joined with spaces. `None` when that is empty.
fn join_rest<'a>(first: Option<&'a str>, words: impl Iterator<Item = &'a str>) -> Option<String> {
    let joined = first.into_iter().chain(words).collect::<Vec<_>>().join(" ");
    (!joined.is_empty()).then_some(joined)
}
