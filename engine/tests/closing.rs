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

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_is_not_explained_with_what_was_said_another_time() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("explains"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Quiet")).await;
    let fail = engine.server_folder(&id).unwrap().join("fail.txt");
    let help = async |why: &str| {
        std::fs::write(&fail, why).unwrap();
        engine.start(&id).await.unwrap();
        let crashed = |s: &Snapshot| matches!(s.servers[0].phase, Phase::Crashed(_));
        let Phase::Crashed(trouble) = until(&engine, "the crash", crashed).await.servers.remove(0).phase else { unreachable!() };
        trouble.help
    };
    assert_eq!(
        help("java.lang.IllegalStateException: first").await,
        "The last thing it said was: java.lang.IllegalStateException: first"
    );
    // Java complains about an option without calling it an error.
    let silent = "without none.jar\nUnrecognized VM option 'UseNothing'";
    let unknown = "It didn't explain why. Look in Console.";
    assert_eq!(help(silent).await, unknown, "that was the time before");

    // What bonfire writes on its own is not something the server said either.
    std::fs::create_dir(engine.folder().join("servidores").join(&id).join("amigos.json")).unwrap();
    engine.edit(&id, |r| _ = r.friends.insert("Ana".into(), Access::default())).unwrap();
    assert_eq!(help(silent).await, unknown);
    let warned = engine.lines(&id, 0).into_iter().any(|l| l.text.starts_with("Your friends can't join"));
    assert!(warned, "without that notice this proves nothing");
}
