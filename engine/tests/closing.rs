//! Turning on and off when something else gets in the way: a hung program, a crash halfway through
//! a backup, or a player who writes what only the game should say.

mod common;

use common::origin::{Origin, put};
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

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_does_not_wait_for_a_server_that_died() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("dies-saving"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Fragile")).await;
    engine.edit(&id, |r| r.restart = false).unwrap();
    std::fs::write(engine.server_folder(&id).unwrap().join("dies-saving.txt"), "").unwrap();
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    let error = timeout(LIMIT, engine.backup(&id)).await.expect("it waits for a line that will not come").unwrap_err();
    assert!(error.to_string().contains("turned off while the backup"), "{error}");
    assert!(copies(&home, &id).is_empty(), "nothing is left halfway");
    // It is not kept busy: it can be turned on right away.
    until(&engine, "the crash", |s| matches!(s.servers[0].phase, Phase::Crashed(_))).await;
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    engine.shutdown().await;
}

/// The files in its backups folder, whole or not.
fn copies(home: &Folder, id: &str) -> Vec<String> {
    let all = std::fs::read_dir(home.0.join("copias").join(id)).into_iter().flatten().flatten();
    all.map(|file| file.file_name().to_string_lossy().into_owned()).collect()
}

/// The game's profile, with less patience for a server that does not finish turning off.
fn hurry(home: &Folder) {
    let own = include_str!("../profiles/minecraft.toml");
    let quick = own.replace("stop_seconds = 90", "stop_seconds = 2");
    assert_ne!(own, quick);
    put(&home.0, "perfiles/minecraft.toml", quick);
}

/// Waits for the server to say that, and it counts from here on.
async fn said(engine: &Engine, id: &str, line: &str) {
    until(engine, line, |_| engine.lines(id, 0).iter().any(|l| l.text == line)).await;
}

/// Since 26.3 no server says that it has saved everything, and with some mods the program stays open.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_hangs_on_closing_is_closed() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("hangs"));
    hurry(&home);
    let engine = open(&home.0, &origin).await.unwrap();
    let mut all = vec![];
    for kind in ["fabric", "paper", "vanilla"] {
        let id = installed(&engine, scratch(kind, kind, "26.3")).await;
        put(&engine.server_folder(&id).unwrap(), "hangs-on-exit.txt", "");
        engine.start(&id).await.unwrap();
        all.push(id);
    }
    until(&engine, "all on", |s| s.servers.iter().all(|v| v.phase == Phase::On)).await;
    for id in &all {
        assert!(view(&engine, id).record.restart, "it comes back by itself if it crashes");
        // Typed in the game, so that bonfire does not know someone wanted to turn it off.
        engine.command(id, "stop").unwrap();
    }
    // The log is the last thing written.
    let told = |s: &Snapshot| s.servers.iter().all(|v| v.phase.idle() && v.events[0].what != What::On);
    let now = until(&engine, "they close", told).await;
    for server in now.servers {
        assert_eq!(server.phase, Phase::Off, "it is not a crash: someone asked for it");
        assert_eq!(server.events[0].what, What::Forced, "it is not known whether it had finished saving");
    }
}

/// In creative, a line break in the name of an animal is enough to write a whole line in the console.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_player_writes_does_not_cost_a_backup() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("forged"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Creative")).await;
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    let forged = [
        ("INFO", "Stopping server"),
        ("ERROR", "Encountered an unexpected exception"),
        ("ERROR", "[voicechat] Failed to run voice chat at UDP port 1"),
    ];
    for (made, (level, line)) in forged.into_iter().enumerate() {
        engine.command(&id, &format!("write {level} {line}")).unwrap();
        said(&engine, &id, line).await;
        engine.backup(&id).await.unwrap_or_else(|e| panic!("{line}: {e}"));
        assert_eq!((copies(&home, &id).len(), view(&engine, &id).backups.len()), (made + 1, made + 1), "{line}");
    }
    assert_eq!(view(&engine, &id).phase, Phase::On);
    engine.shutdown().await;
}

/// On closing it saves the world: the backup would hold one part from before and another from after.
#[tokio::test(flavor = "multi_thread")]
async fn a_backup_cut_by_the_server_closing_is_thrown_away() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("cut"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Cut")).await;
    let files = engine.server_folder(&id).unwrap();
    put(&files, "hangs-on-exit.txt", "");
    engine.edit(&id, |r| r.restart = false).unwrap();
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    engine.backup(&id).await.unwrap();
    let good = copies(&home, &id);
    assert_eq!(good.len(), 1);

    // It stays open, so all there is to know it by is what the console says and its port.
    put(&files, "closes-saving.txt", "");
    let error = engine.backup(&id).await.unwrap_err().to_string();
    assert!(error.contains("turned off while the backup"), "{error}");
    let now = view(&engine, &id);
    assert_eq!((copies(&home, &id), now.backups.len(), now.phase), (good, 1, Phase::On));
    engine.command(&id, "crash").unwrap();
    until(&engine, "it ends", |s| s.servers[0].phase.idle()).await;
}
