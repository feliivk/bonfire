//! Un servidor de Minecraft de mentira para las pruebas: lee
//! `server.properties`, escribe la misma consola y atiende su puerto. También
//! hace de instalador de Forge y de NeoForge.
//!
//! Quien se conecta manda su nombre en la primera línea y ya «está jugando». Al
//! salir se guarda lo que lleva, que es nada si escribió «muero» en el chat.

use chrono::Local;
use engine::loaders::{ARGS_FILE, HOMES};
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value as Json, json};
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::process::exit;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::Notify;
use tokio::time::sleep;

/// Como Java, sigue aunque ya nadie lea su consola.
fn print(text: &str) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

/// Forge escribe cada línea de otra manera.
static FORGE: LazyLock<bool> = LazyLock::new(|| std::env::args().any(|a| a.starts_with("@libraries/net/")));

fn say(level: &str, text: &str) {
    let now = Local::now().format("%H:%M:%S");
    match *FORGE {
        true => print(&format!("[{now}] [Server thread/{level}] [minecraft/DedicatedServer]: {text}")),
        false => print(&format!("[{now} {level}]: {text}")),
    }
}

/// Lo que hace un instalador: dejar sus archivos en la carpeta donde se abre.
fn install(jar: &Path) {
    let name = jar.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut parts = name.splitn(3, '-');
    let (Some(kind), Some(version), Some(loader)) = (parts.next(), parts.next(), parts.next()) else {
        print("No es un instalador");
        exit(1);
    };
    let (_, home, prefixed) = HOMES[if kind == "forge" { 0 } else { 1 }];
    let folder = if prefixed { format!("{version}-{loader}") } else { loader.to_string() };
    let dir = Path::new(home).join(folder);
    print("Downloading libraries");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(ARGS_FILE), "-cp libraries/todo.jar\n").unwrap();
    std::fs::write(jar.file_name().unwrap().to_string_lossy().into_owned() + ".log", "").unwrap();
    print("The server installed successfully");
}

fn info(text: &str) {
    say("INFO", text);
}

/// Si lo abren como a un launcher, deja escrito junto a él qué le pidieron.
fn launched() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let asked = args.first().is_some_and(|a| a.starts_with("--launch") || a.starts_with("--import"));
    if asked {
        let note = std::env::current_exe().unwrap().with_file_name("abierto.txt");
        std::fs::write(note, args.join("|") + ".").unwrap();
    }
    asked
}

fn read(file: &str) -> String {
    std::fs::read_to_string(file).unwrap_or_default()
}

fn property(name: &str) -> String {
    let text = read("server.properties");
    text.lines().find_map(|l| l.strip_prefix(&format!("{name}="))).unwrap_or_default().to_string()
}

/// Con `voz.txt`, abre un chat de voz como el de verdad: si no puede, cierra el
/// servidor entero, y lo hace guardando todo.
async fn voice() -> Option<UdpSocket> {
    let port = read("voz.txt").trim().parse::<u16>().ok()?;
    if let Ok(socket) = UdpSocket::bind(("127.0.0.1", port)).await {
        return Some(socket);
    }
    let tail = "make sure no other application is running at that port";
    say("ERROR", &format!("[voicechat] Failed to run voice chat at UDP port {port}, {tail}"));
    say("ERROR", "[voicechat] Voice chat server error");
    print("java.net.BindException: Address already in use: bind");
    info("Stopping server");
    info("ThreadedAnvilChunkStorage: All dimensions are saved");
    exit(1)
}

/// La carpeta del mundo, donde diga el archivo, como el de verdad.
static WORLD: LazyLock<String> =
    LazyLock::new(|| Some(property("level-name")).filter(|name| !name.is_empty()).unwrap_or("world".into()));

/// Un archivo de dentro del mundo.
fn world(file: &str) -> String {
    format!("{}/{file}", *WORLD)
}

const ALLOWED: &str = "whitelist.json";
const BANNED: &str = "banned-players.json";
const OPERATORS: &str = "ops.json";
/// Las cuentas de todos los que han entrado.
const KNOWN: &str = "usercache.json";

/// Los nombres de una de esas listas.
fn listed(file: &str) -> Vec<String> {
    let list: Vec<Json> = serde_json::from_str(&read(file)).unwrap_or_default();
    list.iter().filter_map(|one| Some(one["name"].as_str()?.to_string())).collect()
}

/// Mete a alguien en una lista, o lo saca. Como en el de verdad, por su cuenta y no
/// por su nombre; y se fía de la última que vio con ese nombre, aunque sea de cuando
/// las cuentas se comprobaban de otra forma.
fn enlist(file: &str, name: &str, inside: bool) {
    let seen: Vec<Json> = serde_json::from_str(&read(KNOWN)).unwrap_or_default();
    let seen = seen.iter().find(|one| one["name"] == name).and_then(|one| one["uuid"].as_str());
    put(file, name, seen.unwrap_or(&account(name)), inside);
}

