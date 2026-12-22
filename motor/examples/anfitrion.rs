//! Enciende un servidor que ya está en bonfire y entra en él como lo haría un
//! amigo, por el túnel, para probarlo con un Minecraft de verdad:
//!
//! `cargo run --release -p motor --example anfitrion -- C:\carpeta [internet] [anunciar] [volver] [jugar «instancia»]`
//!
//! En la carpeta tiene que haber una `bonfire` con el servidor. Deja escrita la
//! dirección del amigo en `direccion.txt` y la de quien invita en `propia.txt`,
//! manda al servidor cada línea de `orden.txt` y espera a que aparezca un archivo
//! `fin`. La orden `admitir` mete en la lista blanca a quien se haya quedado fuera.
//! `copia`, `cosas`, `devolver`, `echar`, `vetar` y `perdonar` hacen lo mismo que
//! los botones de Jugadores con la última persona que entró, y `operador` y
//! `quitar` le dan ese permiso al amigo o se lo quitan. Si no enciende por un mod,
//! hace lo que propone la ventana.
//!
//! Con `anunciar`, el servidor sale en la lista del Minecraft que esté abierto en
//! este PC. Con `jugar`, además, abre él el de esa instancia, como el botón de la
//! ventana. Con `volver`, al terminar vuelve a la última copia y enciende otra vez.

use anyhow::{Context, Result, ensure};
use motor::sources::Endpoints;
use motor::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::time::sleep;
use tunel::Network;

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

/// Lo que lleva alguien, sin decir quién es.
fn told(things: &Things) -> String {
    let some: Vec<String> = things.items.iter().take(6).map(|(name, many)| format!("{name} ×{many}")).collect();
    format!("nivel {}, {} cosas distintas: {}", things.level, things.items.len(), some.join(", "))
}

/// Lo que hacen los botones de la página de jugadores.
async fn act(host: &Engine, id: &str, who: &str, what: &str) -> Result<String> {
    match what {
        "copia" => host.backup(id).await?,
        "echar" => host.kick(id, who).await?,
        "vetar" => host.ban(id, who, true).await?,
        "perdonar" => host.ban(id, who, false).await?,
        "operador" | "quitar" => host.allow(id, Some("Prueba"), |a| a.operator = what == "operador")?,
        "cosas" | "devolver" => {
            let has = host.belongings(id, who).await?;
            let last = has.kept.first();
            if what == "devolver" {
                host.give_back(id, who, &last.context("No hay nada que devolver")?.from).await?;
            }
            let kept = last.map_or("nada".into(), |k| format!("{} de las {}", told(&k.things), k.at.format("%H:%M:%S")));
            return Ok(format!("lleva {} · guardado ({}): {kept}", has.now.as_ref().map_or("?".into(), told), has.kept.len()));
        }
        _ => anyhow::bail!("no conozco esa orden"),
    }
    Ok("sí".into())
}

