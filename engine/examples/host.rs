//! Turns on a server that is already in bonfire and joins it as a friend would, through the tunnel,
//! to try it with a real Minecraft:
//!
//! `cargo run --release -p engine --example host -- C:\folder [internet] [announce] [go-back]
//! [play “instance”]`
//!
//! The folder has to contain a `bonfire` one with the server. It leaves the friend's address
//! written in `address.txt` and the inviter's in `own.txt`, sends the server each line of
//! `order.txt` and waits for an `end` file to appear. The `admit` order adds to the allowlist
//! whoever was left out. `backup`, `things`, `give-back`, `kick`, `ban` and `pardon` do the same
//! as the Players buttons with the last person who joined, and `operator` and `remove` give the
//! friend that permission or take it away. If it does not turn on because of a mod, it does what
//! the window suggests.
//!
//! With `announce`, the server shows up in the list of the Minecraft open on this PC. With `play`,
//! it also opens that instance itself, like the window's button. With `go-back`, at the end it
//! goes back to the last backup and turns on again.

use anyhow::{Context, Result, ensure};
use engine::sources::Endpoints;
use engine::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::time::sleep;
use tunnel::Network;

async fn open(dir: &Path, network: Network, places: Places) -> Result<Engine> {
    Engine::open(Config {
        dir: dir.into(),
        endpoints: Endpoints { news: None, ..Default::default() },
        network,
        helper: std::env::current_exe()?,
        system_java: true,
        places,
    })
    .await
}

/// What someone is carrying, without saying who it is.
fn told(things: &Things) -> String {
    let some: Vec<String> = things.items.iter().take(6).map(|(name, many)| format!("{name} ×{many}")).collect();
    format!("level {}, {} different things: {}", things.level, things.items.len(), some.join(", "))
}

/// What the buttons on the players page do.
async fn act(host: &Engine, id: &str, who: &str, what: &str) -> Result<String> {
    match what {
        "backup" => host.backup(id).await?,
        "kick" => host.kick(id, who).await?,
        "ban" => host.ban(id, who, true).await?,
        "pardon" => host.ban(id, who, false).await?,
        "operator" | "remove" => host.allow(id, Some("Test"), |a| a.operator = what == "operator")?,
        "things" | "give-back" => {
            let has = host.belongings(id, who).await?;
            let last = has.kept.first();
            if what == "give-back" {
                host.give_back(id, who, &last.context("There is nothing to give back")?.from).await?;
            }
            let kept = last.map_or("nothing".into(), |k| format!("{} from {}", told(&k.things), k.at.format("%H:%M:%S")));
            return Ok(format!("carries {} · saved ({}): {kept}", has.now.as_ref().map_or("?".into(), told), has.kept.len()));
        }
        _ => anyhow::bail!("I do not know that order"),
    }
    Ok("yes".into())
}

