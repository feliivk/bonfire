//! A fake Minecraft server for tests: it reads `server.properties`, writes the same console and
//! serves its port. It also acts as the Forge and NeoForge installer.
//!
//! Whoever connects sends their name on the first line and is then "playing". On leaving, what they
//! are carrying is saved, which is nothing if they typed "muero" in the chat.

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
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio::time::sleep;

/// Like Java, it keeps going even if nobody reads its console any more.
fn print(text: &str) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

/// Forge writes each line another way.
static FORGE: LazyLock<bool> = LazyLock::new(|| std::env::args().any(|a| a.starts_with("@libraries/net/")));

fn say(level: &str, text: &str) {
    let now = Local::now().format("%H:%M:%S");
    match *FORGE {
        true => print(&format!("[{now}] [Server thread/{level}] [minecraft/DedicatedServer]: {text}")),
        false => print(&format!("[{now} {level}]: {text}")),
    }
}

/// What an installer does: leave its files in the folder where it is opened.
fn install(jar: &Path) {
    let name = jar.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut parts = name.splitn(3, '-');
    let (Some(kind), Some(version), Some(loader)) = (parts.next(), parts.next(), parts.next()) else {
        print("It is not an installer");
        exit(1);
    };
    let (_, home, prefixed) = HOMES[if kind == "forge" { 0 } else { 1 }];
    let folder = if prefixed { format!("{version}-{loader}") } else { loader.to_string() };
    let dir = Path::new(home).join(folder);
    print("Downloading libraries");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(ARGS_FILE), "-cp libraries/all.jar\n").unwrap();
    std::fs::write(jar.file_name().unwrap().to_string_lossy().into_owned() + ".log", "").unwrap();
    print("The server installed successfully");
}

fn info(text: &str) {
    say("INFO", text);
}

/// What an order answers. Since 26.3 Minecraft puts who is talking in front; Forge is here an older
/// one, so both ways are tried.
fn answer(text: &str) {
    info(&if *FORGE { text.to_string() } else { format!("System chat: {text}") });
}

