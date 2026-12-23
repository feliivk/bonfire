//! Console prototype to test the connection between two PCs.

use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tunnel::{Host, InviteCode, Link, Network, Port, Proto, Status, Store, join, load_or_create_key};

const HELP: &str = "\
Shares a game server with friends without opening ports.

  tunnel share <game> <port>... [--friend <name>]...
      tunnel share Minecraft tcp:25565 --friend Ana
      tunnel share Palworld udp:8211 --friend Ana --friend Luis

  tunnel join <code>

Options:
  --data <folder>   Where to keep your keys (by default, .tunnel in your user folder)
  --relay-only      Does not try a direct connection: good for testing the worst case
";

struct Args {
    words: Vec<String>,
    friends: Vec<String>,
    data: PathBuf,
    network: Network,
}

fn args() -> Result<Args> {
    let home = std::env::home_dir().context("Your user folder was not found")?;
    let mut out = Args { words: vec![], friends: vec![], data: home.join(".tunnel"), network: Network::Internet };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--friend" => out.friends.push(it.next().context("The name after --friend is missing")?),
            "--data" => out.data = it.next().context("The folder after --data is missing")?.into(),
            "--relay-only" => out.network = Network::RelayOnly,
            other if other.starts_with("--") => bail!("There is no option {other}"),
            _ => out.words.push(arg),
        }
    }
    Ok(out)
}

fn describe(link: Option<Link>) -> String {
    match link {
        None => "connecting".into(),
        Some(l) => format!("{}, {} ms", if l.direct { "direct" } else { "through a relay" }, l.rtt.as_millis()),
    }
}

#[tokio::main]
async fn main() {
    // On a double click there are no arguments: then everything is asked.
    let asking = std::env::args().len() == 1;
    let result = if asking { menu().await } else { run().await };
    let code = match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("\nError: {e:#}");
            if asking {
                let _ = ask("\nPress Enter to close.");
            }
            1
        }
    };
    // Direct exit: a half-done keyboard read would leave the window hung.
    std::process::exit(code);
}

fn ask(question: &str) -> Result<String> {
    use std::io::Write;
    print!("{question} ");
    std::io::stdout().flush()?;
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line)? == 0 {
        bail!("No answer was received");
    }
    Ok(line.trim().to_string())
}

/// Repeats the question until the answer is usable.
fn ask_until<T>(question: &str, check: impl Fn(&str) -> Result<T>) -> Result<T> {
    loop {
        match check(&ask(question)?) {
            Ok(value) => return Ok(value),
            Err(e) => println!("{e:#}\n"),
        }
    }
}

fn option(answer: &str, max: u8) -> Result<u8> {
    match answer.parse() {
        Ok(n) if (1..=max).contains(&n) => Ok(n),
        _ => bail!("Type a number from 1 to {max}."),
    }
}

async fn menu() -> Result<()> {
    let mut args = args()?;
    println!("Play with friends without opening ports\n");
    println!("  1  Share my server");
    println!("  2  Join a friend's server\n");
    if ask_until("Type 1 or 2 and press Enter:", |a| option(a, 2))? == 2 {
        let code = ask_until("\nPaste the code you were given:", |a| {
            a.parse::<InviteCode>()?;
            Ok(a.to_string())
        })?;
        return enter(&code, &args).await;
    }

    println!("\nWhich game?\n  1  Minecraft Java\n  2  Palworld\n  3  Another\n");
    let (game, port) = match ask_until("Type the number:", |a| option(a, 3))? {
        1 => ("Minecraft".to_string(), "tcp:25565".parse()?),
        2 => ("Palworld".to_string(), "udp:8211".parse()?),
        _ => (ask("Name of the game:")?, ask_until("Port, for example tcp:7777 or udp:8211:", |a| a.parse::<Port>())?),
    };
    let friend = ask_until("\nName of your friend:", |a| {
        if a.is_empty() {
            bail!("Type a name, to know whose code it is.")
        }
        Ok(a.to_string())
    })?;
    args.friends.push(friend);
    println!();
    share(&game, vec![port], &args).await
}

async fn run() -> Result<()> {
    let args = args()?;
    let words: Vec<&str> = args.words.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["share", game, ports @ ..] if !ports.is_empty() => {
            let ports = ports.iter().map(|p| p.parse()).collect::<Result<Vec<Port>>>()?;
            share(game, ports, &args).await
        }
        ["join", code @ ..] if !code.is_empty() => enter(&code.concat(), &args).await,
        _ => {
            print!("{HELP}");
            Ok(())
        }
    }
}

