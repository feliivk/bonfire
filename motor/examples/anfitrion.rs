//! Enciende un servidor que ya está en bonfire y entra en él como lo haría un
//! amigo, por el túnel, para probarlo con un Minecraft de verdad:
//!
//! `cargo run --release -p motor --example anfitrion -- C:\carpeta [internet]`
//!
//! En la carpeta tiene que haber una `bonfire` con el servidor. Deja escrita la
//! dirección en `direccion.txt`, manda al servidor cada línea de `orden.txt` y
//! espera a que aparezca un archivo `fin`. La orden `admitir` mete en la lista
//! blanca a quien se haya quedado fuera.

use anyhow::{Context, Result, ensure};
use motor::sources::Endpoints;
use motor::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::time::sleep;
use tunel::Network;

async fn open(dir: &Path, network: Network) -> Result<Engine> {
    Engine::open(Config {
        dir: dir.into(),
        endpoints: Endpoints { news: None, ..Default::default() },
        network,
        helper: std::env::current_exe()?,
        system_java: true,
        places: motor::Places::default(),
    })
    .await
}

#[tokio::main]
async fn main() -> Result<()> {
    if interrupt_if_asked() {
        return Ok(());
    }
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().context("Falta la carpeta")?);
    let far = args.next().is_some_and(|a| a == "internet");
    let network = if far { Network::Internet } else { Network::Local };
    let (end, told, orders) = (dir.join("fin"), dir.join("direccion.txt"), dir.join("orden.txt"));
    let _ = (std::fs::remove_file(&end), std::fs::remove_file(&told));
    // Sin internet no podría volver a encontrar el servidor de la última vez.
    let _ = std::fs::remove_dir_all(dir.join("amigo"));

    let (host, guest) = (open(&dir.join("bonfire"), network).await?, open(&dir.join("amigo"), network).await?);
    let id = host.snapshot().servers.first().context("No hay ningún servidor en esa carpeta")?.id.clone();
    let view = || host.snapshot().servers.into_iter().find(|s| s.id == id).context("ya no está");
    host.edit(&id, |r| r.lan = false)?;
    // La invitación de la última vez se quedó unida a la identidad del amigo,
    // que se borra cada vez.
    let _ = host.revoke(&id, "Prueba").await;
    let code = host.invite(&id, "Prueba").await?;

    let clock = Instant::now();
    host.start(&id).await?;
    loop {
        match view()?.phase {
            Phase::On => break,
            Phase::Crashed(why) => anyhow::bail!("se cerró: {} · {}", why.title, why.help),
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
    std::fs::write(&told, &address)?;

    let (mut before, mut shut) = ((0, None), 0);
    while !end.exists() && clock.elapsed() < Duration::from_secs(3600) {
        let link = guest.snapshot().guests.first().and_then(|g| g.link);
        let now = (view()?.players.len(), link.map(|l| l.direct));
        if now != before {
            let way = link.map_or("sin conexión".into(), |l| format!("{} ms, directo: {}", l.rtt.as_millis(), l.direct));
            println!("{:>4} s  jugando: {}  túnel: {way}", clock.elapsed().as_secs(), now.0);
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
                if line != "admitir" {
                    host.command(&id, line)?;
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
        println!("apagado en {} s", clock.elapsed().as_secs());
    }
    guest.shutdown().await;
    host.shutdown().await;
    Ok(())
}