/// If it is opened like a launcher, it leaves written next to it what it was asked.
fn launched() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let asked = args.first().is_some_and(|a| a.starts_with("--launch") || a.starts_with("--import"));
    if asked {
        let note = std::env::current_exe().unwrap().with_file_name("opened.txt");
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

/// With `voz.txt`, it opens a voice chat like the real one: if it cannot, it shuts the whole server
/// down, and does so saving everything.
async fn voice() -> Option<UdpSocket> {
    let port = read("voice.txt").trim().parse::<u16>().ok()?;
    if let Ok(socket) = UdpSocket::bind(("127.0.0.1", port)).await {
        return Some(socket);
    }
    let tail = "make sure no other application is running at that port";
    say("ERROR", &format!("[voicechat] Failed to run voice chat at UDP port {port}, {tail}"));
    say("ERROR", "[voicechat] Voice chat server error");
    print("java.net.BindException: Address already in use: bind");
    close().await;
    exit(1)
}

/// Locks the world like Java does: on Linux, with a lock that Rust's own does not see.
fn only_one(lock: &std::fs::File) -> bool {
    #[cfg(target_os = "linux")]
    return rustix::fs::fcntl_lock(lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_ok();
    #[cfg(not(target_os = "linux"))]
    lock.try_lock().is_ok()
}

/// With `map.txt`, it opens a map like BlueMap: the first time it writes down that number, and if
/// something else is there it goes on without it. It answers with its server's name and what it was
/// told.
async fn map() {
    const FILE: &str = "plugins/BlueMap/webserver.conf";
    let Ok(port) = read("map.txt").trim().parse::<u16>() else { return };
    if !Path::new(FILE).exists() {
        std::fs::create_dir_all("plugins/BlueMap").unwrap();
        std::fs::write(FILE, format!("enabled: true\n  port: {port}\n")).unwrap();
    }
    let Ok(listener) = TcpListener::bind(("127.0.0.1", port)).await else {
        return say("WARN", "[BlueMap] The webserver could not start: the port is already in use");
    };
    let here = std::env::current_dir().unwrap();
    let server = here.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned();
    tokio::spawn(async move {
        while let Ok((mut visit, _)) = listener.accept().await {
            let mut told = [0; 100];
            let many = visit.read(&mut told).await.unwrap_or(0);
            let _ = visit.write_all(&[server.as_bytes(), b": ", &told[..many]].concat()).await;
        }
    });
}

/// The world folder, wherever the file says, like the real one.
static WORLD: LazyLock<String> =
    LazyLock::new(|| Some(property("level-name")).filter(|name| !name.is_empty()).unwrap_or("world".into()));

/// A file inside the world.
fn world(file: &str) -> String {
    format!("{}/{file}", *WORLD)
}

const ALLOWED: &str = "whitelist.json";
const BANNED: &str = "banned-players.json";
const OPERATORS: &str = "ops.json";
/// The accounts of everyone who has joined.
const KNOWN: &str = "usercache.json";

/// The names on one of those lists.
fn listed(file: &str) -> Vec<String> {
    let list: Vec<Json> = serde_json::from_str(&read(file)).unwrap_or_default();
    list.iter().filter_map(|one| Some(one["name"].as_str()?.to_string())).collect()
}

/// Puts someone on a list, or takes them off. As in the real one, by account and not by name; and
/// it trusts the last one it saw with that name, even if it is from when accounts were checked
/// another way.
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

/// Whoever joins becomes the latest account with that name.
fn remember(name: &str) {
    let mut all: Vec<Json> = serde_json::from_str(&read(KNOWN)).unwrap_or_default();
    all.retain(|one| one["name"] != name);
    std::fs::write(KNOWN, serde_json::to_string_pretty(&all).unwrap()).unwrap();
    put(KNOWN, name, &account(name), true);
}

/// An account's number: one if it is checked with Mojang and another if not.
fn account(name: &str) -> String {
    let sum = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |sum, b| (sum ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let kind = if property("online-mode") == "false" { 3 } else { 4 };
    format!("{:08x}-0000-{kind}000-8000-{:012x}", sum >> 32, sum & 0xffff_ffff_ffff)
}

fn is_operator(name: &str) -> bool {
    let all: Vec<Json> = serde_json::from_str(&read(OPERATORS)).unwrap_or_default();
    all.iter().any(|one| one["uuid"] == account(name))
}

/// Whoever attends those who arrive.
static DOOR: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

/// Turns off like the real one: first it closes its port, and only then does it save. Since 26.3 it
/// does not say when it has finished; the Forge here, which is an older one, does. With
/// `wait-closing.txt`, it does not go on until it is removed.
async fn close() {
    info("Stopping server");
    // Not to be left there if a test fails.
    for _ in 0..4000 {
        if !Path::new("wait-closing.txt").exists() {
            break;
        }
        sleep(Duration::from_millis(5)).await;
    }
    let door = DOOR.lock().unwrap().take();
    if let Some(door) = door {
        door.abort();
        let _ = door.await;
    }
    info("Saving players");
    info("Saving worlds");
    info(&format!("Saving chunks for level 'ServerLevel[{}]'/minecraft:overworld", *WORLD));
    if *FORGE {
        info("ThreadedAnvilChunkStorage: All dimensions are saved");
    }
}

/// Each name's place: two people do not fit, and the one arriving kicks out the other.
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

/// What Minecraft saves about someone: their level, what they carry and their ender chest.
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

/// On leaving. Each visit counts as an hour and a quarter.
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
    std::fs::write("arguments.txt", args.join("\n")).unwrap();
    if !read("eula.txt").contains("eula=true") {
        info("You need to agree to the EULA in order to run the server. Go to eula.txt for more info.");
        return;
    }
    print("Starting org.bukkit.craftbukkit.Main");
    info("Starting minecraft server version 26.3");
    if Path::new("hangs.txt").exists() {
        // As with some mods: the game breaks and the program stays open.
        breaks("java.io.IOException: Unable to establish loopback connection");
        info("Stopping server");
        return sleep(Duration::from_secs(60)).await;
    }
    if Path::new("fail.txt").exists() {
        fail(&read("fail.txt"));
    }
    // Always inside this PC, whatever `server-ip` says: if it listened on the network, Windows
    // would ask the user on every test.
    let port = property("server-port");
    let listener = match TcpListener::bind(format!("127.0.0.1:{port}")).await {
        Ok(listener) => listener,
        Err(e) => {
            say("WARN", "**** FAILED TO BIND TO PORT!");
            say("WARN", &format!("The exception was: “{port}” {e}"));
            exit(1);
        }
    };
    info(&format!("Preparing level \"{}\"", *WORLD));
    if !Path::new(OPERATORS).exists() {
        std::fs::write(OPERATORS, "[]").unwrap();
    }
    std::fs::create_dir_all(world("region")).unwrap();
    let lock = std::fs::File::create(world("session.lock")).unwrap();
    if !only_one(&lock) {
        say("ERROR", "session.lock: already locked (possibly by other Minecraft instance?)");
        exit(1);
    }
    if !Path::new(&world("level.dat")).exists() {
        std::fs::write(world("level.dat"), "new world").unwrap();
        std::fs::write(world("region/r.0.0.mca"), vec![7u8; 200_000]).unwrap();
    }
    let wait = std::env::var("FAKE_WAIT").ok().and_then(|t| t.parse().ok()).unwrap_or(200);
    sleep(Duration::from_millis(wait)).await;
    // Minecraft stays on even if whoever opened it closes. This one does not stay forever, so as
    // not to be left there if a test fails.
    let life = std::env::var("FAKE_LIFE").ok().and_then(|t| t.parse().ok()).unwrap_or(40);
    let life = Duration::from_secs(life);
    // With `wait.txt`, it does not finish starting until it is removed.
    let removed = async {
        while Path::new("wait.txt").exists() {
            sleep(Duration::from_millis(5)).await;
        }
    };
    if tokio::time::timeout(life, removed).await.is_err() {
        return;
    }
    map().await;
    // It listens from its first turn on. Any later than this, whoever was waiting for it to be on
    // could turn it off before it listened, and it would end by force.
    let mut interrupted = Box::pin(tokio::signal::ctrl_c());
    tokio::select! {
        biased;
        _ = &mut interrupted => {}
        () = std::future::ready(()) => {}
    }
    info("Done (0.214s)! For help, type \"help\"");
    *DOOR.lock().unwrap() = Some(tokio::spawn(async move {
        loop {
            if let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(play(stream));
            }
        }
    }));
    let _voice = voice().await;
    tokio::spawn(async {
        // This is how an orderly shutdown is told apart from a forced one.
        interrupted.await.unwrap();
        std::fs::write("clean-exit.txt", "").unwrap();
        info("Stopping server");
        exit(0);
    });
    let mut orders = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = orders.next_line().await {
        // With `lento.txt`, it takes that many milliseconds to serve each one.
        if let Ok(wait) = read("slow.txt").trim().parse() {
            sleep(Duration::from_millis(wait)).await;
        }
        obey(&line).await;
    }
    sleep(life).await;
    drop(lock);
}

/// It does not start, with the words `fail.txt` says. If it begins with "with x.jar" or "without
/// x.jar", it only happens while that mod is there or missing.
fn fail(text: &str) {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let there = |name: &str| Path::new("mods").join(name.trim()).exists();
    match first.split_once(' ') {
        Some(("with", name)) if !there(name) => return,
        Some(("without", name)) if there(name) => return,
        Some(("with" | "without", _)) => print(rest),
        _ => say("ERROR", text.trim()),
    }
    exit(1);
}

/// It breaks with Minecraft's words.
fn breaks(why: &str) {
    say("ERROR", "Encountered an unexpected exception");
    print(why);
}

async fn obey(line: &str) {
    let mut log = std::fs::OpenOptions::new().create(true).append(true).open("orders.txt").unwrap();
    writeln!(log, "{line}").unwrap();
    let words: Vec<&str> = line.split(' ').collect();
    match words[..] {
        ["stop"] => {
            answer("Stopping the server");
            close().await;
            // As with some mods: the game has ended and the program stays open.
            if !Path::new("hangs-on-exit.txt").exists() {
                exit(0);
            }
        }
        ["crash"] => {
            breaks("java.lang.IllegalStateException: broken on purpose");
            exit(3);
        }
        // Minecraft often exits as if nothing had happened after breaking.
        ["crash", "clean"] => {
            breaks("java.lang.IllegalStateException: broken without saying so on exit");
            exit(0);
        }
        ["save-off"] => answer("Automatic saving is now disabled"),
        ["save-on"] => answer("Automatic saving is now enabled"),
        ["save-all", "flush"] => {
            answer("Saving the game (this may take a moment!)");
            if Path::new("dies-saving.txt").exists() {
                breaks("java.lang.IllegalStateException: broken while saving");
                exit(3);
            }
            // Someone types "stop" in the game right then, and it takes a while to end.
            if Path::new("closes-saving.txt").exists() {
                close().await;
            }
            answer("Saved the game");
        }
        ["gamerule", rule, value] => answer(&format!("Gamerule {rule} is now set to: {value}")),
        ["op", player] => {
            enlist(OPERATORS, player, true);
            answer(&format!("Made {player} a server operator"));
        }
        ["deop", player] => {
            enlist(OPERATORS, player, false);
            answer(&format!("Made {player} no longer a server operator"));
        }
        // Any old line, like the ones a player manages to make appear.
        ["write", level, ..] => say(level, &line["write ".len() + level.len() + 1..]),
        ["whitelist", "add", "Nobody"] => answer("That player does not exist"),
        ["whitelist", "add", player] => {
            enlist(ALLOWED, player, true);
            answer(&format!("Added {player} to the whitelist"));
        }
        ["whitelist", "remove", player] => {
            enlist(ALLOWED, player, false);
            answer(&format!("Removed {player} from the whitelist"));
        }
        ["kick", player, ..] => {
            answer(&format!("Kicked {player}: {}", words[2..].join(" ")));
            kick(player);
        }
        ["ban", player, ..] => {
            enlist(BANNED, player, true);
            answer(&format!("Banned {player}: Banned by an operator."));
            kick(player);
        }
        ["pardon", player] => {
            enlist(BANNED, player, false);
            answer(&format!("Unbanned {player}"));
        }
        ["difficulty", level] => answer(&format!("The difficulty has been set to {level}")),
        ["say", ..] => info(&format!("[Not Secure] [Server] {}", &line[4..])),
        _ => answer("Unknown or incomplete command, see below for error"),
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
    let _ = write.write_all(b"hello\n").await;
    let mut dead = false;
    let why = loop {
        tokio::select! {
            line = lines.next_line() => match line {
                Ok(Some(text)) => match text.strip_prefix("/op ") {
                    // Whoever is an operator also gives the permission from inside.
                    Some(other) if is_operator(&name) => {
                        enlist(OPERATORS, other, true);
                        info(&format!("[{name}: Made {other} a server operator]"));
                    }
                    _ => {
                        dead |= text == "die";
                        info(&format!("<{name}> {text}"));
                    }
                },
                _ => break "Disconnected",
            },
            () = seat.out.notified() => break "Kicked by an operator",
        }
    };
    // Like the real one: it says they left and then saves what they were carrying.
    info(&format!("{name} lost connection: {why}"));
    keep(&name, dead);
    info(&format!("{name} left the game"));
}
