//! The behaviour recorded in docs/decisions/0001-data-model.md.

use ishana_core::{Change, ChangeKind, Database, Node, Path, Write, WriteError};
use serde_json::{Value, json};

fn path(text: &str) -> Path {
    text.parse().unwrap()
}

fn database(value: Value) -> Database {
    let mut db = Database::new();
    db.set(&Path::root(), value).unwrap();
    db
}

fn json(node: Option<&Node>) -> Value {
    node.map_or(Value::Null, Node::to_json)
}

fn read(db: &Database, at: &str) -> Value {
    json(db.get(&path(at)))
}

fn update(db: &mut Database, at: &str, values: Value) -> Result<Write, WriteError> {
    let Value::Object(values) = values else {
        panic!("an update needs an object");
    };
    db.update(&path(at), values)
}

/// Checks that a write replaced one value, and where.
fn assert_put(write: Write, at: &str, before: Value, after: Value) {
    let Some(Change {
        path: changed,
        kind: ChangeKind::Put { old, new },
    }) = write.change
    else {
        panic!("expected a put, got {write:?}");
    };
    assert_eq!(changed, path(at));
    assert_eq!(json(old.as_ref()), before);
    assert_eq!(json(new.as_ref()), after);
}

#[test]
fn a_new_database_is_empty() {
    let db = Database::new();
    assert_eq!(db.revision(), 0);
    assert_eq!(read(&db, "/"), json!(null));
    assert_eq!(read(&db, "/a/b"), json!(null));
}

#[test]
fn set_creates_missing_parents() {
    let mut db = Database::new();
    let write = db.set(&path("/a/b/c"), json!(1)).unwrap();
    assert_eq!(write.revision, 1);
    assert_put(write, "/a/b/c", json!(null), json!(1));
    assert_eq!(read(&db, "/"), json!({ "a": { "b": { "c": 1 } } }));
}

#[test]
fn set_replaces_the_whole_value() {
    let mut db = database(json!({ "a": { "b": 1, "c": 2 } }));
    let write = db.set(&path("/a"), json!({ "d": 3 })).unwrap();
    assert_put(write, "/a", json!({ "b": 1, "c": 2 }), json!({ "d": 3 }));
    assert_eq!(read(&db, "/"), json!({ "a": { "d": 3 } }));
}

#[test]
fn a_write_that_changes_nothing_keeps_the_revision() {
    let mut db = database(json!({ "a": { "b": 1 }, "list": [1, 2] }));
    let writes = [
        db.set(&path("/a/b"), json!(1)),
        db.set(&path("/a/b"), json!(1.0)),
        db.set(&path("/a"), json!({ "b": 1, "c": null })),
        db.set(&path("/list"), json!([1.0, 2])),
        db.set(&path("/missing"), json!({})),
        db.delete(&path("/missing/child")),
        update(&mut db, "/a", json!({})),
        update(&mut db, "/a", json!({ "b": 1, "c": null })),
        update(&mut db, "/missing", json!({ "c": null })),
    ];
    for write in writes {
        let unchanged = Write {
            revision: 1,
            change: None,
        };
        assert_eq!(write.unwrap(), unchanged);
    }
}

#[test]
fn delete_removes_empty_parents() {
    let mut db = database(json!({ "a": { "b": { "c": 1 } }, "d": 2 }));
    let write = db.delete(&path("/a/b/c")).unwrap();
    assert_put(write, "/a", json!({ "b": { "c": 1 } }), json!(null));
    assert_eq!(read(&db, "/"), json!({ "d": 2 }));

    let write = db.set(&path("/d"), json!(null)).unwrap();
    assert_put(write, "/", json!({ "d": 2 }), json!(null));
    assert_eq!(read(&db, "/"), json!(null));
}

#[test]
fn delete_keeps_parents_that_hold_something() {
    let mut db = database(json!({ "a": { "b": { "c": 1 }, "d": 2 } }));
    let write = db.delete(&path("/a/b/c")).unwrap();
    assert_put(write, "/a/b", json!({ "c": 1 }), json!(null));
    assert_eq!(read(&db, "/"), json!({ "a": { "d": 2 } }));
}

#[test]
fn update_changes_only_the_named_children() {
    let mut db = database(json!({ "a": { "b": 1, "c": 2, "d": 3, "e": 4 } }));
    let values = json!({ "f": 5, "b": 1, "c": 20, "d": null, "missing": null });
    let write = update(&mut db, "/a", values).unwrap();
    assert_eq!(write.revision, 2);
    assert_eq!(read(&db, "/a"), json!({ "b": 1, "c": 20, "e": 4, "f": 5 }));

    let change = write.change.unwrap();
    assert_eq!(change.path, path("/a"));
    let ChangeKind::Merge(children) = change.kind else {
        panic!("expected a merge");
    };
    let children: Vec<_> = children
        .iter()
        .map(|c| (c.key.as_str(), json(c.old.as_ref()), json(c.new.as_ref())))
        .collect();
    assert_eq!(
        children,
        [
            ("c", json!(2), json!(20)),
            ("d", json!(3), json!(null)),
            ("f", json!(null), json!(5)),
        ]
    );
}

#[test]
fn update_can_swap_every_child() {
    let mut db = database(json!({ "a": { "b": 1 } }));
    update(&mut db, "/a", json!({ "b": null, "c": 2 })).unwrap();
    assert_eq!(read(&db, "/"), json!({ "a": { "c": 2 } }));
}

