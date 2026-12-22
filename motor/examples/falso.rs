//! Un servidor de Minecraft de mentira para las pruebas: lee
//! `server.properties`, escribe la misma consola y atiende su puerto. También
//! hace de instalador de Forge y de NeoForge.
//!
//! Quien se conecta manda su nombre en la primera línea y ya «está jugando».

use chrono::Local;
use motor::loaders::{ARGS_FILE, HOMES};
use serde_json::{Value as Json, json};
use std::io::Write;
use std::path::Path;
use std::process::exit;
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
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

/// Los nombres de la lista blanca.
fn listed() -> Vec<String> {
    let list: Vec<Json> = serde_json::from_str(&read("whitelist.json")).unwrap_or_default();
    list.iter().filter_map(|one| Some(one["name"].as_str()?.to_string())).collect()
}

fn list(names: &[String]) {
    let all: Vec<Json> =
        names.iter().map(|name| json!({ "uuid": "00000000-0000-0000-0000-000000000000", "name": name })).collect();
    std::fs::write("whitelist.json", serde_json::to_string_pretty(&all).unwrap()).unwrap();
}

#[tokio::main]
async fn main() {
    if motor::interrupt_if_asked() || launched() {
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
    info("Preparing level \"world\"");
    std::fs::create_dir_all("world/region").unwrap();
    let lock = std::fs::File::create("world/session.lock").unwrap();
    if lock.try_lock().is_err() {
        say("ERROR", "session.lock: already locked (possibly by other Minecraft instance?)");
        exit(1);
    }
    if !Path::new("world/level.dat").exists() {
        std::fs::write("world/level.dat", "mundo nuevo").unwrap();
        std::fs::write("world/region/r.0.0.mca", vec![7u8; 200_000]).unwrap();
    }
    let wait = std::env::var("FALSO_ESPERA").ok().and_then(|t| t.parse().ok()).unwrap_or(200);
    sleep(Duration::from_millis(wait)).await;
    info("Done (0.214s)! For help, type \"help\"");
    let _voice = voice().await;

    let lock = Arc::new(lock);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(play(stream));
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
        ["op", player] => info(&format!("Made {player} a server operator")),
        ["deop", player] => info(&format!("Made {player} no longer a server operator")),
        ["whitelist", "add", "Nadie"] => info("That player does not exist"),
        ["whitelist", "add", player] => {
            list(&[listed(), vec![player.into()]].concat());
            info(&format!("Added {player} to the whitelist"));
        }
        ["whitelist", "remove", player] => {
            list(&listed().into_iter().filter(|name| name != player).collect::<Vec<_>>());
            info(&format!("Removed {player} from the whitelist"));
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
    info(&format!("UUID of player {name} is 00000000-0000-0000-0000-000000000000"));
    if property("white-list") == "true" && !listed().contains(&name) {
        let who = match *FORGE {
            true => format!(
                "com.mojang.authlib.GameProfile@5c7bfdc1[id=00000000-0000-0000-0000-000000000000,name={name},properties={{}},legacy=false] (/{from})"
            ),
            false => format!("{name} (/{from})"),
        };
        info(&format!("Disconnecting {who}: You are not white-listed on this server!"));
        return info(&format!("{who} lost connection: You are not white-listed on this server!"));
    }
    info(&format!("{name} joined the game"));
    info(&format!("{name}[/{from}] logged in with entity id 7 at ([world]0.5, 64.0, 0.5)"));
    let _ = write.write_all(b"hola\n").await;
    while let Ok(Some(text)) = lines.next_line().await {
        info(&format!("<{name}> {text}"));
    }
    info(&format!("{name} lost connection: Disconnected"));
    info(&format!("{name} left the game"));
}
