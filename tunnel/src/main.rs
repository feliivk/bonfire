//! Prototipo de consola para probar la conexión entre dos PC.

use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tunnel::{Host, InviteCode, Link, Network, Port, Proto, Status, Store, join, load_or_create_key};

const HELP: &str = "\
Comparte un servidor de juegos con amigos sin abrir puertos.

  tunel compartir <juego> <puerto>... [--amigo <nombre>]...
      tunel compartir Minecraft tcp:25565 --amigo Ana
      tunel compartir Palworld udp:8211 --amigo Ana --amigo Luis

  tunel entrar <código>

Opciones:
  --datos <carpeta>      Dónde guardar tus claves (por defecto, .tunel en tu usuario)
  --solo-intermediario   No intenta conexión directa; sirve para probar el peor caso
";

struct Args {
    words: Vec<String>,
    friends: Vec<String>,
    data: PathBuf,
    network: Network,
}

fn args() -> Result<Args> {
    let home = std::env::home_dir().context("No se encontró tu carpeta de usuario")?;
    let mut out = Args { words: vec![], friends: vec![], data: home.join(".tunel"), network: Network::Internet };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--amigo" => out.friends.push(it.next().context("Falta el nombre después de --amigo")?),
            "--datos" => out.data = it.next().context("Falta la carpeta después de --datos")?.into(),
            "--solo-intermediario" => out.network = Network::RelayOnly,
            other if other.starts_with("--") => bail!("No existe la opción {other}"),
            _ => out.words.push(arg),
        }
    }
    Ok(out)
}

fn describe(link: Option<Link>) -> String {
    match link {
        None => "conectando".into(),
        Some(l) => format!("{}, {} ms", if l.direct { "directa" } else { "por intermediario" }, l.rtt.as_millis()),
    }
}

#[tokio::main]
async fn main() {
    // Con doble clic no hay argumentos: entonces se pregunta todo.
    let asking = std::env::args().len() == 1;
    let result = if asking { menu().await } else { run().await };
    let code = match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("\nError: {e:#}");
            if asking {
                let _ = ask("\nPulsa Enter para cerrar.");
            }
            1
        }
    };
    // Salida directa: una lectura de teclado a medias dejaría la ventana colgada.
    std::process::exit(code);
}

fn ask(question: &str) -> Result<String> {
    use std::io::Write;
    print!("{question} ");
    std::io::stdout().flush()?;
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line)? == 0 {
        bail!("No se recibió ninguna respuesta");
    }
    Ok(line.trim().to_string())
}

/// Repite la pregunta hasta que la respuesta sirva.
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
        _ => bail!("Escribe un número del 1 al {max}."),
    }
}