#[test]
fn update_that_removes_every_child_removes_the_parent() {
    let mut db = database(json!({ "a": { "b": 1, "c": 2 }, "d": 3 }));
    let write = update(&mut db, "/a", json!({ "b": null, "c": null })).unwrap();
    assert_put(write, "/a", json!({ "b": 1, "c": 2 }), json!(null));
    assert_eq!(read(&db, "/"), json!({ "d": 3 }));
}

#[test]
fn update_does_not_read_keys_as_paths() {
    let mut db = Database::new();
    assert!(matches!(
        update(&mut db, "/", json!({ "a/b": 1 })),
        Err(WriteError::Value(_))
    ));
}

#[test]
fn writing_below_a_plain_value_replaces_it() {
    let mut db = database(json!({ "a": 5, "d": 6 }));
    let write = db.set(&path("/a/b/c"), json!(1)).unwrap();
    assert_put(write, "/a", json!(5), json!({ "b": { "c": 1 } }));

    let write = update(&mut db, "/d", json!({ "e": 1, "f": null })).unwrap();
    assert_put(write, "/d", json!(6), json!({ "e": 1 }));

    let write = update(&mut db, "/d/e/g", json!({ "h": 1 })).unwrap();
    assert_put(write, "/d/e", json!(1), json!({ "g": { "h": 1 } }));
}

#[test]
fn deleting_below_a_plain_value_does_nothing() {
    let mut db = database(json!({ "a": 5 }));
    for write in [
        db.delete(&path("/a/b")),
        db.set(&path("/a/b/c"), json!(null)),
        update(&mut db, "/a", json!({ "b": null })),
    ] {
        assert_eq!(write.unwrap().change, None);
    }
    assert_eq!(read(&db, "/"), json!({ "a": 5 }));
}

#[test]
fn arrays_can_only_be_replaced_as_a_whole() {
    let start = json!({ "list": [{ "x": 1 }], "empty": [] });
    let mut db = database(start.clone());
    let refused = WriteError::Array(path("/list"));
    for write in [
        db.set(&path("/list/0"), json!(1)),
        db.set(&path("/list/0/x"), json!(null)),
        db.delete(&path("/list/0")),
        update(&mut db, "/list", json!({ "0": 1 })),
        update(&mut db, "/list", json!({ "0": null })),
        update(&mut db, "/list/0", json!({ "x": 2 })),
    ] {
        assert_eq!(write.unwrap_err(), refused);
    }
    assert_eq!(read(&db, "/list/0"), json!(null));
    assert_eq!(read(&db, "/"), start);
    assert_eq!(db.revision(), 1);

    db.set(&path("/list"), json!({ "0": "x" })).unwrap();
    assert_eq!(read(&db, "/list/0"), json!("x"));
    db.delete(&path("/empty")).unwrap();
    assert_eq!(read(&db, "/"), json!({ "list": { "0": "x" } }));
}

#[test]
fn a_refused_write_changes_nothing() {
    let start = json!({ "a": { "b": 1 } });
    let mut db = database(start.clone());
    let deep = (0..40).fold(json!(1), |value, _| json!({ "k": value }));
    for write in [
        db.set(&path("/a"), json!({ "b": 2, "c": { "d.e": 1 } })),
        db.set(&path("/a"), deep.clone()),
        update(&mut db, "/a", json!({ "b": 2, "c": deep })),
        update(&mut db, "/a", json!({ "b": 2, "c$": 1 })),
        // A bad key is refused even when it would delete.
        update(&mut db, "/a", json!({ "b": 2, "c$": null })),
    ] {
        assert!(matches!(write, Err(WriteError::Value(_))));
    }
    assert_eq!(read(&db, "/"), start);
    assert_eq!(db.revision(), 1);
}

#[test]
fn server_time_is_filled_in() {
    let time = json!({ ".sv": "timestamp" });
    let mut db = Database::new();
    db.advance_time(1000);
    db.set(
        &path("/a"),
        json!({ "b": { "c": time, "d": 1 }, "e": time }),
    )
    .unwrap();
    let expected = json!({ "b": { "c": 1000, "d": 1 }, "e": 1000 });
    assert_eq!(read(&db, "/a"), expected);

    db.advance_time(2000);
    update(
        &mut db,
        "/a",
        json!({ "b": null, "e": time, "f": { "g": time } }),
    )
    .unwrap();
    assert_eq!(read(&db, "/a"), json!({ "e": 2000, "f": { "g": 2000 } }));

    // The clock was set back, but the time stays where it was.
    db.advance_time(500);
    let write = db.set(&path("/now"), time).unwrap();
    assert_put(write, "/now", json!(null), json!(2000));
}

#[test]
fn server_time_is_refused_in_the_wrong_place() {
    let mut db = Database::new();
    for value in [
        json!([{ ".sv": "timestamp" }]),
        json!({ ".sv": "time" }),
        json!({ ".sv": 1 }),
        json!({ ".sv": "timestamp", "a": 1 }),
        json!({ "a": { ".sv": null } }),
    ] {
        let write = db.set(&path("/a"), value);
        assert!(matches!(write, Err(WriteError::Value(_))));
    }
    assert_eq!(db.revision(), 0);
}

#[test]
fn snapshots_do_not_change() {
    let mut db = database(json!({ "a": { "b": 1, "c": 2 } }));
    let snapshot = db.snapshot();
    db.set(&path("/a/b"), json!(10)).unwrap();
    update(&mut db, "/a", json!({ "c": null, "d": 3 })).unwrap();
    db.delete(&path("/a")).unwrap();

    assert_eq!(snapshot.revision(), 1);
    let before = json!({ "a": { "b": 1, "c": 2 } });
    assert_eq!(json(snapshot.get(&Path::root())), before);
    assert_eq!(db.revision(), 4);
}
