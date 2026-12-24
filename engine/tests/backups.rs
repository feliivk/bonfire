//! Backups that go wrong, or that could not hold everything.

mod common;

use common::origin::{Origin, put};
use common::*;
use engine::backup::Reason;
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
