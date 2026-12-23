//! La ventana de verdad contra sitios de descarga y un Minecraft de mentira,
//! para probarla sin internet y sin tocar los servidores del usuario. La
//! manejan los guiones de `rehearsals/`; el primer argumento es su carpeta.
//!
//! Variables:
//! - `ENSAYO_NAVEGADOR`: argumentos de más para el navegador, como el puerto
//!   por el que se maneja.
//! - `ENSAYO_AMIGO=puerto`: abre también el bonfire de un amigo que nos invitó.
//! - `ENSAYO_RED=internet`: usa la red de verdad en vez de quedarse en este PC.
//! - `ENSAYO_LENTO=ms`: lo que tarda cada trozo de una descarga.
//! - `ENSAYO_PUERTOS=n`: los servidores usan los puertos que siguen a ese, para
//!   que dos ensayos a la vez no se peleen por el mismo.
//! - `ENSAYO_PC=1`: deja en `pc` un servidor como los que se montan a mano y la
//!   instancia de otro launcher.
//!
//! Archivos de la carpeta, que se pueden cambiar sobre la marcha:
//! - `amigo.txt`: una orden para el amigo.
//! - `codigo.txt`: el código del amigo, cuando se usa la red de verdad.
//! - `elegir.txt`: la ruta que se «elige» la próxima vez que se pida una.
//! - `rotos`: mientras exista, las descargas llegan dañadas.
//! - `caidos`: mientras exista, los sitios contestan con un error.
//! - `bluemap`: ese plugin ya salió para la 26.4, y el modpack sacó otra versión.
//! - `navegador.txt`: la última página o carpeta que se abriría.
//! - `menu.txt`: lo que ofrecería el último menú del botón derecho.
//! - `pc`: donde se buscan servidores e instancias que ya se tuvieran. También
//!   está ahí el launcher de mentira, que apunta en `abierto.txt` qué le piden.
//! - `bajar.txt`: lo que el navegador «baja» a `Descargas`: un modpack, un mapa
//!   o un mod.
//! - `Descargas`: la carpeta que se mira.
//! - `Inicio`: lo que Windows abriría al encender el PC.
//! - `Escritorio`: donde quedan los accesos directos.
//! - `ventana.txt`: lo que le hace Windows a la ventana: `cerrar`, `minimizar`,
//!   `restaurar`, `donde`, que contesta dónde está, igual que al minimizarla,
//!   `apagar-pc`, `alt`, que es soltar esa tecla, o `menu N`, esa opción del icono
//!   junto al reloj. Un clic en él no se puede imitar: no hace caso si está detrás
//!   de la flecha.

#[path = "../../engine/tests/origin/mod.rs"]
mod origin;

use engine::addons::Installed;
use engine::art::Flame;
use engine::land::Land;
use engine::programs::Program;
use engine::sources::Endpoints;
use engine::{Config, Engine, Nearby, NewServer, NewWay, Phase, Places};
use origin::Origin;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::sleep;

static ENDPOINTS: OnceLock<Endpoints> = OnceLock::new();

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

fn dir() -> PathBuf {
    PathBuf::from(std::env::args().nth(1).expect("falta la carpeta"))
}

fn config(dir: &Path) -> Config {
    Config {
        dir: dir.to_path_buf(),
        endpoints: ENDPOINTS.get().unwrap().clone(),
        network: match std::env::var("ENSAYO_RED").as_deref() {
            Ok("internet") => tunnel::Network::Internet,
            _ => tunnel::Network::Local,
        },
        helper: origin::fake_server(),
        system_java: false,
        places: places(),
    }
}

fn places() -> Places {
    let here = dir().join("pc");
    Places {
        servers: vec![here.clone()],
        launchers: vec![here.join("instances")],
        saves: Some(here.join("saves")),
        downloads: Some(dir().join("Descargas")),
        desktop: Some(dir().join("Escritorio")),
        startup: Some(dir().join("Inicio")),
        programs: Some(programs),
        // Un ensayo no sale en el Minecraft de quien esté jugando.
        nearby: Nearby::Nobody,
        bin: false,
    }
}

