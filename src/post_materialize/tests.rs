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
