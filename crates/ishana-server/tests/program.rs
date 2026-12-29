//! Tests of the real program: its options, config file and exit codes.

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn program() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ishana-server"))
}

/// Writes a config file for one test.
fn config(name: &str, text: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.toml"));
    fs::write(&path, text).unwrap();
    path
}

/// Runs the program with a config that it should refuse.
fn refusal(name: &str, text: &str) -> String {
    let path = config(name, text);
    let output = program().arg("--config").arg(path).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn it_reports_its_version() {
    let output = program().arg("--version").output().unwrap();
    let expected = concat!("ishana-server ", env!("CARGO_PKG_VERSION"), "\n");
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn bad_config_files_are_explained() {
    let error = refusal("misspelled", "open = true\nlisen = \"127.0.0.1:0\"\n");
    assert!(error.contains("misspelled.toml"), "{error}");
    assert!(error.contains("unknown field `lisen`"), "{error}");

    let error = refusal("small", "open = true\n[limits]\nread_bytes = 0\n");
    assert!(error.contains("limits.read_bytes"), "{error}");

    let error = refusal("public", "open = true\nlisten = \"0.0.0.0:0\"\n");
    assert!(error.contains("only allows localhost"), "{error}");

    let error = refusal("no_mode", "listen = \"127.0.0.1:0\"\n");
    assert!(error.contains("nobody could connect"), "{error}");

    let missing = program().args(["--config", "missing.toml"]).output();
    let missing = missing.unwrap();
    assert_eq!(missing.status.code(), Some(1));
    let error = String::from_utf8(missing.stderr).unwrap();
    assert!(error.contains("cannot read missing.toml"), "{error}");
}

#[cfg(unix)]
#[test]
fn it_starts_and_stops() {
    let text = "open = true\nlisten = \"127.0.0.1:0\"\n[logs]\nformat = \"json\"\n";
    for signal in ["-TERM", "-INT"] {
        let mut server = program()
            .arg("--config")
            .arg(config("start", text))
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut logs = BufReader::new(server.stderr.take().unwrap());
        let mut line = String::new();
        logs.read_line(&mut line).unwrap();
        let first: serde_json::Value = serde_json::from_str(&line).unwrap();
        let message = first["fields"]["message"].as_str().unwrap();
        assert!(
            message.starts_with("listening on ws://127.0.0.1:"),
            "{line}"
        );

        let id = server.id().to_string();
        let sent = Command::new("kill").args([signal, &id]).status().unwrap();
        assert!(sent.success());
        assert_eq!(server.wait().unwrap().code(), Some(0));
        let mut rest = String::new();
        logs.read_to_string(&mut rest).unwrap();
        assert!(rest.contains("\"stopped\""), "{rest}");
    }
}