#[tokio::main]
async fn main() -> Result<()> {
    if interrupt_if_asked() {
        return Ok(());
    }
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().context("Falta la carpeta")?);
    let words: Vec<String> = args.collect();
    let far = words.iter().any(|a| a == "internet");
    let with = words.iter().position(|a| a == "jugar").and_then(|i| words.get(i + 1));
    let network = if far { Network::Internet } else { Network::Local };
    let back = words.iter().any(|a| a == "volver");
    let (end, told, orders) = (dir.join("fin"), dir.join("direccion.txt"), dir.join("orden.txt"));
    let _ = (std::fs::remove_file(&end), std::fs::remove_file(&told));
    // Sin internet no podría volver a encontrar el servidor de la última vez.
    let _ = std::fs::remove_dir_all(dir.join("amigo"));

    // Quien entra mira los launchers de verdad de este PC, y solo si se pide.
    let theirs = match with.is_some() || words.iter().any(|a| a == "anunciar") {
        true => {
            let Places { launchers, programs, nearby, .. } = Places::usual();
            Places { launchers, programs, nearby, ..Places::default() }
        }
        false => Places::default(),
    };
    let host = open(&dir.join("bonfire"), network, Places::default()).await?;
    let guest = open(&dir.join("amigo"), network, theirs).await?;
    let id = host.snapshot().servers.first().context("No hay ningún servidor en esa carpeta")?.id.clone();
    let view = || host.snapshot().servers.into_iter().find(|s| s.id == id).context("ya no está");
    host.edit(&id, |r| r.lan = false)?;
    // La invitación de la última vez se quedó unida a la identidad del amigo,
    // que se borra cada vez.
    let _ = host.revoke(&id, "Prueba").await;
    let code = host.invite(&id, "Prueba").await?;

    // Como la ventana, cuando se le pide que averigüe de dónde salieron. La lista
    // se lee después de abrir.
    sleep(Duration::from_secs(4)).await;
    if host.unnamed(&id) > 0 {
        println!("reconocidos {:?} mods de {}", host.identify(&id).await, view()?.addons.len());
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
                println!("        lo piden {:?}; cambian {} archivos", fix.needed, fix.files.len());
                host.mend(&id).await?;
            }
            Phase::Crashed(why) => {
                host.lines(&id, 0).iter().rev().take(150).rev().for_each(|line| println!("{}", line.text));
                anyhow::bail!("se cerró: {} · {}", why.title, why.help)
            }
            _ => sleep(Duration::from_millis(500)).await,
        }
        ensure!(clock.elapsed() < Duration::from_secs(480), "tardó demasiado");
    }
    println!("encendido en {} s", clock.elapsed().as_secs());
    // El amigo no sabe nada de este servidor, porque aquí son dos bonfire: si
    // entrara ya, le quitaría el puerto al chat de voz, que se abre después.
    sleep(Duration::from_secs(3)).await;
    if let Phase::Crashed(why) = view()?.phase {
        anyhow::bail!("se cerró nada más encender: {} · {}", why.title, why.help);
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
        ensure!(clock.elapsed() < Duration::from_secs(600), "el amigo no pudo entrar");
    };
    let address = mine.address.context("sin dirección")?;
    println!("el amigo tiene la dirección {address} y también {:?}", mine.sides);
    std::fs::write(dir.join("propia.txt"), view()?.address)?;
    std::fs::write(&told, &address)?;
    if let Some(with) = with {
        let whose = Whose::Friend(mine.id);
        let ways = guest.ways(&whose).await?;
        for w in &ways {
            println!("{} · {} · le faltan {} · directo: {} · seguro: {}", w.name, w.launcher, w.lacks, w.direct, w.sure);
        }
        let way = ways.iter().find(|w| w.name == *with).context("Esa instancia no sirve para este servidor")?;
        guest.play_with(&whose, &way.id).await?;
        println!("{:>4} s  abierto {}", clock.elapsed().as_secs(), way.name);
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
            let way = link.map_or("sin conexión".into(), |l| format!("{} ms, directo: {}", l.rtt.as_millis(), l.direct));
            let who: Vec<_> = players.iter().map(|p| &p.who).collect();
            println!("{:>4} s  jugando: {} {who:?}  túnel: {way}", clock.elapsed().as_secs(), now.0);
            before = now;
        }
        let refused = view()?.refused;
        if refused.len() != shut {
            println!(
                "{:>4} s  fuera de la lista: {} {:?}",
                clock.elapsed().as_secs(),
                refused.len(),
                refused.first().map(|p| &p.who)
            );
            shut = refused.len();
        }
        if !view()?.phase.alive() {
            println!("el servidor ya no está encendido: {:?}", view()?.phase);
            break;
        }
        if let Ok(lines) = std::fs::read_to_string(&orders) {
            std::fs::remove_file(&orders)?;
            for line in lines.lines().filter(|l| !l.trim().is_empty()) {
                println!("{:>4} s  orden: {line}", clock.elapsed().as_secs());
                if ["copia", "cosas", "devolver", "echar", "vetar", "perdonar", "operador", "quitar"].contains(&line) {
                    let done = act(&host, &id, &last, line).await.unwrap_or_else(|e| format!("no: {e:#}"));
                    println!("{:>4} s  {line}: {done}", clock.elapsed().as_secs());
                    continue;
                }
                if line != "admitir" {
                    host.command(&id, &line.replace("{quien}", &last))?;
                    continue;
                }
                for player in &refused {
                    let done = host.admit(&id, &player.name, true).await;
                    println!(
                        "{:>4} s  admitido: {}",
                        clock.elapsed().as_secs(),
                        done.map_or_else(|e| e.to_string(), |()| "sí".into())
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
        println!("apagado en {} s: {:?}", clock.elapsed().as_secs(), view()?.phase);
    }
    if back {
        let copy = view()?.backups.first().context("No hay ninguna copia")?.file.clone();
        let clock = Instant::now();
        let left = host.restore(&id, &copy, false).await?;
        println!("vuelto a {copy} en {} s, con {} copias; aparte: {left:?}", clock.elapsed().as_secs(), view()?.backups.len());
        let clock = Instant::now();
        host.start(&id).await?;
        while view()?.phase != Phase::On {
            ensure!(!view()?.phase.idle() && clock.elapsed() < Duration::from_secs(480), "no encendió: {:?}", view()?.phase);
            sleep(Duration::from_millis(500)).await;
        }
        println!("encendido otra vez en {} s", clock.elapsed().as_secs());
        let clock = Instant::now();
        host.stop(&id).await?;
        while view()?.phase.alive() {
            sleep(Duration::from_millis(200)).await;
        }
        println!("apagado en {} s: {:?}", clock.elapsed().as_secs(), view()?.phase);
    }
    guest.shutdown().await;
    host.shutdown().await;
    Ok(())
}
