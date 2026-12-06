use serde_json::json;

use super::{deny_reason, guarded_tools, is_tmp_path};

pub(super) const RULE: &str = "Use \"$TMPDIR\" for scratch files. /tmp is not cleaned up.";

pub(super) fn bash(command: &str) -> Option<String> {
    deny_reason(&json!({"tool_name": "Bash", "tool_input": {"command": command}}))
}

/// [`bash`] in a session where `TMPDIR` is set, as llmenv sets it. A test that uses `$TMPDIR` must
/// not depend on the environment of the machine that runs it, because the guard denies a variable
/// that it cannot resolve.
fn bash_in_session(command: &str) -> Option<String> {
    bash(&format!(
        "TMPDIR=/home/u/.cache/llmenv/state/tmp; {command}"
    ))
}

fn file_tool(tool: &str, key: &str, path: &str) -> Option<String> {
    deny_reason(&json!({"tool_name": tool, "tool_input": {key: path}}))
}

#[test]
fn a_bash_write_to_tmp_is_denied_with_the_tmpdir_rule() {
    let denied = [
        "echo hi > /tmp/out.txt",
        "echo hi >/tmp/out.txt",
        "echo hi >> /tmp/out.txt",
        "cmd 2>/tmp/err.log",
        "cmd &>/tmp/all.log",
        "cmd >| /tmp/force.txt",
        "echo hi | tee /tmp/out.txt",
        "echo hi | tee -a /tmp/out.txt",
        "cp build.log /tmp/build.log",
        "cp -r a b /tmp/dest",
        "cp -t /tmp a b",
        "cp --target-directory=/tmp a",
        "mv out.txt /tmp/out.txt",
        "install -m 644 a /tmp/a",
        "install -d /tmp/dir",
        "mkdir -p /tmp/work/sub",
        "touch /tmp/flag",
        "mktemp /tmp/scratch.XXXXXX",
        "mktemp -d -p /tmp",
        "mktemp --tmpdir=/tmp",
        "touch -r ref.txt /tmp/flag",
        "sudo tee /tmp/out.txt",
        "env FOO=1 cp a /tmp/a",
        "bash -c 'echo hi > /tmp/out.txt'",
        "echo $(touch /tmp/inner)",
        "cd repo && make 2> /private/tmp/make.log",
        "touch /var/folders/ab/cd/T/x",
        "touch /private/var/folders/ab/cd/T/x",
        "touch /tmp/../tmp/x",
        "touch /home/user/../../tmp/x",
        "touch //tmp//x",
        "touch /TMP/x",
        "touch '/tmp/with space'",
        "mkdir /tmp",
        "unzip a.zip -d /tmp",
        "unzip -qd /tmp/x a.zip",
        "for f in a b; do cp $f /tmp/; done",
        "if true; then touch /tmp/x; fi",
        "if false; then :; else touch /tmp/x; fi",
        "until false; do touch /tmp/x; done",
        "while true; do touch /tmp/x; break; done",
        "! touch /tmp/x",
        "case $x in a) touch /tmp/x ;; esac",
    ];
    for command in denied {
        let reason = bash(command).unwrap_or_else(|| panic!("allowed: {command}"));
        assert!(reason.contains(RULE), "{command}: {reason}");
    }
}

