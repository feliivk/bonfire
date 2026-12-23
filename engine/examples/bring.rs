//! Trae un servidor de verdad a una carpeta aparte, lo enciende, le pregunta
//! como haría Minecraft y lo apaga. Sirve para ver si bonfire sabe llevarlo sin
//! arriesgar el original, que solo se lee:
//!
//! `cargo run --release -p engine --example bring -- C:\su\carpeta C:\una\nueva [MB]`
//!
//! Solo escucha en este PC, así que Windows no pregunta nada. No enseña el
//! registro, porque lleva nombres y direcciones de gente.

use anyhow::{Context, Result, ensure};
use engine::art::Flame;
use engine::land::Land;
use engine::log::Level;
use engine::sources::Endpoints;
use engine::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::{sleep, timeout};
use tunnel::Network;

/// Tamaño y fecha de cada archivo, para saber si alguno cambió.
fn photo(root: &Path) -> Result<BTreeMap<PathBuf, (u64, SystemTime)>> {
    let (mut out, mut left) = (BTreeMap::new(), vec![root.to_path_buf()]);
    while let Some(dir) = left.pop() {
        for entry in std::fs::read_dir(dir)? {
            let (entry, path) = (entry.as_ref().map(|e| e.metadata()), entry.as_ref().map(|e| e.path()));
            match (entry, path) {
                (Ok(Ok(meta)), Ok(path)) if meta.is_dir() => left.push(path),
                (Ok(Ok(meta)), Ok(path)) => _ = out.insert(path, (meta.len(), meta.modified()?)),
                _ => {}
            }
        }
    }
    Ok(out)
}

fn varint(mut n: u32) -> Vec<u8> {
    let mut out = vec![];
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
    out
}

async fn read_varint(stream: &mut TcpStream) -> Result<u32> {
    let mut n = 0;
    for shift in (0..32).step_by(7) {
        let byte = stream.read_u8().await?;
        n |= u32::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(n);
        }
    }
    anyhow::bail!("número demasiado largo")
}

/// Lo mismo que hace Minecraft para enseñar el servidor en Multijugador.
async fn knock(port: u16) -> Result<serde_json::Value> {
    let packet = |body: Vec<u8>| [varint(body.len() as u32), body].concat();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
    let host = b"127.0.0.1";
    let hello = [vec![0], varint(763), varint(host.len() as u32), host.to_vec(), port.to_be_bytes().to_vec(), vec![1]].concat();
    stream.write_all(&[packet(hello), packet(vec![0])].concat()).await?;
    let _size = read_varint(&mut stream).await?;
    ensure!(read_varint(&mut stream).await? == 0, "no contestó a la pregunta");
    let mut text = vec![0; read_varint(&mut stream).await? as usize];
    stream.read_exact(&mut text).await?;
    Ok(serde_json::from_slice(&text)?)
}

