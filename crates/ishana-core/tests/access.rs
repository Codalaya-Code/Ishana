//! What an access key opens, and what it does not.

use ishana_core::{Access, Database, Edit, Forbidden, Path};
use proptest::collection::vec;
use proptest::prelude::*;
use serde_json::{Value, json};

fn path(text: &str) -> Path {
    text.parse().unwrap()
}

fn paths(texts: &[&str]) -> Vec<Path> {
    texts.iter().map(|text| path(text)).collect()
}

#[test]
fn a_path_opens_itself_and_everything_below() {
    let access = Access::new(paths(&["/users/user_1", "/public"]), paths(&["/chat"]));
    for open in ["/users/user_1", "/users/user_1/name/first", "/public/a"] {
        assert!(access.can_read(&path(open)), "{open}");
    }
    for closed in [
        "/",
        "/users",
        "/users/user_10",
        "/users/user_2",
        "/public_private",
        "/Public",
        "/other/public",
        "/chat",
    ] {
        assert!(!access.can_read(&path(closed)), "{closed}");
    }
    assert!(access.can_write(&path("/chat/m1")));
    assert!(!access.can_write(&path("/public")));
}

#[test]
fn nothing_is_open_by_default() {
    let nothing = Access::default();
    assert!(!nothing.can_read(&Path::root()) && !nothing.can_write(&Path::root()));
    let full = Access::full();
    for any in ["/", "/a", "/a/b"] {
        assert!(full.can_read(&path(any)) && full.can_write(&path(any)));
    }
}

#[test]
fn the_order_of_paths_does_not_matter() {
    let one = Access::new(paths(&["/a", "/b", "/a"]), vec![]);
    assert_eq!(one, Access::new(paths(&["/b", "/a"]), vec![]));
    assert_ne!(one, Access::new(vec![], paths(&["/a", "/b"])));
}

#[test]
fn a_write_cannot_replace_a_plain_value_above_its_path() {
    let mut db = Database::new();
    db.set(&path("/a"), json!(5)).unwrap();
    let low = Access::new(vec![], paths(&["/a/b"]));
    let high = Access::new(vec![], paths(&["/a"]));
    let set = |value: Value| Edit::set(path("/a/b/c"), value).unwrap();
    let update = |value: Value| {
        let values = json!({ "c": value }).as_object().unwrap().clone();
        Edit::update(path("/a/b"), values).unwrap()
    };

    for edit in [set(json!(1)), update(json!(1))] {
        assert_eq!(db.check(&edit, &low), Err(Forbidden(path("/a"))));
        assert_eq!(db.check(&edit, &high), Ok(()));
    }
    // These change nothing.
    for edit in [
        set(json!(null)),
        update(json!({})),
        Edit::delete(path("/a/b")),
    ] {
        assert_eq!(db.check(&edit, &low), Ok(()));
        assert_eq!(db.apply(edit).unwrap().change, None);
    }

    db.delete(&path("/a")).unwrap();
    assert_eq!(db.check(&set(json!(1)), &low), Ok(()));
    let outside = Edit::delete(path("/a"));
    assert_eq!(db.check(&outside, &low), Err(Forbidden(path("/a"))));
}

/// Keys that begin with each other are the likeliest to be mixed up.
fn any_path() -> impl Strategy<Value = String> {
    let key = prop::sample::select(vec!["a", "ab", "b", "1", "01"]);
    vec(key, 0..4).prop_map(|keys| format!("/{}", keys.join("/")))
}

proptest! {
    #[test]
    fn it_agrees_with_comparing_text(allowed in vec(any_path(), 0..4), asked in any_path()) {
        // With a slash after every key, a path covers another exactly when its
        // text is the start of the other's.
        let full = |text: &str| format!("{}/", text.trim_end_matches('/'));
        let expected = allowed.iter().any(|text| full(&asked).starts_with(&full(text)));
        let list: Vec<Path> = allowed.iter().map(|text| path(text)).collect();
        prop_assert_eq!(Access::new(list.clone(), vec![]).can_read(&path(&asked)), expected);
        prop_assert_eq!(Access::new(vec![], list).can_write(&path(&asked)), expected);
    }
}