#[test]
fn the_forms_that_the_option_scan_did_not_read_are_denied() {
    let denied = [
        // find actions (#4061).
        "find . -name '*.md' -exec touch /tmp/x \\;",
        "find . -exec cp {} /tmp/ \\;",
        "find . -execdir mkdir -p /tmp/sub +",
        "find . -fprint /tmp/list",
        "find . -fprintf /tmp/out '%p\\n'",
        // sed in place, with and without a suffix.
        "sed -i '' s/a/b/ /tmp/x",
        "sed -i.bak -e s/a/b/ /tmp/x",
        "sed --in-place=.bak s/a/b/ /tmp/x",
        // git worktree add.
        "git worktree add /tmp/wt",
        "git -C repo worktree add -b b /tmp/wt",
        "git worktree move old /tmp/new",
        // ANSI-C quoted paths.
        "touch $'/tmp/x'",
        "echo hi > $'/tmp/x'",
        // A variable that holds a temp root.
        "X=/tmp; touch $X",
        "D=/tmp; echo hi > $D/out",
        // The braced forms must not leave the closing brace in the path.
        "X=/tmp; touch ${X}/y",
        "X=/tmp; echo hi > ${X}/out",
        "touch ${UNSET_LLMENV_DIR:-/tmp}/y",
        // A relative write after cd into a temp root.
        "cd /tmp && touch x",
        "cd /tmp; mkdir sub",
        "cd /private/tmp && cp a b",
        // A write target that a command substitution builds.
        "touch $(mktemp -u)",
        "echo hi > $(mktemp -u)",
        "cp a $(mktemp -u)",
        "install a $(mktemp)",
        "echo hi | tee $(mktemp)",
        "rsync a $(mktemp -d)",
        "sed -i s/a/b/ $(mktemp -u)",
        "git worktree add $(mktemp -d)",
        // A find that starts under a temp root, and one that runs a shell.
        "find /tmp -exec touch {} +",
        "find /tmp -type f -exec sed -i s/a/b/ {} +",
        "find . -exec sh -c 'touch /tmp/x' \\;",
        "find /tmp -execdir touch x +",
        // A `git worktree add` whose `--track` takes no value.
        "git worktree add --track -b x /tmp/wt",
        // A cd whose destination the guard cannot know.
        "cd $LLMENV_UNKNOWN_DIR && touch x",
        "cd ../../../../../../../../../../../../tmp && touch x",
        "cd - && touch x",
        "pushd /tmp && touch x",
        "popd; touch x",
        // A GNU sed that permutes the options after the file, and a prefixed long option.
        "sed /tmp/x -i s/a/b/",
        "sed --in-p s/a/b/ /tmp/x",
        // A set-but-empty variable takes the `:-` default, as the shell does.
        "X=; touch ${X:-/tmp}/y",
        // A global git option that takes a value hides the subcommand.
        "git --namespace foo worktree add /tmp/wt",
        "git --exec-path /x worktree add /tmp/wt",
        // A relative `cd` that lands in a temp root.
        "cd / && cd tmp && touch x",
        // An argument that looks like an assignment does not change the variable.
        "X=/tmp; somecmd X=/home; touch $X",
    ];
    for command in denied {
        let reason = bash(command).unwrap_or_else(|| panic!("allowed: {command}"));
        assert!(
            reason.contains("llmenv blocked this call"),
            "{command}: {reason}"
        );
    }
}

#[test]
fn a_variable_that_names_another_folder_is_allowed() {
    let allowed = [
        "X=/home/me; touch $X/x",
        "touch \"$HOME/x\"",
        "D=$TMPDIR; echo hi > $D/out",
        // The `-f` value is the script, so the operand is the file to edit.
        "sed -i -f script.sed /home/x",
        // A relative write after a `cd` out of a temp root is not under a temp root.
        "cd /tmp && cd .. && touch x",
    ];
    for command in allowed {
        assert_eq!(bash_in_session(command), None, "denied: {command}");
    }
}

#[test]
fn a_variable_that_cannot_be_resolved_is_denied_with_its_name() {
    let reason = bash("touch $UNKNOWN_DIR/x").unwrap();
    assert!(reason.contains("UNKNOWN_DIR"), "{reason}");
    assert!(reason.contains("cannot resolve"), "{reason}");
}

#[test]
fn an_ansi_c_quoted_path_is_denied_as_the_path_it_names() {
    let reason = bash("touch $'/tmp/x'").unwrap();
    assert!(reason.contains("/tmp/x"), "{reason}");
    assert!(!reason.contains("variable"), "{reason}");
}

#[test]
fn the_reason_names_the_path_that_the_command_writes() {
    let reason = bash("cp a.txt /tmp/b.txt").unwrap();
    assert_eq!(
        reason,
        "llmenv blocked this call, because it writes to /tmp/b.txt. Use \"$TMPDIR\" for scratch \
         files. /tmp is not cleaned up."
    );
}

