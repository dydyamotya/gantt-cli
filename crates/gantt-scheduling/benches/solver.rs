use std::hint::black_box;

use chrono::{NaiveDate, TimeDelta};
use criterion::{criterion_group, criterion_main, Criterion};
use gantt_scheduling::{solve, Task, TaskId};

fn day(offset: i64) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, 1).unwrap() + TimeDelta::days(offset)
}

fn task(id: usize) -> Task {
    Task::new(TaskId(id))
}

fn duration(mut t: Task, days: i64) -> Task {
    t.duration_constraint = Some(TimeDelta::days(days));
    t
}

fn depends_on(mut t: Task, dependency: usize) -> Task {
    t.depend_on_constraints.insert(TaskId(dependency));
    t
}

fn child_of(mut t: Task, parent: usize) -> Task {
    t.child_of_constraint = Some(TaskId(parent));
    t
}

/// 200 tasks with a dependency chain and two 5-child parents.
fn typical_tasks() -> Vec<Task> {
    let parents = [181usize, 182usize];
    let mut tasks: Vec<Task> = (1..=200)
        .map(|id| {
            let t = task(id);
            if parents.contains(&id) {
                t
            } else {
                duration(t, (id as i64 % 5) + 1)
            }
        })
        .collect();

    for (group, parent) in parents.iter().enumerate() {
        for child in 1 + group * 5..=5 + group * 5 {
            tasks[child - 1] = child_of(tasks[child - 1].clone(), *parent);
        }
    }
    for id in 11..=180 {
        tasks[id - 1] = depends_on(tasks[id - 1].clone(), id - 1);
    }
    for id in 183..=200 {
        tasks[id - 1] = depends_on(tasks[id - 1].clone(), id - 1);
    }
    tasks
}

/// 1000 tasks in one dependency chain.
fn flat_chain_tasks() -> Vec<Task> {
    (1..=1000)
        .map(|id| {
            let t = duration(task(id), (id as i64 % 3) + 1);
            if id > 1 { depends_on(t, id - 1) } else { t }
        })
        .collect()
}

/// Four 3-child parents with several dependency constraints.
fn parent_heavy_tasks() -> Vec<Task> {
    let parents = [31usize, 32, 33, 34];
    let mut tasks: Vec<Task> = (1..=50)
        .map(|id| {
            if parents.contains(&id) {
                task(id)
            } else {
                duration(task(id), (id as i64 % 4) + 1)
            }
        })
        .collect();

    for (group, parent) in parents.iter().enumerate() {
        for child in 1 + group * 3..=3 + group * 3 {
            tasks[child - 1] = child_of(tasks[child - 1].clone(), *parent);
        }
    }
    for id in 13..=30 {
        tasks[id - 1] = depends_on(tasks[id - 1].clone(), id - 1);
    }
    for id in 35..=50 {
        tasks[id - 1] = depends_on(tasks[id - 1].clone(), id - 1);
    }
    tasks
}

fn bench_solve(c: &mut Criterion) {
    let start = day(0);
    let mut group = c.benchmark_group("solve");
    group.sample_size(10);

    let typical = typical_tasks();
    group.bench_function("typical_200", |b| {
        b.iter(|| black_box(solve(black_box(&typical), start).unwrap()))
    });

    let flat_chain = flat_chain_tasks();
    group.bench_function("flat_chain_1000", |b| {
        b.iter(|| black_box(solve(black_box(&flat_chain), start).unwrap()))
    });

    let parent_heavy = parent_heavy_tasks();
    group.bench_function("parent_heavy_50", |b| {
        b.iter(|| black_box(solve(black_box(&parent_heavy), start).unwrap()))
    });

    group.finish();
}

criterion_group!(benches, bench_solve);
criterion_main!(benches);