#[tokio::main]
async fn main() -> Result<()> {
    if interrupt_if_asked() {
        return Ok(());
    }
    let mut args = std::env::args().skip(1);
    let from = PathBuf::from(args.next().context("Falta la carpeta del servidor")?);
    let to = PathBuf::from(args.next().context("Falta una carpeta nueva")?);
    let memory = args.next().and_then(|m| m.parse().ok());
    let before = photo(&from)?;

    let engine = Engine::open(Config {
        dir: to,
        endpoints: Endpoints { news: None, ..Default::default() },
        network: Network::Local,
        helper: std::env::current_exe()?,
        system_java: true,
        places: engine::Places::default(),
    })
    .await?;
    let clock = Instant::now();
    let found = engine.look("minecraft", &from).await?;
    println!(
        "{}: {} {} con {} mods, {} MB, en {:?}",
        found.name,
        found.kind,
        found.version,
        found.mods,
        found.size >> 20,
        clock.elapsed()
    );
    println!("  ajustes reconocidos: {}, otras propiedades: {}", found.settings.len(), found.advanced.properties.len());

    let clock = Instant::now();
    let id = engine.create(NewServer {
        name: found.name.clone(),
        flame: Flame::Alma,
        land: Land::Bosque,
        group: String::new(),
        game: "minecraft".into(),
        memory: memory.or(found.memory).unwrap_or(4096),
        terms: false,
        way: NewWay::Import(Box::new(found)),
    })?;
    let view = || engine.snapshot().servers.into_iter().find(|s| s.id == id).context("ya no está");
    while view()?.phase == Phase::Installing || view()?.job.is_some() {
        sleep(Duration::from_millis(100)).await;
    }
    let now = view()?;
    ensure!(now.phase == Phase::Off, "no se pudo traer: {:?}", now.phase);
    println!("traído en {:?}", clock.elapsed());
    let mut sites = BTreeMap::<String, usize>::new();
    for addon in now.addons.iter() {
        *sites.entry(addon.record.as_ref().map_or("sin reconocer".into(), |r| format!("{:?}", r.provider))).or_default() += 1;
    }
    let bare: Vec<_> = now.addons.iter().filter(|a| a.title() == a.file.trim_end_matches(".jar")).map(|a| &a.file).collect();
    let count = |check: &dyn Fn(&addons::Addon) -> bool| now.addons.iter().filter(|a| check(a)).count();
    let web = count(&|a| a.record.as_ref().is_some_and(|r| r.icon.is_some()));
    let own = count(&|a| engine.addon_picture(&id, &a.file).is_ok());
    let none = count(&|a| a.record.as_ref().is_none_or(|r| r.icon.is_none()) && engine.addon_picture(&id, &a.file).is_err());
    println!("  mods: {sites:?}. Con dibujo de su página: {web}, con el suyo dentro: {own}, sin ninguno: {none}");
    println!(
        "  con versión: {}, con fecha: {}, con descripción: {}",
        count(&|a| a.version().is_some()),
        count(&|a| a.date().is_some()),
        count(&|a| !a.summary().is_empty())
    );
    println!("  sin nombre propio: {bare:?}");

    engine.edit(&id, |r| r.lan = false)?;
    println!("  orden: {}", engine.command_line(&id)?);
    println!("  dirección: {}", now.address);

    let clock = Instant::now();
    engine.start(&id).await?;
    let mut last = String::new();
    let up = loop {
        let phase = view()?.phase;
        match &phase {
            Phase::Starting(step) if *step != last => {
                println!("  {:>4} s  {step}", clock.elapsed().as_secs());
                last = step.clone();
            }
            Phase::On => break true,
            Phase::Crashed(why) => {
                println!("se cerró a los {} s: {} · {}", clock.elapsed().as_secs(), why.title, why.help);
                break false;
            }
            _ => {}
        }
        if clock.elapsed() > Duration::from_secs(480) {
            println!("en 8 minutos no terminó de encender");
            break false;
        }
        sleep(Duration::from_millis(200)).await;
    };
    let lines = engine.lines(&id, 0);
    let count = |level| lines.iter().filter(|l| l.level == level).count();
    println!("  registro: {} líneas, {} avisos, {} errores", lines.len(), count(Level::Warn), count(Level::Error));
    if up {
        println!("ENCENDIDO en {} s", clock.elapsed().as_secs());
        let port = view()?.record.port;
        // Nada más decir que abrió, todavía corta a quien pregunta.
        let said = timeout(Duration::from_secs(20), async {
            loop {
                match knock(port).await {
                    Ok(said) => break said,
                    Err(_) => sleep(Duration::from_millis(300)).await,
                }
            }
        });
        let said = said.await.unwrap_or_default();
        println!("  contesta en {port}: versión {}, sitio para {}", said["version"]["name"], said["players"]["max"]);
        let seen = engine.lines(&id, 0).last().map_or(0, |l| l.number);
        engine.command(&id, "list")?;
        sleep(Duration::from_secs(3)).await;
        let heard = engine.lines(&id, seen).iter().any(|l| l.text.contains("players online"));
        println!("  obedece órdenes: {heard}");
        if let Some(usage) = view()?.usage {
            println!("  gasta {} MB y {:.0} % de CPU", usage.memory >> 20, usage.cpu);
        }
    }
    let clock = Instant::now();
    if view()?.phase.alive() {
        engine.stop(&id).await?;
        while view()?.phase.alive() {
            sleep(Duration::from_millis(100)).await;
        }
        println!("apagado en {:?}: {:?}", clock.elapsed(), view()?.phase);
    }
    engine.shutdown().await;
    println!("original intacto: {}", photo(&from)? == before);
    Ok(())
}