#[test]
fn a_bash_command_that_uses_tmpdir_or_reads_tmp_is_allowed() {
    let allowed = [
        "echo hi > \"$TMPDIR/out.txt\"",
        "echo hi > $TMPDIR/out.txt",
        "echo hi > \"${TMPDIR:-.}/out.txt\"",
        "cp a \"$TMPDIR/a\"",
        "mkdir -p \"$TMPDIR/work\"",
        "touch \"$TMPDIR/flag\"",
        "mktemp",
        "mktemp -t scratch.XXXXXX",
        "mktemp -d",
        "cat /tmp/out.txt",
        "cat /tmp/out.txt > result.txt",
        "cp /tmp/out.txt ./out.txt",
        "cp -r /tmp/a /tmp/b ./dest",
        "cp -t ./dest /tmp/a",
        "mv /tmp/out.txt ./out.txt",
        "touch -r /tmp/ref.txt ./flag",
        "ls /tmp",
        "cd /tmp",
        "grep -r needle /tmp/logs",
        "diff /tmp/a /tmp/b",
        "echo hi > /dev/null",
        "cmd 2>&1",
        "cmd 2>&1 | tee out.log",
        "echo hi > /tmpfoo/x",
        "echo hi > /var/log/x",
        "git commit -m \"docs: stop writing to >/tmp/x\"",
        "echo \"cp a /tmp/b\"",
        "cat <<EOF\nuse /tmp\nEOF",
    ];
    for command in allowed {
        assert_eq!(bash_in_session(command), None, "denied: {command}");
    }
}

#[test]
fn the_file_tools_are_denied_for_a_tmp_path_and_allowed_elsewhere() {
    for (tool, key) in [
        ("Write", "file_path"),
        ("Edit", "file_path"),
        ("MultiEdit", "file_path"),
        ("NotebookEdit", "notebook_path"),
    ] {
        let reason = file_tool(tool, key, "/tmp/notes.md").unwrap();
        assert!(reason.contains(RULE), "{tool}: {reason}");
        assert!(file_tool(tool, key, "/private/tmp/notes.md").is_some());
        assert!(file_tool(tool, key, "/var/folders/aa/bb/T/notes.md").is_some());
        assert_eq!(file_tool(tool, key, "/home/user/notes.md"), None);
        assert_eq!(file_tool(tool, key, "/tmpfoo/notes.md"), None);
        assert_eq!(file_tool(tool, key, "relative/notes.md"), None);
    }
}

#[test]
fn a_read_tool_and_an_unrelated_tool_are_allowed() {
    for tool in ["Read", "Grep", "Glob", "Agent", "mcp__icm__icm_wake_up"] {
        let payload = json!({"tool_name": tool, "tool_input": {"file_path": "/tmp/x"}});
        assert_eq!(deny_reason(&payload), None, "{tool}");
    }
}

#[test]
fn a_monitor_command_is_checked_like_a_bash_command() {
    let payload = json!({"tool_name": "Monitor", "tool_input": {"command": "echo x > /tmp/y"}});
    assert!(deny_reason(&payload).is_some());
}

#[test]
fn a_shell_call_with_no_command_string_is_denied() {
    for input in [json!({}), json!({"command": 7}), json!({"command": null})] {
        let reason = deny_reason(&json!({"tool_name": "Bash", "tool_input": input}))
            .unwrap_or_else(|| panic!("allowed: {input}"));
        assert!(reason.contains("missing from the call"), "{reason}");
    }
    let no_input = json!({"tool_name": "Bash"});
    assert!(deny_reason(&no_input).is_some());
}

#[test]
fn a_command_nested_past_the_limit_is_denied_with_the_fix() {
    let command = format!("{}touch x{}", "echo $(".repeat(40), ")".repeat(40));
    let reason = bash(&command).expect("a deeply nested command is denied");
    assert!(reason.contains("cannot be checked"), "{reason}");
}

#[test]
fn a_payload_with_no_tool_name_is_denied_with_the_cause() {
    for payload in [
        json!({}),
        json!({"tool_name": 3}),
        json!({"tool_name": null}),
    ] {
        let reason = deny_reason(&payload).unwrap_or_else(|| panic!("allowed: {payload}"));
        assert!(reason.contains("the call has no tool name"), "{reason}");
    }
}

