//! Queries in the PostGIS container that `scripts/test-postgis` starts.

use std::{
    env,
    io::Write,
    process::{Command, Output, Stdio},
};

/// Runs a psql script in one session.
fn psql(script: &str) -> Output {
    let container =
        env::var("POSTGIS_CONTAINER").expect("scripts/test-postgis sets POSTGIS_CONTAINER");
    let mut child = Command::new("docker")
        .args(["exec", "-i", &container, "psql", "-XqAt", "-U", "postgres"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("docker runs");
    child
        .stdin
        .take()
        .expect("stdin is piped")
        .write_all(script.as_bytes())
        .expect("psql reads its script");
    child.wait_with_output().expect("psql ends")
}

/// Runs a script that must succeed.
pub fn execute(script: &str) {
    let output = psql(&format!("\\set ON_ERROR_STOP on\n{script}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The one value each query selects, or the database's error.
pub fn select(queries: &[String]) -> Vec<Result<String, String>> {
    // psql writes errors to stderr, so `:ERROR` puts each one in its query's place on stdout.
    let script: String = queries
        .iter()
        .map(|q| format!("{q};\n\\if :ERROR\n\\echo ERROR: :LAST_ERROR_MESSAGE\n\\endif\n"))
        .collect();
    let output = psql(&format!("SET TimeZone = 'UTC';\n{script}"));
    let results: Vec<_> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| match line.strip_prefix("ERROR: ") {
            Some(error) => Err(error.to_string()),
            None => Ok(line.to_string()),
        })
        .collect();
    assert_eq!(
        results.len(),
        queries.len(),
        "a query must give one line: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    results
}
