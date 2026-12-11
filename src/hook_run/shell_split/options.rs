//! A small option reader for the programs in `launchers.rs`. It reads the short and long forms that
//! `getopt` reads: a cluster of short flags, an attached or separate value, a long name cut short,
//! and `--` before the operands.

/// The options of one program.
pub(super) struct Spec {
    /// The short options that take a value.
    pub(super) short_values: &'static str,
    /// The long options, with whether each takes a value.
    pub(super) long: &'static [(&'static str, bool)],
    /// Whether the first operand ends the options. Every word after it is an operand, so it is
    /// the command of a program such as `watch` or `ssh`.
    pub(super) stop_at_operand: bool,
}

/// Each option as its name, `c` or `command`, with its value when it takes one.
pub(super) type Options<'a> = Vec<(String, Option<&'a str>)>;

/// The value of each option in `names`, in order.
pub(super) fn values<'a>(options: &Options<'a>, names: &[&str]) -> Vec<&'a str> {
    options
        .iter()
        .filter(|(name, _)| names.contains(&name.as_str()))
        .filter_map(|(_, value)| *value)
        .collect()
}

/// Whether any option in `names` is present.
pub(super) fn has(options: &Options<'_>, names: &[&str]) -> bool {
    options
        .iter()
        .any(|(name, _)| names.contains(&name.as_str()))
}

/// Read `args` with `spec`. The result is the options and the operands.
pub(super) fn parse<'a>(args: &[&'a str], spec: &Spec) -> (Options<'a>, Vec<&'a str>) {
    let (mut options, mut operands) = (Options::new(), Vec::new());
    let mut iter = args.iter().copied();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            operands.extend(iter);
            break;
        }
        if let Some(long) = arg.strip_prefix("--") {
            options.push(long_option(long, spec, &mut iter));
        } else if let Some(cluster) = arg.strip_prefix('-').filter(|c| !c.is_empty()) {
            short_options(cluster, spec, &mut iter, &mut options);
        } else {
            operands.push(arg);
            if spec.stop_at_operand {
                operands.extend(iter);
                break;
            }
        }
    }
    (options, operands)
}

/// The full name of the long option that `name` stands for, with whether it takes a value. A name
/// cut short stands for the one option that it starts, and it needs two characters.
fn resolve(name: &str, spec: &Spec) -> Option<(&'static str, bool)> {
    if let Some(exact) = spec.long.iter().find(|(full, _)| *full == name) {
        return Some(*exact);
    }
    let mut matches = spec
        .long
        .iter()
        .filter(|(full, _)| name.len() >= 2 && full.starts_with(name));
    let found = matches.next()?;
    matches.next().is_none().then_some(*found)
}

/// Read a long option. `long` is the word after `--`.
fn long_option<'a>(
    long: &'a str,
    spec: &Spec,
    iter: &mut impl Iterator<Item = &'a str>,
) -> (String, Option<&'a str>) {
    let (name, attached) = long
        .split_once('=')
        .map_or((long, None), |(name, value)| (name, Some(value)));
    match resolve(name, spec) {
        Some((full, true)) => (full.to_owned(), attached.or_else(|| iter.next())),
        Some((full, false)) => (full.to_owned(), None),
        None => (name.to_owned(), None),
    }
}

/// Read a cluster of short options. The first option that takes a value ends the cluster, and the
/// rest of the cluster, or the next word, is its value.
fn short_options<'a>(
    cluster: &'a str,
    spec: &Spec,
    iter: &mut impl Iterator<Item = &'a str>,
    out: &mut Options<'a>,
) {
    for (index, flag) in cluster.char_indices() {
        if !spec.short_values.contains(flag) {
            out.push((flag.to_string(), None));
            continue;
        }
        let attached = &cluster[index + flag.len_utf8()..];
        let value = if attached.is_empty() {
            iter.next()
        } else {
            Some(attached)
        };
        out.push((flag.to_string(), value));
        return;
    }
}