#[test]
fn a_file_tool_call_with_no_path_string_is_denied() {
    for input in [json!({}), json!({"file_path": 7}), json!({"content": "x"})] {
        let reason = deny_reason(&json!({"tool_name": "Write", "tool_input": input}))
            .unwrap_or_else(|| panic!("allowed: {input}"));
        assert!(reason.contains("the file path is missing"), "{reason}");
    }
    assert!(deny_reason(&json!({"tool_name": "Edit"})).is_some());
}

#[test]
fn a_redirect_joined_to_the_word_before_it_is_denied() {
    let denied = [
        "echo hi>/tmp/x",
        "echo hi>>/tmp/x",
        "ls>/tmp/x",
        "cmd 2>/tmp/err",
        "cmd>|/tmp/x",
        "exec 3<>/tmp/x",
        "exec {fd}>/tmp/x",
        "echo \"a b\">/tmp/x",
        "echo a>b>/tmp/x",
        "(cd repo;ls>/tmp/x)",
    ];
    for command in denied {
        let reason = bash(command).unwrap_or_else(|| panic!("allowed: {command}"));
        assert!(reason.contains(RULE), "{command}: {reason}");
    }
}

#[test]
fn a_quoted_or_relative_redirect_sign_is_not_a_redirect_to_tmp() {
    let allowed = [
        "echo \"a>/tmp/x\"",
        "echo 'a>/tmp/x'",
        "echo a\\>/tmp/x",
        "echo hi>out.txt",
        "echo hi>\"$TMPDIR/x\"",
        "cmd 2>&1",
        "cmd >&2",
        "[ 3 -gt 2 ] && echo ok",
    ];
    for command in allowed {
        assert_eq!(bash_in_session(command), None, "denied: {command}");
    }
}

#[test]
fn the_matcher_names_the_shell_tools_and_the_file_tools() {
    let tools = guarded_tools();
    for tool in [
        "Bash",
        "Monitor",
        "Write",
        "Edit",
        "MultiEdit",
        "NotebookEdit",
    ] {
        assert!(tools.contains(&tool), "{tool}");
    }
}

#[test]
fn a_tmp_path_is_judged_on_its_resolved_components() {
    for path in [
        "/tmp",
        "/tmp/",
        "/tmp/a",
        "/a/../tmp/b",
        "/private/tmp/a",
        "/var/folders",
        "/var/tmp",
        "/var/tmp/a",
        "/private/var/tmp/a",
        "/dev/shm",
        "/dev/shm/seg",
    ] {
        assert!(is_tmp_path(path), "{path}");
    }
    for path in [
        "",
        "tmp/a",
        "./tmp/a",
        "/",
        "/tmp/../etc/x",
        "/tmpx",
        "/var",
        "/var/tmpx",
        "/dev",
        "/dev/null",
        "/dev/shmx",
    ] {
        assert!(!is_tmp_path(path), "{path}");
    }
}

#[test]
fn an_opencode_patch_is_denied_when_its_patch_text_names_a_temp_file() {
    let patch =
        |text: &str| deny_reason(&json!({"tool_name": "patch", "tool_input": {"patchText": text}}));
    for header in ["Add File", "Update File", "Delete File", "Move to"] {
        let text = format!("*** Begin Patch\n*** {header}: /tmp/x.txt\n*** End Patch");
        let reason = patch(&text).unwrap_or_else(|| panic!("allowed: {header}"));
        assert!(reason.contains(RULE), "{header}: {reason}");
    }
    assert_eq!(
        patch(
            "*** Begin Patch\n*** Add File: src/a.rs\n*** Update File: /home/u/b.rs\n*** End Patch"
        ),
        None
    );
    let missing = deny_reason(&json!({"tool_name": "patch", "tool_input": {}})).unwrap();
    assert!(missing.contains("the patch text is missing"), "{missing}");
}

#[test]
fn only_the_opencode_matcher_names_the_patch_tool() {
    assert!(!guarded_tools().contains(&"patch"));
    assert!(super::opencode_tools().contains(&"patch"));
}