async fn menu() -> Result<()> {
    let mut args = args()?;
    println!("Juega con amigos sin abrir puertos\n");
    println!("  1  Compartir mi servidor");
    println!("  2  Entrar al servidor de un amigo\n");
    if ask_until("Escribe 1 o 2 y pulsa Enter:", |a| option(a, 2))? == 2 {
        let code = ask_until("\nPega el código que te pasaron:", |a| {
            a.parse::<InviteCode>()?;
            Ok(a.to_string())
        })?;
        return enter(&code, &args).await;
    }

    println!("\n¿Qué juego?\n  1  Minecraft Java\n  2  Palworld\n  3  Otro\n");
    let (game, port) = match ask_until("Escribe el número:", |a| option(a, 3))? {
        1 => ("Minecraft".to_string(), "tcp:25565".parse()?),
        2 => ("Palworld".to_string(), "udp:8211".parse()?),
        _ => (ask("Nombre del juego:")?, ask_until("Puerto, por ejemplo tcp:7777 o udp:8211:", |a| a.parse::<Port>())?),
    };
    let friend = ask_until("\nNombre de tu amigo:", |a| {
        if a.is_empty() {
            bail!("Escribe un nombre para saber de quién es el código.")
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
        ["compartir", game, ports @ ..] if !ports.is_empty() => {
            let ports = ports.iter().map(|p| p.parse()).collect::<Result<Vec<Port>>>()?;
            share(game, ports, &args).await
        }
        ["entrar", code @ ..] if !code.is_empty() => enter(&code.concat(), &args).await,
        _ => {
            print!("{HELP}");
            Ok(())
        }
    }
}

async fn share(game: &str, ports: Vec<Port>, args: &Args) -> Result<()> {
    let store = Store::open(&args.data.join("anfitrion.json"))?;
    let tcp: Vec<u16> = ports.iter().filter(|p| p.proto == Proto::Tcp).map(|p| p.number).collect();
    let host = Host::start(game, ports, store, args.network).await?;
    println!("Conectando...");
    if !host.online(Duration::from_secs(15)).await {
        println!("Aviso: no se pudo contactar con internet. Puede que tus amigos no te encuentren todavía.");
    }
    println!("Compartiendo {game}. Deja esta ventana abierta.\n");
    for port in tcp {
        let probe = tokio::net::TcpStream::connect(("127.0.0.1", port));
        if !matches!(tokio::time::timeout(Duration::from_millis(500), probe).await, Ok(Ok(_))) {
            println!("OJO: tu servidor de {game} no está encendido (puerto {port}).");
            println!("Enciéndelo cuando quieras; no hace falta cerrar esta ventana.\n");
        }
    }
    for name in &args.friends {
        println!("Código para {name}:\n{}\n", host.invite(name)?);
    }
    println!("Puedes escribir: invitar <nombre> · quitar <nombre> · amigos · salir\n");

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
                    ("invitar", name) if !name.is_empty() => println!("Código para {name}:\n{}\n", host.invite(name)?),
                    ("quitar", name) if !name.is_empty() => {
                        let found = host.revoke(name.trim())?;
                        println!("{}", if found { format!("{name} ya no puede entrar.") } else { format!("No hay ninguna invitación para {name}.") });
                    }
                    ("amigos", _) => for f in host.friends() {
                        let state = if f.online { describe(f.link) } else if f.joined_before { "desconectado".into() } else { "aún no usó su código".into() };
                        println!("  {}: {state}", f.name);
                    },
                    ("salir", _) => break,
                    ("", _) => {}
                    _ => println!("No entiendo eso. Prueba: invitar, quitar, amigos o salir."),
                }
            }
            _ = tick.tick() => {
                let now: Vec<String> = host.friends().into_iter().filter(|f| f.online).map(|f| f.name).collect();
                for name in now.iter().filter(|n| !online.contains(n)) {
                    println!("{name} se conectó.");
                }
                for name in online.iter().filter(|n| !now.contains(n)) {
                    println!("{name} se desconectó.");
                }
                online = now;
            }
        }
    }
    println!("Cerrando...");
    host.shutdown().await;
    Ok(())
}

async fn enter(code: &str, args: &Args) -> Result<()> {
    let code: InviteCode = code.parse()?;
    let key = load_or_create_key(&args.data.join("amigo.json"))?;
    println!("Buscando a tu amigo...");
    let mut joined = join(&code, key, args.network, None, &[], &[]).await?;
    println!("Dentro de {}. En el juego, conéctate a:\n", joined.game);
    for port in &joined.ports {
        let kind = if port.shared.proto == Proto::Tcp { "TCP" } else { "UDP" };
        println!("  127.0.0.1:{}  ({kind})", port.local);
        if port.local != port.shared.number {
            println!("  El {} ya estaba ocupado en tu PC, por eso cambia.", port.shared.number);
        }
    }
    println!("\nDeja esta ventana abierta mientras juegas. Ctrl+C para salir.\n");

    let mut tick = tokio::time::interval(Duration::from_secs(2));
    let mut shown = (None, Duration::ZERO);
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            changed = joined.status.changed() => {
                changed?;
                match joined.status.borrow_and_update().clone() {
                    Status::Online => println!("Conectado otra vez."),
                    Status::Reconnecting => println!("Se perdió la conexión. Reintentando..."),
                    Status::PortsChanged => bail!("Tu amigo cambió los puertos del servidor. Vuelve a entrar con el mismo código."),
                    Status::Ended(reason) => bail!(reason),
                }
                shown.0 = None;
            }
            _ = tick.tick() => if let Some(link) = joined.link() {
                // Solo se repite si cambia algo que se note jugando.
                let jump = link.rtt.abs_diff(shown.1) > Duration::from_millis(20);
                if shown.0 != Some(link.direct) || jump {
                    println!("Conexión {}", describe(Some(link)));
                    shown = (Some(link.direct), link.rtt);
                }
            }
        }
    }
    joined.leave().await;
    Ok(())
}
