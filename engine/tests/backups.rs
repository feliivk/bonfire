//! Backups that go wrong, or that could not hold everything.

mod common;

use common::origin::{Origin, put};
use common::*;
use engine::Phase;
use engine::backup::Reason;
use std::path::Path;
use std::time::Duration;

/// A plugin locks its database while the server is on. The backup goes without it, and going back
/// to that backup cannot take it away.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_backup_could_not_read_stays_on_going_back_to_it() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("without-one"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Without one")).await;
    let files = engine.server_folder(&id).unwrap();
    put(&files, "world/level.dat", "yesterday");
    put(&files, "plugins/map/x.mv.db", "data");
    let database = held(&files.join("plugins/map/x.mv.db"));
    engine.backup(&id).await.unwrap();
    drop(database);
    let copy = view(&engine, &id).backups[0].file.clone();

    put(&files, "world/level.dat", "today");
    put(&files, "plugins/map/x.mv.db", "more data");
    put(&files, "plugins/map/new.txt", "made later");
    assert_eq!(engine.restore(&id, &copy, false).await.unwrap(), None);
    let now = || (text(files.join("world/level.dat")), text(files.join("plugins/map/x.mv.db")));
    assert_eq!(now(), ("yesterday".into(), "more data".into()));
    assert!(!files.join("plugins/map/new.txt").exists(), "only what it could not read stays");

    // That backup does not hold everything there is now, so the next change needs one that does.
    let reasons = || view(&engine, &id).backups.iter().map(|b| b.reason).collect::<Vec<_>>();
    assert_eq!(reasons(), [Reason::Safety, Reason::Manual]);
    engine.restore(&id, &copy, false).await.unwrap();
    assert_eq!(reasons(), [Reason::Safety, Reason::Safety, Reason::Manual]);
    assert_eq!(now(), ("yesterday".into(), "more data".into()));
    engine.shutdown().await;
}

/// The orders about saving, one after another.
fn saving(files: &Path) -> Vec<String> {
    text(files.join("orders.txt")).lines().filter(|l| l.starts_with("save")).map(String::from).collect()
}

/// For a backup the world stops saving. If it stayed that way, a power cut would lose everything
/// played since.
#[tokio::test(flavor = "multi_thread")]
async fn a_backup_that_fails_leaves_the_world_saving() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("fails"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Fails")).await;
    let files = engine.server_folder(&id).unwrap();
    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;

    // Where its folder should go there is a file.
    put(&home.0, &format!("copias/{id}"), "in the way");
    engine.backup(&id).await.unwrap_err();
    ordered(&files, "save-on").await;
    assert_eq!(saving(&files), ["save-off", "save-all flush", "save-on"]);
    let now = view(&engine, &id);
    assert_eq!((now.phase, now.backups), (Phase::On, vec![]));

    // And the next one goes well.
    std::fs::remove_file(home.0.join("copias").join(&id)).unwrap();
    engine.backup(&id).await.unwrap();
    assert_eq!(view(&engine, &id).backups.len(), 1);
    engine.shutdown().await;
}