fn put(file: &str, name: &str, id: &str, inside: bool) {
    let mut all: Vec<Json> = serde_json::from_str(&read(file)).unwrap_or_default();
    all.retain(|one| one["uuid"] != id);
    all.extend(inside.then(|| json!({ "uuid": id, "name": name })));
    std::fs::write(file, serde_json::to_string_pretty(&all).unwrap()).unwrap();
}

/// Quien entra pasa a ser la última cuenta con ese nombre.
fn remember(name: &str) {
    let mut all: Vec<Json> = serde_json::from_str(&read(KNOWN)).unwrap_or_default();
    all.retain(|one| one["name"] != name);
    std::fs::write(KNOWN, serde_json::to_string_pretty(&all).unwrap()).unwrap();
    put(KNOWN, name, &account(name), true);
}

/// El número de una cuenta: uno si se comprueba con Mojang y otro si no.
fn account(name: &str) -> String {
    let sum = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |sum, b| (sum ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let kind = if property("online-mode") == "false" { 3 } else { 4 };
    format!("{:08x}-0000-{kind}000-8000-{:012x}", sum >> 32, sum & 0xffff_ffff_ffff)
}

fn is_operator(name: &str) -> bool {
    let all: Vec<Json> = serde_json::from_str(&read(OPERATORS)).unwrap_or_default();
    all.iter().any(|one| one["uuid"] == account(name))
}

/// Lo primero que hace Minecraft al apagarse es cerrar su puerto.
static DOOR: Notify = Notify::const_new();

/// El sitio de cada nombre: dos personas no caben, y la que llega echa a la otra.
#[derive(Default)]
struct Seat {
    taken: tokio::sync::Mutex<()>,
    out: Notify,
}

static SEATS: LazyLock<Mutex<HashMap<String, Arc<Seat>>>> = LazyLock::new(Default::default);

fn seat(player: &str) -> Arc<Seat> {
    SEATS.lock().unwrap().entry(player.into()).or_default().clone()
}

fn kick(player: &str) {
    let seat = seat(player);
    if seat.taken.try_lock().is_err() {
        seat.out.notify_one();
    }
}

/// Lo que guarda Minecraft de alguien: su nivel, lo que lleva y su cofre de ender.
fn things(level: i32, items: &[(&str, i32)], chest: &[(&str, i32)]) -> Vec<u8> {
    let text = |t: &str| [&(t.len() as u16).to_be_bytes()[..], t.as_bytes()].concat();
    let named = |tag: u8, name: &str, body: &[u8]| [&[tag], &text(name)[..], body].concat();
    let pile = |(id, many): &(&str, i32)| {
        let id = named(8, "id", &text(&format!("minecraft:{id}")));
        [named(3, "count", &many.to_be_bytes()), id, vec![0]].concat()
    };
    let list = |name: &str, all: &[(&str, i32)]| {
        let many = (all.len() as i32).to_be_bytes();
        named(
            9,
            name,
            &[&[if all.is_empty() { 0 } else { 10 }], &many[..], &all.iter().map(pile).collect::<Vec<_>>().concat()].concat(),
        )
    };
    let inside = [named(3, "XpLevel", &level.to_be_bytes()), list("Inventory", items), list("EnderItems", chest), vec![0]];
    let mut gz = GzEncoder::new(vec![], Compression::fast());
    gz.write_all(&named(10, "", &inside.concat())).unwrap();
    gz.finish().unwrap()
}

/// Al salir. Cada visita cuenta como una hora y cuarto.
fn keep(player: &str, dead: bool) {
    let id = account(player);
    let (file, stats) = (world(&format!("playerdata/{id}.dat")), world(&format!("stats/{id}.json")));
    ["playerdata", "stats"].iter().for_each(|dir| std::fs::create_dir_all(world(dir)).unwrap());
    if dead {
        std::fs::write(&file, things(0, &[], &[("ender_pearl", 5)])).unwrap();
    } else if !Path::new(&file).exists() {
        let items =
            [("diamond_sword", 1), ("diamond_pickaxe", 1), ("cooked_beef", 23), ("torch", 64), ("torch", 17), ("diamond", 9)];
        std::fs::write(&file, things(31, &items, &[("ender_pearl", 5), ("ancient_debris", 4)])).unwrap();
    }
    let old: Json = serde_json::from_str(&read(&stats)).unwrap_or_default();
    let ticks = old["stats"]["minecraft:custom"]["minecraft:play_time"].as_u64().unwrap_or(0) + 75 * 60 * 20;
    let new = json!({ "stats": { "minecraft:custom": { "minecraft:play_time": ticks } }, "DataVersion": 4786 });
    std::fs::write(&stats, new.to_string()).unwrap();
}

#[tokio::main]
async fn main() {
    if engine::interrupt_if_asked() || launched() {
        return;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [jar, installer, order] = &args[..]
        && (jar.as_str(), order.as_str()) == ("-jar", "--installServer")
    {
        return install(Path::new(installer));
    }
    std::fs::write("argumentos.txt", args.join("\n")).unwrap();
    if !read("eula.txt").contains("eula=true") {
        info("You need to agree to the EULA in order to run the server. Go to eula.txt for more info.");
        return;
    }
    print("Starting org.bukkit.craftbukkit.Main");
    info("Starting minecraft server version 26.3");
    if Path::new("cuelga.txt").exists() {
        // Como con algunos mods: el juego se rompe y el programa sigue abierto.
        breaks("java.io.IOException: Unable to establish loopback connection");
        info("Stopping server");
        return sleep(Duration::from_secs(60)).await;
    }
    if Path::new("falla.txt").exists() {
        fail(&read("falla.txt"));
    }
    // Siempre dentro de este PC, diga lo que diga `server-ip`: si escuchara en la
    // red, Windows preguntaría al usuario en cada prueba.
    let port = property("server-port");
    let listener = match TcpListener::bind(format!("127.0.0.1:{port}")).await {
        Ok(listener) => listener,
        Err(e) => {
            say("WARN", "**** FAILED TO BIND TO PORT!");
            say("WARN", &format!("The exception was: «{port}» {e}"));
            exit(1);
        }
    };
    info(&format!("Preparing level \"{}\"", *WORLD));
    if !Path::new(OPERATORS).exists() {
        std::fs::write(OPERATORS, "[]").unwrap();
    }
    std::fs::create_dir_all(world("region")).unwrap();
    let lock = std::fs::File::create(world("session.lock")).unwrap();
    if lock.try_lock().is_err() {
        say("ERROR", "session.lock: already locked (possibly by other Minecraft instance?)");
        exit(1);
    }
    if !Path::new(&world("level.dat")).exists() {
        std::fs::write(world("level.dat"), "mundo nuevo").unwrap();
        std::fs::write(world("region/r.0.0.mca"), vec![7u8; 200_000]).unwrap();
    }
    let wait = std::env::var("FALSO_ESPERA").ok().and_then(|t| t.parse().ok()).unwrap_or(200);
    sleep(Duration::from_millis(wait)).await;
    info("Done (0.214s)! For help, type \"help\"");
    let _voice = voice().await;

    let lock = Arc::new(lock);
    tokio::spawn(async move {
        loop {
            tokio::select! {
                Ok((stream, _)) = listener.accept() => drop(tokio::spawn(play(stream))),
                () = DOOR.notified() => return,
            }
        }
    });
    tokio::spawn(async {
        // Así se distingue un cierre ordenado de uno a la fuerza.
        tokio::signal::ctrl_c().await.unwrap();
        std::fs::write("apagado-limpio.txt", "").unwrap();
        info("Stopping server");
        exit(0);
    });
    let mut orders = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = orders.next_line().await {
        // Con `lento.txt`, tarda esos milisegundos en atender cada una.
        if let Ok(wait) = read("lento.txt").trim().parse() {
            sleep(Duration::from_millis(wait)).await;
        }
        obey(&line);
    }
    // Minecraft sigue encendido aunque se cierre quien lo abrió. Este no para
    // siempre, para no quedarse ahí si una prueba falla.
    let life = std::env::var("FALSO_VIDA").ok().and_then(|t| t.parse().ok()).unwrap_or(40);
    sleep(Duration::from_secs(life)).await;
    drop(lock);
}

/// No arranca, con las palabras que diga `falla.txt`. Si empieza por
/// «con x.jar» o «sin x.jar», solo pasa mientras ese mod esté o falte.
fn fail(text: &str) {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let there = |name: &str| Path::new("mods").join(name.trim()).exists();
    match first.split_once(' ') {
        Some(("con", name)) if !there(name) => return,
        Some(("sin", name)) if there(name) => return,
        Some(("con" | "sin", _)) => print(rest),
        _ => say("ERROR", text.trim()),
    }
    exit(1);
}

/// Se rompe con las palabras de Minecraft.
fn breaks(why: &str) {
    say("ERROR", "Encountered an unexpected exception");
    print(why);
}

fn obey(line: &str) {
    let mut log = std::fs::OpenOptions::new().create(true).append(true).open("ordenes.txt").unwrap();
    writeln!(log, "{line}").unwrap();
    let words: Vec<&str> = line.split(' ').collect();
    match words[..] {
        ["stop"] => {
            info("Stopping the server");
            if Path::new("cuelga-al-salir.txt").exists() {
                info("Stopping server");
                DOOR.notify_one();
                return info("ThreadedAnvilChunkStorage: All dimensions are saved");
            }
            exit(0);
        }
        ["crash"] => {
            breaks("java.lang.IllegalStateException: se rompió a propósito");
            exit(3);
        }
        // Minecraft muchas veces sale como si nada después de romperse.
        ["crash", "limpio"] => {
            breaks("java.lang.IllegalStateException: se rompió sin decirlo al salir");
            exit(0);
        }
        ["save-off"] => info("Automatic saving is now disabled"),
        ["save-on"] => info("Automatic saving is now enabled"),
        ["save-all", "flush"] => {
            info("Saving the game (this may take a moment!)");
            info("Saved the game");
        }
        ["gamerule", rule, value] => info(&format!("Gamerule {rule} is now set to: {value}")),
        ["op", player] => {
            enlist(OPERATORS, player, true);
            info(&format!("Made {player} a server operator"));
        }
        ["deop", player] => {
            enlist(OPERATORS, player, false);
            info(&format!("Made {player} no longer a server operator"));
        }
        // Una línea cualquiera, como las que un jugador consigue que salgan.
        ["escribe", level, ..] => say(level, &line["escribe ".len() + level.len() + 1..]),
        ["whitelist", "add", "Nadie"] => info("That player does not exist"),
        ["whitelist", "add", player] => {
            enlist(ALLOWED, player, true);
            info(&format!("Added {player} to the whitelist"));
        }
        ["whitelist", "remove", player] => {
            enlist(ALLOWED, player, false);
            info(&format!("Removed {player} from the whitelist"));
        }
        ["kick", player, ..] => {
            info(&format!("Kicked {player}: {}", words[2..].join(" ")));
            kick(player);
        }
        ["ban", player, ..] => {
            enlist(BANNED, player, true);
            info(&format!("Banned {player}: Banned by an operator."));
            kick(player);
        }
        ["pardon", player] => {
            enlist(BANNED, player, false);
            info(&format!("Unbanned {player}"));
        }
        ["difficulty", level] => info(&format!("The difficulty has been set to {level}")),
        ["say", ..] => info(&format!("[Not Secure] [Server] {}", &line[4..])),
        _ => info("Unknown or incomplete command, see below for error"),
    }
}

async fn play(stream: TcpStream) {
    let from = stream.peer_addr().unwrap();
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    let Ok(Some(name)) = lines.next_line().await else { return };
    info(&format!("UUID of player {name} is {}", account(&name)));
    if listed(BANNED).contains(&name) {
        return info(&format!("Disconnecting {name} (/{from}): You are banned from this server."));
    }
    if property("white-list") == "true" && !listed(ALLOWED).contains(&name) {
        let who = match *FORGE {
            true => format!(
                "com.mojang.authlib.GameProfile@5c7bfdc1[id=00000000-0000-0000-0000-000000000000,name={name},properties={{}},legacy=false] (/{from})"
            ),
            false => format!("{name} (/{from})"),
        };
        info(&format!("Disconnecting {who}: You are not white-listed on this server!"));
        return info(&format!("{who} lost connection: You are not white-listed on this server!"));
    }
    let seat = seat(&name);
    kick(&name);
    let _sitting = seat.taken.lock().await;
    info(&format!("{name} joined the game"));
    info(&format!("{name}[/{from}] logged in with entity id 7 at ([world]0.5, 64.0, 0.5)"));
    remember(&name);
    let _ = write.write_all(b"hola\n").await;
    let mut dead = false;
    let why = loop {
        tokio::select! {
            line = lines.next_line() => match line {
                Ok(Some(text)) => match text.strip_prefix("/op ") {
                    // Quien es operador también da el permiso desde dentro.
                    Some(other) if is_operator(&name) => {
                        enlist(OPERATORS, other, true);
                        info(&format!("[{name}: Made {other} a server operator]"));
                    }
                    _ => {
                        dead |= text == "muero";
                        info(&format!("<{name}> {text}"));
                    }
                },
                _ => break "Disconnected",
            },
            () = seat.out.notified() => break "Kicked by an operator",
        }
    };
    // Como el de verdad: dice que se fue y después guarda lo que llevaba.
    info(&format!("{name} lost connection: {why}"));
    keep(&name, dead);
    info(&format!("{name} left the game"));
}
