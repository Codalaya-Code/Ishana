//! What is still there after the server stops and starts again.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use ishana_server::{Config, Server, StartError, StoreError, Timings};
use serde_json::{Value, json};

use crate::common::{SOON, TestServer};

/// A config that saves in a new folder.
fn saving(name: &str) -> Config {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("saving-{name}"));
    let _ = fs::remove_dir_all(&folder);
    Config {
        listen: "127.0.0.1:0".parse().unwrap(),
        data: Some(folder),
        ..Config::default()
    }
}

async fn stop(server: TestServer) {
    server.stop.send(()).unwrap();
    let ended = tokio::time::timeout(SOON, server.running).await;
    ended.unwrap().unwrap().unwrap();
}

#[tokio::test]
async fn data_survives_a_restart() {
    let config = saving("restart");
    let data = json!({
        "10": "after 9",
        "9": [null, {}, [1.0, 0.1], "é"],
        "deep": { "a": { "b": { "c": true } } },
        "exact": [0.30000000000000004, 1e300, -0.0, 9007199254740993_u64, 5e-324],
        "text": "\"quoted\"\n\u{0}",
    });
    let server = TestServer::start_config(&config, Timings::default()).await;
    let mut client = server.client().await;
    client.set("/", data.clone()).await;
    client.set("/gone", json!({ "a": 1, "b": 2 })).await;
    client.set("/gone", Value::Null).await;
    client.set("/time", json!({ ".sv": "timestamp" })).await;
    let time = client.get("/time").await;
    stop(server).await;

    // Twice, because the second start reads what the first one left alone.
    for _ in 0..2 {
        let server = TestServer::start_config(&config, Timings::default()).await;
        let mut client = server.client().await;
        let reply = client.ask(json!({ "op": "get", "path": "/" })).await;
        let mut expected = data.clone();
        expected["time"] = time.clone();
        assert_eq!(reply["value"].to_string(), expected.to_string());
        assert_eq!(reply["rev"], json!(4));
        stop(server).await;
    }

    let server = TestServer::start_config(&config, Timings::default()).await;
    assert_eq!(server.client().await.set("/next", json!(1)).await, 5);
    stop(server).await;
}

#[tokio::test]
async fn a_client_that_does_not_leave_costs_no_data() {
    let config = saving("stuck");
    let timings = Timings {
        shutdown: Duration::from_millis(300),
        linger: Duration::from_secs(60),
        ..Timings::default()
    };
    let server = TestServer::start_config(&config, timings).await;
    let mut client = server.client().await;
    let request =
        json!({ "op": "onDisconnect", "action": "set", "path": "/online", "value": false });
    assert_eq!(client.ask(request).await["ok"], json!(true));
    client.set("/online", json!(true)).await;
    // This client never reads the close message, so its connection stays open.
    stop(server).await;

    let server = TestServer::start_config(&config, Timings::default()).await;
    let online = server.client().await.get("/online").await;
    assert_eq!(online, json!(false));
    drop(client);
    stop(server).await;
}

#[tokio::test]
async fn the_file_shrinks_after_much_is_deleted() {
    let config = saving("shrink");
    let file = config.data.clone().unwrap().join("data.redb");
    let size = || fs::metadata(&file).unwrap().len();
    let server = TestServer::start_config(&config, Timings::default()).await;
    let mut client = server.client().await;
    client.set("/kept", json!("here")).await;
    for n in 0..30 {
        let text = "x".repeat(900_000);
        client.set(&format!("/large/{n}"), json!(text)).await;
    }
    stop(server).await;
    assert!(size() > 27_000_000, "{}", size());

    let server = TestServer::start_config(&config, Timings::default()).await;
    let mut client = server.client().await;
    client.set("/large", Value::Null).await;
    stop(server).await;

    let server = TestServer::start_config(&config, Timings::default()).await;
    assert!(size() < 5_000_000, "{}", size());
    let all = server.client().await.get("/").await;
    assert_eq!(all, json!({ "kept": "here" }));
    stop(server).await;
}

#[tokio::test]
async fn two_servers_cannot_share_a_folder() {
    let config = saving("shared");
    let server = TestServer::start_config(&config, Timings::default()).await;
    let second = Server::bind(&config).await.map(|_| ());
    let in_use = matches!(second, Err(StartError::Store(StoreError::InUse(_))));
    assert!(in_use, "{second:?}");
    stop(server).await;
    assert!(Server::bind(&config).await.is_ok());
}

#[tokio::test]
async fn an_unfinished_file_is_replaced_and_a_damaged_one_is_not() {
    let config = saving("damaged");
    let folder = config.data.clone().unwrap();
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("data.redb.new"), "half").unwrap();
    assert!(Server::bind(&config).await.is_ok());

    let file = folder.join("data.redb");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    fs::write(&file, "not a database").unwrap();
    assert!(Server::bind(&config).await.is_err());
    assert_eq!(fs::read(&file).unwrap(), b"not a database");
}
