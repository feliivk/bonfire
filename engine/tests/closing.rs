//! Turning on and off when something else gets in the way: a hung program, a crash halfway through
//! a backup, or a player who writes what only the game should say.

mod common;

use common::origin::Origin;
use common::*;
use engine::*;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::timeout;

#[tokio::test(flavor = "multi_thread")]
async fn turning_on_does_not_wait_for_the_java_of_another() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("two-javas"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Ready")).await;
    // The other one asks for an older Java, and its download goes on for minutes.
    origin.stuck.store(true, Ordering::Relaxed);
    let other = engine.create(scratch("Slow", "vanilla", "1.20.1")).unwrap();
    let busy = |s: &Snapshot| s.servers.iter().any(|v| v.id == other && v.job.as_ref().is_some_and(|j| j.label.contains("Java")));
    until(&engine, "the other Java", busy).await;
    timeout(LIMIT, engine.start(&id)).await.expect("it waits for the other one's Java").unwrap();
    phase(&engine, Phase::On).await;
    assert_eq!(view(&engine, &other).phase, Phase::Installing);

    // Each one ends up with its own.
    origin.stuck.store(false, Ordering::Relaxed);
    ready(&engine, &other).await;
    assert_eq!(view(&engine, &other).record.build.as_ref().unwrap().java, 17);
    engine.shutdown().await;
}
