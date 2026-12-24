//! Tries a real Minecraft server from beginning to end: downloads it, turns it on, makes a backup
//! while it runs, asks the allowlist for someone who does not exist, turns it off and goes back to
//! that backup. The made-up one of the tests only says what we believe Minecraft says:
//!
//! `cargo run --release -p engine --example real -- C:\an\empty\folder vanilla 26.3 accept`
//!
//! `accept` means that whoever types it accepts Minecraft's license (https://aka.ms/MinecraftEULA).
//! Instead of the version, `new` is the latest stable one. It only listens on this PC, so Windows
//! asks nothing. The whole console is left in `console.txt`.

use anyhow::{Context, Result, ensure};
use engine::art::Flame;
use engine::land::Land;
use engine::sources::Endpoints;
use engine::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::time::sleep;

#[tokio::main]
async fn main() -> Result<()> {
    if interrupt_if_asked() {
        return Ok(());
    }
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().context("An empty folder is missing")?);
    let (kind, wanted) = (args.next().context("The kind of server is missing")?, args.next().context("The version is missing")?);
    ensure!(args.next().as_deref() == Some("accept"), "Minecraft's license has to be accepted to try this");
    std::fs::create_dir_all(&dir)?;
    ensure!(std::fs::read_dir(&dir)?.next().is_none(), "That folder is not empty");

    let engine = Engine::open(Config {
        dir: dir.join("bonfire"),
        endpoints: Endpoints { news: None, ..Default::default() },
        network: tunnel::Network::Local,
        helper: std::env::current_exe()?,
        system_java: true,
        places: Places::default(),
    })
    .await?;
    let result = go(&engine, &kind, &wanted).await;
    let lines = engine.snapshot().servers.first().map(|s| engine.lines(&s.id, 0)).unwrap_or_default();
    let console: String = lines.iter().map(|l| format!("{} {:?} {}\n", l.time, l.level, l.text)).collect();
    std::fs::write(dir.join("console.txt"), console)?;
    engine.shutdown().await;
    println!("{kind} {wanted}: {}", if result.is_ok() { "GOOD" } else { "BAD" });
    result
}

async fn go(engine: &Engine, kind: &str, wanted: &str) -> Result<()> {
    let version = match wanted {
        "new" => {
            engine.releases("minecraft", kind).await?.into_iter().find(|r| !r.testing).context("There is no stable one")?.version
        }
        _ => wanted.to_string(),
    };
    let clock = Instant::now();
    let said = |what: &str| println!("{kind} {version} · {:>4.1} s · {what}", clock.elapsed().as_secs_f32());
    let way = NewWay::Scratch { kind: kind.into(), version: version.clone(), settings: BTreeMap::new(), world: None };
    let id = engine.create(NewServer {
        name: "Trial [of] Ñandú".into(),
        flame: Flame::Soul,
        land: Land::Forest,
        group: String::new(),
        game: "minecraft".into(),
        memory: 2048,
        terms: true,
        way,
    })?;
    let view = || engine.snapshot().servers.into_iter().find(|s| s.id == id).context("it is gone");
    let settle = async |wanted: Phase, limit: u64| {
        let end = Instant::now() + Duration::from_secs(limit);
        loop {
            let now = view()?;
            if now.phase == wanted && now.job.is_none() {
                return anyhow::Ok(());
            }
            ensure!(!matches!(now.phase, Phase::Crashed(_)), "it fell: {:?}", now.phase);
            ensure!(Instant::now() < end, "it stayed at {:?}, waiting for {wanted:?}", now.phase);
            sleep(Duration::from_millis(100)).await;
        }
    };
    settle(Phase::Off, 400).await?;
    said("installed");
    // Outside this PC nobody has to see it, and Windows would ask about the firewall. The usual port
    // may belong to the server somebody is playing on.
    let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    engine.edit(&id, |r| (r.lan, r.port) = (false, port))?;

    engine.start(&id).await?;
    settle(Phase::On, 400).await?;
    said("on");
    let backup = Instant::now();
    engine.backup(&id).await.context("the backup with the server on")?;
    said(&format!("backup made with the server on, in {:.1} s", backup.elapsed().as_secs_f32()));
    let made = view()?.backups;
    ensure!(made.len() == 1 && made[0].size > 0, "there is one backup, and not {made:?}");

    let answer =
        engine.admit(&id, "nobody_16_long_x", true).await.err().context("a name that does not exist went in")?.to_string();
    ensure!(answer.contains("didn't find"), "the allowlist answered: {answer}");
    said("the allowlist says that the name does not exist");

    let off = Instant::now();
    engine.stop(&id).await?;
    settle(Phase::Off, 90).await?;
    said(&format!("off, in {:.1} s", off.elapsed().as_secs_f32()));
    engine.restore(&id, &made[0].file, false).await.context("going back to the backup")?;
    engine.start(&id).await?;
    settle(Phase::On, 200).await?;
    said("on again, with the world of the backup");
    engine.stop(&id).await?;
    settle(Phase::Off, 90).await?;
    Ok(())
}