async fn share(game: &str, ports: Vec<Port>, args: &Args) -> Result<()> {
    let store = Store::open(&args.data.join("host.json"))?;
    let tcp: Vec<u16> = ports.iter().filter(|p| p.proto == Proto::Tcp).map(|p| p.number).collect();
    let host = Host::start(game, ports, store, args.network).await?;
    println!("Connecting...");
    if !host.online(Duration::from_secs(15)).await {
        println!("Warning: the internet could not be reached. Your friends may not find you yet.");
    }
    println!("Sharing {game}. Leave this window open.\n");
    for port in tcp {
        let probe = tokio::net::TcpStream::connect(("127.0.0.1", port));
        if !matches!(tokio::time::timeout(Duration::from_millis(500), probe).await, Ok(Ok(_))) {
            println!("CAREFUL: your {game} server is not on (port {port}).");
            println!("Turn it on whenever you want; this window does not have to be closed.\n");
        }
    }
    for name in &args.friends {
        println!("Code for {name}:\n{}\n", host.invite(name)?);
    }
    println!("You can type: invite <name> · remove <name> · friends · exit\n");

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut stdin_open = true;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut online: Vec<String> = vec![];
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            line = lines.next_line(), if stdin_open => {
                let Some(line) = line? else {
                    stdin_open = false;
                    continue;
                };
                match line.trim().split_once(' ').unwrap_or((line.trim(), "")) {
                    ("invite", name) if !name.is_empty() => println!("Code for {name}:\n{}\n", host.invite(name)?),
                    ("remove", name) if !name.is_empty() => {
                        let found = host.revoke(name.trim())?;
                        println!("{}", if found { format!("{name} can no longer join.") } else { format!("There is no invitation for {name}.") });
                    }
                    ("friends", _) => for f in host.friends() {
                        let state = if f.online { describe(f.link) } else if f.joined_before { "offline".into() } else { "has not used their code yet".into() };
                        println!("  {}: {state}", f.name);
                    },
                    ("exit", _) => break,
                    ("", _) => {}
                    _ => println!("I do not understand that. Try: invite, remove, friends or exit."),
                }
            }
            _ = tick.tick() => {
                let now: Vec<String> = host.friends().into_iter().filter(|f| f.online).map(|f| f.name).collect();
                for name in now.iter().filter(|n| !online.contains(n)) {
                    println!("{name} connected.");
                }
                for name in online.iter().filter(|n| !now.contains(n)) {
                    println!("{name} disconnected.");
                }
                online = now;
            }
        }
    }
    println!("Closing...");
    host.shutdown().await;
    Ok(())
}

async fn enter(code: &str, args: &Args) -> Result<()> {
    let code: InviteCode = code.parse()?;
    let key = load_or_create_key(&args.data.join("friend.json"))?;
    println!("Looking for your friend...");
    let mut joined = join(&code, key, args.network, None, &[], &[]).await?;
    println!("You are in {}. In the game, connect to:\n", joined.game);
    for port in &joined.ports {
        let kind = if port.shared.proto == Proto::Tcp { "TCP" } else { "UDP" };
        println!("  127.0.0.1:{}  ({kind})", port.local);
        if port.local != port.shared.number {
            println!("  {} was already taken on your PC, that is why it changes.", port.shared.number);
        }
    }
    println!("\nLeave this window open while you play. Ctrl+C to exit.\n");

    let mut tick = tokio::time::interval(Duration::from_secs(2));
    let mut shown = (None, Duration::ZERO);
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            changed = joined.status.changed() => {
                changed?;
                match joined.status.borrow_and_update().clone() {
                    Status::Online => println!("Connected again."),
                    Status::Reconnecting => println!("The connection was lost. Trying again..."),
                    Status::PortsChanged => bail!("Your friend changed the ports of the server. Join again with the same code."),
                    Status::Ended(reason) => bail!(reason),
                }
                shown.0 = None;
            }
            _ = tick.tick() => if let Some(link) = joined.link() {
                // It only repeats if something noticeable while playing changes.
                let jump = link.rtt.abs_diff(shown.1) > Duration::from_millis(20);
                if shown.0 != Some(link.direct) || jump {
                    println!("Connection {}", describe(Some(link)));
                    shown = (Some(link.direct), link.rtt);
                }
            }
        }
    }
    joined.leave().await;
    Ok(())
}