#[tokio::main]
async fn main() -> Result<()> {
    if interrupt_if_asked() {
        return Ok(());
    }
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().context("The folder is missing")?);
    let words: Vec<String> = args.collect();
    let far = words.iter().any(|a| a == "internet");
    let with = words.iter().position(|a| a == "play").and_then(|i| words.get(i + 1));
    let network = if far { Network::Internet } else { Network::Local };
    let back = words.iter().any(|a| a == "go-back");
    let (end, told, orders) = (dir.join("end"), dir.join("address.txt"), dir.join("order.txt"));
    let _ = (std::fs::remove_file(&end), std::fs::remove_file(&told));
    // Without internet it could not find last time's server again.
    let _ = std::fs::remove_dir_all(dir.join("friend"));

    // Whoever joins looks at the real launchers on this PC, and only if asked.
    let theirs = match with.is_some() || words.iter().any(|a| a == "announce") {
        true => {
            let Places { launchers, programs, nearby, .. } = Places::usual();
            Places { launchers, programs, nearby, ..Places::default() }
        }
        false => Places::default(),
    };
    let host = open(&dir.join("bonfire"), network, Places::default()).await?;
    let guest = open(&dir.join("friend"), network, theirs).await?;
    let id = host.snapshot().servers.first().context("There is no server in that folder")?.id.clone();
    let view = || host.snapshot().servers.into_iter().find(|s| s.id == id).context("it is gone");
    host.edit(&id, |r| r.lan = false)?;
    // Last time's invite stayed tied to the friend's identity, which is erased every time.
    let _ = host.revoke(&id, "Test").await;
    let code = host.invite(&id, "Test").await?;

    // Like the window, when asked to find out where they came from. The list is read after opening.
    sleep(Duration::from_secs(4)).await;
    if host.unnamed(&id) > 0 {
        println!("recognized {:?} mods of {}", host.identify(&id).await, view()?.addons.len());
    }

    let clock = Instant::now();
    host.start(&id).await?;
    let mut tries = 0;
    loop {
        match view()?.phase {
            Phase::On => break,
            Phase::Crashed(Trouble { title, fix: Some(fix), .. }) if !fix.files.is_empty() && tries < 4 => {
                tries += 1;
                println!("{:>4} s  {title} · {:?} {:?}", clock.elapsed().as_secs(), fix.why, fix.names);
                println!("        asked for by {:?}; {} files change", fix.needed, fix.files.len());
                host.mend(&id).await?;
            }
            Phase::Crashed(why) => {
                host.lines(&id, 0).iter().rev().take(150).rev().for_each(|line| println!("{}", line.text));
                anyhow::bail!("it closed: {} · {}", why.title, why.help)
            }
            _ => sleep(Duration::from_millis(500)).await,
        }
        ensure!(clock.elapsed() < Duration::from_secs(480), "it took too long");
    }
    println!("on in {} s", clock.elapsed().as_secs());
    // The friend knows nothing about this server, because here there are two bonfire: if they
    // joined right away, they would take the port from the voice chat, which opens later.
    sleep(Duration::from_secs(3)).await;
    if let Phase::Crashed(why) = view()?.phase {
        anyhow::bail!("it closed as soon as it turned on: {} · {}", why.title, why.help);
    }

    match far {
        true => guest.join(&code)?,
        false => guest.join_at(&code, host.host_addr(&id))?,
    };
    let mine = loop {
        match guest.snapshot().guests.into_iter().next() {
            Some(g) if g.news.is_some() && g.address.is_some() => break g,
            _ => sleep(Duration::from_millis(200)).await,
        }
        ensure!(clock.elapsed() < Duration::from_secs(600), "the friend could not join");
    };
    let address = mine.address.context("no address")?;
    println!("the friend has the address {address} and also {:?}", mine.sides);
    std::fs::write(dir.join("own.txt"), view()?.address)?;
    std::fs::write(&told, &address)?;
    if let Some(with) = with {
        let whose = Whose::Friend(mine.id);
        let ways = guest.ways(&whose).await?;
        for w in &ways {
            println!("{} · {} · it lacks {} · direct: {} · sure: {}", w.name, w.launcher, w.lacks, w.direct, w.sure);
        }
        let way = ways.iter().find(|w| w.name == *with).context("That instance does not work for this server")?;
        guest.play_with(&whose, &way.id).await?;
        println!("{:>4} s  opened {}", clock.elapsed().as_secs(), way.name);
    }

    let (mut before, mut shut, mut last) = ((0, None), 0, String::new());
    while !end.exists() && clock.elapsed() < Duration::from_secs(3600) {
        let link = guest.snapshot().guests.first().and_then(|g| g.link);
        let players = view()?.players;
        if let Some(player) = players.last() {
            last = player.name.clone();
        }
        let now = (players.len(), link.map(|l| l.direct));
        if now != before {
            let way = link.map_or("no connection".into(), |l| format!("{} ms, direct: {}", l.rtt.as_millis(), l.direct));
            let who: Vec<_> = players.iter().map(|p| &p.who).collect();
            println!("{:>4} s  playing: {} {who:?}  tunnel: {way}", clock.elapsed().as_secs(), now.0);
            before = now;
        }
        let refused = view()?.refused;
        if refused.len() != shut {
            println!(
                "{:>4} s  not in the allowlist: {} {:?}",
                clock.elapsed().as_secs(),
                refused.len(),
                refused.first().map(|p| &p.who)
            );
            shut = refused.len();
        }
        if !view()?.phase.alive() {
            println!("the server is no longer on: {:?}", view()?.phase);
            break;
        }
        if let Ok(lines) = std::fs::read_to_string(&orders) {
            std::fs::remove_file(&orders)?;
            for line in lines.lines().filter(|l| !l.trim().is_empty()) {
                println!("{:>4} s  order: {line}", clock.elapsed().as_secs());
                if ["backup", "things", "give-back", "kick", "ban", "pardon", "operator", "remove"].contains(&line) {
                    let done = act(&host, &id, &last, line).await.unwrap_or_else(|e| format!("no: {e:#}"));
                    println!("{:>4} s  {line}: {done}", clock.elapsed().as_secs());
                    continue;
                }
                if line != "admit" {
                    host.command(&id, &line.replace("{who}", &last))?;
                    continue;
                }
                for player in &refused {
                    let done = host.admit(&id, &player.name, true).await;
                    println!(
                        "{:>4} s  admitted: {}",
                        clock.elapsed().as_secs(),
                        done.map_or_else(|e| e.to_string(), |()| "yes".into())
                    );
                }
            }
        }
        sleep(Duration::from_millis(500)).await;
    }
    let clock = Instant::now();
    if view()?.phase.alive() {
        host.stop(&id).await?;
        while view()?.phase.alive() {
            sleep(Duration::from_millis(200)).await;
        }
        println!("off in {} s: {:?}", clock.elapsed().as_secs(), view()?.phase);
    }
    if back {
        let copy = view()?.backups.first().context("There is no backup")?.file.clone();
        let clock = Instant::now();
        let left = host.restore(&id, &copy, false).await?;
        println!(
            "went back to {copy} in {} s, with {} backups; set aside: {left:?}",
            clock.elapsed().as_secs(),
            view()?.backups.len()
        );
        let clock = Instant::now();
        host.start(&id).await?;
        while view()?.phase != Phase::On {
            ensure!(!view()?.phase.idle() && clock.elapsed() < Duration::from_secs(480), "did not turn on: {:?}", view()?.phase);
            sleep(Duration::from_millis(500)).await;
        }
        println!("on again in {} s", clock.elapsed().as_secs());
        let clock = Instant::now();
        host.stop(&id).await?;
        while view()?.phase.alive() {
            sleep(Duration::from_millis(200)).await;
        }
        println!("off in {} s: {:?}", clock.elapsed().as_secs(), view()?.phase);
    }
    guest.shutdown().await;
    host.shutdown().await;
    Ok(())
}
