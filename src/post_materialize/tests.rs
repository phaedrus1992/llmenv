use std::time::Duration;

use super::*;

fn entry(command: &[&str]) -> PostMaterialize {
    PostMaterialize {
        name: "n".into(),
        when: Vec::new(),
        engines: Vec::new(),
        command: command.iter().map(|s| (*s).to_string()).collect(),
        timeout_secs: None,
        bundle_origin: None,
    }
}

#[test]
fn a_command_over_its_limit_is_killed_with_its_children() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("late");
    let script = format!("(sleep 2; touch '{}') & wait", marker.display());
    let mut slow = entry(&["sh", "-c", &script]);
    slow.timeout_secs = Some(1);
    let error = run_one(&slow, dir.path(), &[]).unwrap_err().to_string();
    assert!(error.contains("limit of 1 s"), "{error}");
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!marker.exists(), "the child of the command still ran");
}

#[test]
fn an_error_shows_the_last_20_lines_and_the_status() {
    let dir = tempfile::tempdir().unwrap();
    let noisy = entry(&[
        "sh",
        "-c",
        "i=1; while [ $i -le 30 ]; do echo line$i; i=$((i+1)); done; exit 7",
    ]);
    let error = run_one(&noisy, dir.path(), &[]).unwrap_err().to_string();
    assert!(error.contains("exit status: 7"), "{error}");
    assert!(
        error.contains("line30") && error.contains("line11"),
        "{error}"
    );
    assert!(!error.contains("line10\n"), "{error}");
}

#[test]
fn a_missing_program_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let error = run_one(&entry(&["llmenv-no-such-program"]), dir.path(), &[]).unwrap_err();
    assert!(format!("{error:#}").contains("cannot start 'llmenv-no-such-program'"));
}

#[test]
fn bad_entries_are_refused() {
    let mut unknown = entry(&["true"]);
    unknown.engines = vec!["vim".into()];
    let mut long = entry(&["true"]);
    long.timeout_secs = Some(301);
    for bad in [entry(&[]), unknown, long] {
        assert!(validate("config.yaml", &[bad]).is_err());
    }
    assert!(validate("config.yaml", &[entry(&["true"])]).is_ok());
}

#[test]
fn a_command_runs_in_the_folder_of_its_source_and_resolves_its_program_there() {
    let source = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    std::fs::create_dir(source.path().join("hooks")).unwrap();
    std::fs::write(source.path().join("hooks/setup.sh"), "touch ran\n").unwrap();
    let mut relative = entry(&["sh", "hooks/setup.sh"]);
    relative.bundle_origin = Some(source.path().to_path_buf());
    run_one(&relative, out.path(), &[]).unwrap();
    assert!(source.path().join("ran").exists());
}

#[test]
fn every_engine_has_a_folder_variable_that_a_command_receives() {
    let folder = Path::new("/tmp/llmenv-folder");
    for adapter in crate::adapter::registered_adapters() {
        let vars = adapter.env_vars(folder, folder).unwrap();
        assert!(
            vars.iter()
                .any(|(key, _)| FOLDER_VARS.contains(&key.as_str())),
            "{} has no variable in FOLDER_VARS: {vars:?}",
            adapter.name()
        );
    }
}

#[cfg(unix)]
#[test]
fn launch_keeps_a_signal_after_the_commands_ran() {
    const NAME: &str = "post_materialize::tests::launch_keeps_a_signal_after_the_commands_ran";
    const CHILD: &str = "LLMENV_TEST_SIGNAL_CHILD";
    if std::env::var_os(CHILD).is_some() {
        // Without the handover, SIGHUP has its default action and ends this process.
        super::process::hold_and_release_signals().unwrap();
        super::leave_signals_to_caller();
        signal_hook::low_level::raise(signal_hook::consts::SIGHUP).unwrap();
        return;
    }
    // A signal reaches every test of a shared process, so it goes to a process of its own.
    // nosemgrep: rust.lang.security.current-exe.current-exe
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([NAME, "--exact"])
        .env(CHILD, "1")
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
}
