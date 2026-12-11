//! The operands of the commands that write a file by name: which word is the place that the
//! command writes to, and which words are only read.

use super::writers;

/// Whether a `-t` or `--target-directory` option is present without its value, which happens when
/// a command substitution held the value and the splitter hoisted it out.
pub(super) fn target_value_missing(args: &[&str]) -> bool {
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

/// Every operand of a command that writes all of them. An option with an attached value, such as
/// `--tmpdir=/tmp`, gives the value. `touch -r FILE` reads `FILE`, so that value is skipped.
pub(super) fn all_operands<'a>(name: &str, args: &[&'a str]) -> Vec<&'a str> {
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
pub(super) fn missing_destination(args: &[&str]) -> bool {
    let has_target = args.iter().any(|arg| {
        *arg == "-t"
            || (arg.starts_with("-t") && !arg.starts_with("--"))
            || arg.starts_with("--target-dir")
    });
    !has_target && operand_count(args) < 2
}

/// The number of words that are not options. A word after `--` is an operand even with a dash.
fn operand_count(args: &[&str]) -> usize {
    let mut options_done = false;
    let mut count = 0;
    for arg in args {
        if *arg == "--" && !options_done {
            options_done = true;
        } else if options_done || !arg.starts_with('-') {
            count += 1;
        }
    }
    count
}

/// The place that `cp`, `mv`, `install`, or `ln` writes to: the `-t` or `--target-directory` value,
/// else the last operand. A `-t` can be attached (`-t/tmp`) or stand in a cluster (`-rt`). The
/// sources are reads, so they are not returned.
pub(super) fn destination<'a>(args: &[&'a str]) -> Option<&'a str> {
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
pub(super) fn last_operand<'a>(args: &[&'a str]) -> Option<&'a str> {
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
pub(super) fn rsync_destination<'a>(args: &[&'a str]) -> Option<&'a str> {
    last_operand(args)
}
