use std::process::Command;

fn temp_path(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "dystrail-cli-{label}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ))
}

#[test]
fn cli_list_scenarios_writes_output() {
    let exe = env!("CARGO_BIN_EXE_dystrail-tester");
    let output_path = temp_path("list");
    let status = Command::new(exe)
        .args(["--list-scenarios", "--output"])
        .arg(&output_path)
        .status()
        .expect("run cli");
    assert!(status.success());
    let content = std::fs::read_to_string(output_path).expect("read output");
    assert!(content.contains("Available scenarios"));
}

#[test]
fn cli_runs_with_unknown_browser_and_json_report() {
    let exe = env!("CARGO_BIN_EXE_dystrail-tester");
    let output_path = temp_path("run");
    let output = Command::new(exe)
        .args([
            "--mode",
            "browser",
            "--browsers",
            "unknown",
            "--report",
            "json",
            "--scenarios",
            "smoke",
            "--iterations",
            "1",
            "--seeds",
            "1",
            "--output",
        ])
        .arg(&output_path)
        .output()
        .expect("run cli");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stdout.contains("Dystrail Automated Tester") || stderr.contains("Unknown browser"));
}

#[test]
fn cli_plays_deluxe_rules_to_the_end_of_the_trail() {
    let exe = env!("CARGO_BIN_EXE_dystrail-tester");
    let output_path = temp_path("deluxe");
    let status = Command::new(exe)
        .args(["--mechanics", "otdeluxe", "--iterations", "3"])
        .args(["--seeds", "1337", "--report", "csv", "--output"])
        .arg(&output_path)
        .status()
        .expect("run cli");
    assert!(status.success());
    let content = std::fs::read_to_string(&output_path).expect("read output");
    std::fs::remove_file(&output_path).ok();
    let header: Vec<&str> = content.lines().next().expect("header").split(',').collect();
    let column = |name: &str| header.iter().position(|h| *h == name).expect(name);
    let (scenario, days, miles) = (
        column("scenario"),
        column("days_survived"),
        column("miles_traveled"),
    );
    let conservative: Vec<Vec<&str>> = content
        .lines()
        .skip(1)
        .map(|line| {
            line.split(',')
                .map(|cell| cell.trim_matches('"'))
                .collect::<Vec<_>>()
        })
        .filter(|row| row.get(scenario) == Some(&"Classic - Conservative"))
        .collect();
    assert_eq!(conservative.len(), 3);
    let cause = column("ending_cause");
    let mut arrived = 0;
    for row in conservative {
        let miles: f32 = row[miles].parse().expect("miles");
        let days: u32 = row[days].parse().expect("days");
        // A party either reaches the end of the trail or is lost on the way.
        if row[cause] == "boss.victory" {
            assert!((90..=240).contains(&days), "days {days}");
            assert!((miles - 2083.0).abs() < 1.0, "miles {miles}");
            arrived += 1;
        } else {
            assert!(days > 0 && miles < 2083.0, "days {days}, miles {miles}");
        }
    }
    assert!(arrived >= 2, "only {arrived} of 3 parties arrived");
}
