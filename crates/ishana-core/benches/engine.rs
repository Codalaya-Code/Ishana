//! Reads and writes on a small and a large tree.

use std::hint::black_box;
use std::time::Duration;

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use ishana_core::{Database, Path};
use serde_json::{Map, Value, json};

fn database(users: usize) -> Database {
    let users: Map<String, Value> = (0..users)
        .map(|n| {
            let user = json!({
                "name": format!("User {n}"),
                "age": n % 90,
                "online": n % 2 == 0,
                "location": { "lat": 12.97, "lng": 77.59 },
            });
            (format!("user_{n}"), user)
        })
        .collect();
    let mut db = Database::new();
    db.set(&Path::root(), json!({ "users": users })).unwrap();
    db
}

fn paths(users: usize, field: &str) -> Vec<Path> {
    // Steps through the users out of order, to avoid only hitting warm memory.
    (0..1_000)
        .map(|n| {
            let user = n * 7_919 % users;
            format!("/users/user_{user}{field}").parse().unwrap()
        })
        .collect()
}

fn engine(c: &mut Criterion) {
    for (name, users) in [("100 users", 100), ("100,000 users", 100_000)] {
        let mut db = database(users);
        let ages = paths(users, "/age");
        let whole_users = paths(users, "");
        let mut group = c.benchmark_group(name);

        let mut next = ages.iter().cycle();
        group.bench_function("get one value", |b| {
            b.iter(|| black_box(db.get(next.next().unwrap())));
        });

        let mut next = whole_users.iter().cycle();
        group.bench_function("get one user as JSON text", |b| {
            b.iter(|| serde_json::to_string(&db.get(next.next().unwrap())).unwrap());
        });

        let mut next = ages.iter().cycle();
        let mut n = 0;
        group.bench_function("set one value", |b| {
            b.iter(|| {
                n += 1;
                db.set(next.next().unwrap(), json!(n)).unwrap()
            });
        });

        let mut next = whole_users.iter().cycle();
        group.bench_function("update two values", |b| {
            b.iter(|| {
                n += 1;
                let values = Map::from_iter([("age".into(), json!(n)), ("n".into(), json!(n))]);
                db.update(next.next().unwrap(), values).unwrap()
            });
        });

        let mut next = ages.iter().cycle();
        group.bench_function("set one value after a snapshot", |b| {
            b.iter(|| {
                n += 1;
                let snapshot = db.snapshot();
                db.set(next.next().unwrap(), json!(n)).unwrap();
                snapshot
            });
        });

        group.bench_function("take a snapshot", |b| b.iter(|| db.snapshot()));

        group.sample_size(10);
        group.bench_function("whole tree as JSON text", |b| {
            b.iter_batched(
                || db.snapshot(),
                |snapshot| serde_json::to_string(&snapshot.get(&Path::root())).unwrap(),
                BatchSize::PerIteration,
            );
        });
        group.finish();
    }
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_millis(1_500));
    targets = engine
}
criterion_main!(benches);
