//! Compares the two maps that could hold the children of an object: `imbl`'s
//! `OrdMap`, and the standard `BTreeMap` behind an `Arc`.

use std::collections::BTreeMap;
use std::hint::black_box;
use std::sync::Arc;
use std::time::Duration;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use imbl::OrdMap;
use ishana_core::Key;

fn maps(c: &mut Criterion) {
    for size in [10, 1_000, 100_000] {
        let entries: Vec<(Key, u64)> = (0..size)
            .map(|n| (Key::new(&format!("user_{n}")).unwrap(), n))
            .collect();
        let keys: Vec<Key> = (0..1_000)
            .map(|n| entries[(n * 7_919 % size) as usize].0.clone())
            .collect();
        let mut imbl: OrdMap<Key, u64> = entries.iter().cloned().collect();
        let mut std: Arc<BTreeMap<Key, u64>> = Arc::new(entries.iter().cloned().collect());

        let mut group = c.benchmark_group("get");
        let mut next = keys.iter().cycle();
        group.bench_function(BenchmarkId::new("imbl", size), |b| {
            b.iter(|| black_box(imbl.get(next.next().unwrap())));
        });
        group.bench_function(BenchmarkId::new("BTreeMap", size), |b| {
            b.iter(|| black_box(std.get(next.next().unwrap())));
        });
        group.finish();

        let mut group = c.benchmark_group("replace");
        group.bench_function(BenchmarkId::new("imbl", size), |b| {
            b.iter(|| imbl.insert(next.next().unwrap().clone(), 1));
        });
        group.bench_function(BenchmarkId::new("BTreeMap", size), |b| {
            b.iter(|| Arc::make_mut(&mut std).insert(next.next().unwrap().clone(), 1));
        });
        group.finish();

        let mut group = c.benchmark_group("replace after a snapshot");
        group.bench_function(BenchmarkId::new("imbl", size), |b| {
            b.iter(|| {
                let snapshot = imbl.clone();
                imbl.insert(next.next().unwrap().clone(), 1);
                snapshot
            });
        });
        group.bench_function(BenchmarkId::new("BTreeMap", size), |b| {
            b.iter(|| {
                let snapshot = std.clone();
                Arc::make_mut(&mut std).insert(next.next().unwrap().clone(), 1);
                snapshot
            });
        });
        group.finish();

        let mut group = c.benchmark_group("read all");
        group.sample_size(20);
        group.bench_function(BenchmarkId::new("imbl", size), |b| {
            b.iter(|| imbl.values().sum::<u64>());
        });
        group.bench_function(BenchmarkId::new("BTreeMap", size), |b| {
            b.iter(|| std.values().sum::<u64>());
        });
        group.finish();
    }
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .warm_up_time(Duration::from_millis(300))
        .measurement_time(Duration::from_millis(1_000));
    targets = maps
}
criterion_main!(benches);