fn programs() -> Vec<Program> {
    if number("ENSAYO_PC").is_none() {
        return vec![];
    }
    let one = |name: &str, file: &str| Program { name: name.into(), path: Some(dir().join("pc").join(file)), app: None };
    vec![one("Modrinth App", "modrinth.exe"), one("Prism Launcher", "prismlauncher.exe")]
}

/// Lo que el navegador del usuario bajaría de una página.
fn arrive(name: &str) {
    let body = match name {
        "server-pack.zip" => origin::pc::server_pack("1.0"),
        "Cursed Walking v3.4 Server Pack.zip" => origin::pc::server_pack("2.0"),
        "modpack.zip" => origin::pc::client_pack(),
        "La torre v2.zip" => origin::pc::map("La torre"),
        mod_ => {
            let (slug, version) = mod_.trim_end_matches(".jar").rsplit_once('-').unwrap();
            origin::addon(slug, version)
        }
    };
    // Como los de verdad: primero a medias y con otro nombre.
    let (half, whole) = (dir().join("Descargas").join(format!("{name}.crdownload")), dir().join("Descargas").join(name));
    std::fs::create_dir_all(half.parent().unwrap()).unwrap();
    std::fs::write(&half, body).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    std::fs::rename(half, whole).unwrap();
}

/// Le manda a este mismo programa los mensajes que le mandaría Windows. En
/// `ventana-dijo.txt` queda la respuesta.
#[cfg(windows)]
fn windows_does(what: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let wide = |t: &str| t.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let own = |class: &str| {
        let (class, mut hwnd) = (wide(class), std::ptr::null_mut());
        loop {
            // SAFETY: el nombre termina en cero y sigue vivo durante la llamada.
            hwnd = unsafe { FindWindowExW(std::ptr::null_mut(), hwnd, class.as_ptr(), std::ptr::null()) };
            let mut pid = 0;
            // SAFETY: solo escribe el número en `pid`.
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
            if hwnd.is_null() || pid == std::process::id() {
                return hwnd;
            }
        }
    };
    let (window, icon) = (own("BonfireVentana"), own("tray_icon_app"));
    // SAFETY: son mensajes sin punteros para ventanas de este programa.
    let said = unsafe {
        match what.split_once(' ') {
            Some(("menu", n)) => SendMessageW(icon, WM_COMMAND, n.parse().unwrap(), 0),
            _ if what == "cerrar" => PostMessageW(window, WM_CLOSE, 0, 0) as isize,
            _ if what == "minimizar" || what == "donde" => {
                if what == "minimizar" {
                    SendMessageW(window, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
                    // Junto al reloj la lleva la página, que tarda un poco más.
                    std::thread::sleep(Duration::from_millis(600));
                }
                let place = if IsIconic(window) != 0 {
                    "barra"
                } else if IsWindowVisible(window) == 0 {
                    "reloj"
                } else {
                    "sigue"
                };
                std::fs::write(dir().join("ventana-dijo.txt"), place).unwrap();
                return;
            }
            _ if what == "restaurar" => ShowWindow(window, SW_SHOWNOACTIVATE) as isize,
            _ if what == "apagar-pc" => SendMessageW(window, WM_QUERYENDSESSION, 0, 0),
            // Lo que manda el navegador, que se queda esperando la respuesta.
            _ if what == "alt" => {
                let answered = SendMessageTimeoutW(window, WM_SYSCOMMAND, SC_KEYMENU as usize, 0, SMTO_NORMAL, 2000, &mut 0);
                isize::from(answered != 0)
            }
            _ => panic!("orden desconocida: {what}"),
        }
    };
    std::fs::write(dir().join("ventana-dijo.txt"), said.to_string()).unwrap();
}

/// Los ensayos solo corren en Windows, pero esto tiene que compilar en todas partes.
#[cfg(not(windows))]
fn windows_does(_: &str) {}

/// Lo que eligió el guion en lugar de la ventana de Windows.
fn picked() -> Option<PathBuf> {
    let file = dir().join("elegir.txt");
    let path = std::fs::read_to_string(&file).ok()?;
    let _ = std::fs::remove_file(file);
    Some(path.trim().into())
}

fn main() {
    bonfire::trust_only_windows();
    if engine::interrupt_if_asked() {
        return;
    }
    // Los sitios viven en su propio hilo: `run` prepara el suyo y no vuelve.
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let slow = Duration::from_millis(number("ENSAYO_LENTO").unwrap_or(0));
            let origin = Origin::start(0, slow).await;
            // Como la de verdad, que solo mira si hay novedades en su carpeta.
            // La clave es la de las pruebas, que conoce cualquiera: ver `actualizar-app.mjs`.
            let keys = vec!["ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c".into()];
            tell.send(Endpoints { news: None, keys, ..origin.endpoints() }).unwrap();
            loop {
                origin.corrupt.store(dir().join("rotos").exists(), Ordering::Relaxed);
                origin.late.store(dir().join("bluemap").exists(), Ordering::Relaxed);
                origin.down.store(dir().join("caidos").exists(), Ordering::Relaxed);
                if let Ok(name) = std::fs::read_to_string(dir().join("bajar.txt")) {
                    let _ = std::fs::remove_file(dir().join("bajar.txt"));
                    std::thread::spawn(move || arrive(name.trim()));
                }
                if let Ok(what) = std::fs::read_to_string(dir().join("ventana.txt")) {
                    let _ = std::fs::remove_file(dir().join("ventana.txt"));
                    windows_does(what.trim());
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
    });
    let _ = ENDPOINTS.set(told.recv().unwrap());
    for folder in ["Inicio", "Escritorio"] {
        std::fs::create_dir_all(dir().join(folder)).unwrap();
    }
    if number("ENSAYO_PC").is_some() {
        let files = origin::handmade(&dir().join("pc/Servidores"));
        // Que solo escuche en este PC: si no, Windows pide permiso.
        let properties = std::fs::read_to_string(files.join("server.properties")).unwrap();
        std::fs::write(files.join("server.properties"), properties + "server-ip=127.0.0.1\n").unwrap();
        origin::pc::prism(&dir().join("pc"));
        for program in programs() {
            std::fs::copy(origin::fake_server(), program.path.unwrap()).unwrap();
        }
    }
    bonfire::run(
        config(&dir().join("bonfire")),
        Some(bonfire::Rehearsal {
            browser_args: std::env::var("ENSAYO_NAVEGADOR").unwrap_or_default(),
            started: |me| {
                if let Some(first) = number("ENSAYO_PUERTOS") {
                    tokio::spawn(own_ports(me.clone(), first as u16));
                }
                if number("ENSAYO_AMIGO").is_some() {
                    tokio::spawn(friend(me));
                }
            },
            picks: picked,
            opens: |what| std::fs::write(dir().join("navegador.txt"), what).unwrap(),
            menus: |what| std::fs::write(dir().join("menu.txt"), what).unwrap(),
            again: vec![std::env::args().nth(1).unwrap()],
        }),
    )
}

/// Cambia el puerto de cada servidor nada más crearse.
async fn own_ports(me: Engine, first: u16) {
    loop {
        for (at, server) in me.snapshot().servers.iter().enumerate() {
            if server.record.port < first {
                let _ = me.edit(&server.id, |r| r.port = first + at as u16);
            }
        }
        sleep(Duration::from_millis(20)).await;
    }
}

async fn friend(me: Engine) {
    let host = Engine::open(config(&dir().join("amigo"))).await.unwrap();
    let new = NewServer {
        name: "La isla de Marta".into(),
        flame: Flame::Lavanda,
        land: Land::Cerezos,
        group: String::new(),
        game: "minecraft".into(),
        memory: 1024,
        terms: true,
        way: NewWay::Scratch { kind: "paper".into(), version: "26.3".into(), settings: Default::default(), world: None },
    };
    let id = host.create(new).unwrap();
    // Que no se pelee por el puerto con los demás ensayos.
    host.edit(&id, |r| r.port = number("ENSAYO_AMIGO").unwrap() as u16).unwrap();
    while host.snapshot().servers[0].phase != Phase::Off {
        sleep(Duration::from_millis(50)).await;
    }
    let code = host.invite(&id, "Yo").await.unwrap();
    // En un solo PC, nuestro túnel ocuparía el puerto de su servidor apagado.
    let taken = std::net::TcpListener::bind(("127.0.0.1", number("ENSAYO_AMIGO").unwrap() as u16)).unwrap();
    if std::env::var("ENSAYO_RED").is_ok() {
        std::fs::write(dir().join("codigo.txt"), &code).unwrap();
    } else {
        me.join_at(&code, host.host_addr(&id)).unwrap();
    }
    while me.snapshot().guests.first().is_none_or(|g| g.news.is_none()) {
        sleep(Duration::from_millis(50)).await;
    }
    drop(taken);
    let orders = dir().join("amigo.txt");
    loop {
        sleep(Duration::from_millis(100)).await;
        let Ok(order) = std::fs::read_to_string(&orders) else { continue };
        let _ = std::fs::remove_file(&orders);
        match order.trim() {
            "encender" => host.start(&id).await.unwrap(),
            "apagar" => host.stop(&id).await.unwrap(),
            "permitir" => host.allow(&id, Some("Yo"), |a| a.can_start = true).unwrap(),
            "quitar" => host.revoke(&id, "Yo").await.unwrap(),
            "mods" => many(&host, &id).await.unwrap(),
            "voz" => side_mods(&host.server_folder(&id).unwrap(), number("ENSAYO_AMIGO").unwrap()),
            "cerrar" => host.shutdown().await,
            other => eprintln!("orden desconocida: {other}"),
        }
    }
}

/// Lo que dejan escrito el mod de voz y el del mapa sobre sus puertos.
fn side_mods(files: &Path, port: u64) {
    origin::side_mods(files);
    for (file, body) in [
        ("plugins/voicechat/voicechat-server.properties", format!("port={}\n", port + 2)),
        ("plugins/BlueMap/webserver.conf", format!("port: {}\n", port + 3)),
    ] {
        std::fs::create_dir_all(files.join(file).parent().unwrap()).unwrap();
        std::fs::write(files.join(file), body).unwrap();
    }
}

/// Tantos mods como trae un modpack. Solo uno está en Modrinth.
async fn many(host: &Engine, id: &str) -> anyhow::Result<()> {
    let files = host.server_folder(id)?.join("mods");
    std::fs::create_dir_all(&files)?;
    let one = |i| Installed {
        title: format!("Mod de prueba con un nombre normal {i}"),
        file: format!("{i}.jar"),
        upload: if i == 1 { "create-1.0".into() } else { String::new() },
        friends: true,
        ..Default::default()
    };
    let all: Vec<Installed> = (1..=105).map(one).collect();
    all.iter().try_for_each(|a| std::fs::write(files.join(&a.file), ""))?;
    host.edit(id, |r| {
        r.kind = "fabric".into();
        r.build.iter_mut().for_each(|b| b.label = "0.20.1".into());
        r.addons = all;
    })?;
    // Al añadir uno más se vuelve a mirar la carpeta, y se entera el amigo.
    let extra = dir().join("propio.jar");
    std::fs::write(&extra, origin::packed(&[("fabric.mod.json", br#"{"id":"propio","version":"1","name":"Hecho en casa"}"#)]))?;
    host.add_addon_file(id, &extra).await
}
