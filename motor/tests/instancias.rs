//! Los servidores como instancias: traerlos, montarlos con un modpack,
//! copiarlos, exportarlos y ponerles mods de varios sitios.

mod comun;

use comun::origen::{self, FORGE, KEY, Origin, addon, put};
use comun::*;
use motor::art::{self, Flame, Icon};
use motor::profile::{Input, Value};
use motor::providers::{Project, Provider};
use motor::text::Block;
use motor::*;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// Todos los archivos con su contenido, para comprobar que nadie los tocó.
fn photo(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut left = vec![root.to_path_buf()];
    while let Some(dir) = left.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            if entry.path().is_dir() {
                left.push(entry.path());
            } else {
                let name = entry.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                out.insert(name, std::fs::read(entry.path()).unwrap());
            }
        }
    }
    out
}

fn names(view: &ServerView) -> Vec<(String, bool)> {
    view.addons.iter().map(|a| (a.title().to_string(), a.enabled)).collect()
}

fn named(list: &[(&str, bool)]) -> Vec<(String, bool)> {
    list.iter().map(|(name, on)| (name.to_string(), *on)).collect()
}

async fn on(engine: &Engine, id: &str) -> ServerView {
    engine.start(id).await.unwrap();
    until(engine, "que se encienda", |s| s.servers.iter().any(|v| v.id == id && v.phase == Phase::On)).await;
    view(engine, id)
}

async fn off(engine: &Engine, id: &str) {
    engine.stop(id).await.unwrap();
    until(engine, "que se apague", |s| s.servers.iter().any(|v| v.id == id && v.phase == Phase::Off)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn trae_un_servidor_hecho_a_mano_y_lo_enciende_igual() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("traer"), Folder::new("disco"));
    let files = origen::handmade(&disk.0);
    let before = photo(&files);
    let engine = open(&home.0, &origin).await.unwrap();

    // Vale la carpeta del servidor y también la de encima.
    for path in [&files, &disk.0] {
        let found = engine.look("minecraft", path).await.unwrap();
        assert_eq!((found.shape, found.name.as_str(), found.kind.as_str()), (Shape::Server, "Cursed walking", "forge"));
        assert_eq!((found.version.as_str(), found.loader.as_deref()), ("1.20.1", Some("47.4.0")));
        assert_eq!((found.memory, found.port, found.world.as_str(), found.mods), (Some(3072), Some(25565), "mundo", 3));
        assert!(found.accepted && found.lan && !found.running);
        assert_eq!(found.advanced.jvm.as_deref(), Some("-XX:+UseG1GC"));
        assert!(found.advanced.java.is_some());
    }
    let found = engine.look("minecraft", &files).await.unwrap();
    let import =
        NewServer { terms: false, memory: found.memory.unwrap(), ..new(&found.name, NewWay::Import(Box::new(found.clone()))) };
    let id = engine.create(import).unwrap();
    let ready = ready(&engine, &id).await;
    assert_eq!(ready.record.settings.get("jugadores"), Some(&Value::Int(6)));
    assert_eq!(ready.events[0].what, What::Imported);
    let own = engine.server_folder(&id).unwrap();
    assert!(own.join("mundo/region/r.0.0.mca").exists() && own.join("config/zombis.toml").exists());
    assert!(!own.join("logs").exists() && !own.join("mundo/session.lock").exists());

    // Los mods salen con su nombre de verdad aunque no los pusiera bonfire.
    let all = [("Create", true), ("Hecho en casa", true), ("Just Enough Items (JEI)", true), ("Sodium", false)];
    assert_eq!(names(&view(&engine, &id)), named(&all));
    // Los de Modrinth ya se buscaron al traerlo. Con la clave aparece uno más,
    // y el hecho en casa no está en ningún sitio: no se vuelve a preguntar.
    assert_eq!(engine.unnamed(&id), 0);
    engine.set_curseforge(Some(KEY)).await.unwrap();
    assert_eq!((engine.unnamed(&id), engine.identify(&id).await.unwrap()), (2, 1));
    assert_eq!(engine.unnamed(&id), 0);
    let now = view(&engine, &id);
    let sites: Vec<Option<Provider>> = now.addons.iter().map(|a| a.record.as_ref().map(|r| r.provider)).collect();
    assert_eq!(sites, [Some(Provider::Modrinth), None, Some(Provider::CurseForge), Some(Provider::Modrinth)]);
    assert!(now.addons[0].date().is_some());
    assert!(engine.addon_picture(&id, "create-1.0.jar").unwrap().starts_with(b"\x89PNG"));

    engine.edit(&id, |r| r.port = port()).unwrap();
    let on = on(&engine, &id).await;
    let args = text(own.join("argumentos.txt"));
    let args: Vec<&str> = args.lines().collect();
    assert!(args.contains(&"-Xmx3072M") && args.contains(&"-XX:+UseG1GC"), "{args:?}");
    assert_eq!(args[args.len() - 2..], [format!("@{FORGE}/{}", motor::loaders::ARGS_FILE).as_str(), "nogui"]);
    let _me = play(&on.address, "Steve").await;
    until(&engine, "Steve", |s| s.servers[0].players.iter().any(|p| p.name == "Steve" && p.who == Who::Owner)).await;
    let properties = text(own.join("server.properties"));
    for line in ["max-players=6", "motd=Zombis", "rcon.password=secreta", "level-name=mundo", "resource-pack-prompt=Hola"] {
        assert!(properties.lines().any(|l| l == line), "falta {line} en\n{properties}");
    }
    off(&engine, &id).await;
    assert_eq!(photo(&files), before, "el original no se toca");
}

#[tokio::test(flavor = "multi_thread")]
async fn copia_agrupa_exporta_y_vuelve_a_traer() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("exporta"), Folder::new("exportado"));
    let files = origen::handmade(&disk.0);
    let engine = open(&home.0, &origin).await.unwrap();
    let found = engine.look("minecraft", &files).await.unwrap();
    let id = installed(&engine, new("Zombis", NewWay::Import(Box::new(found)))).await;
    engine.set_picture(&id, &art::png(&art::icon(&Icon::Drawing("casa".into()), Flame::Alma, None)).unwrap()).unwrap();
    engine.set_group(&id, " Con   amigos ").unwrap();
    engine.rename(&id, "Zombis de noche").unwrap();
    assert!(engine.rename(&id, " ").is_err() && engine.set_icon(&id, Icon::Picture(1)).is_err());
    engine.invite(&id, "Ana").await.unwrap();
    let server = view(&engine, &id);
    assert_eq!(
        (server.record.name.as_str(), server.record.group.as_str(), server.id.as_str()),
        ("Zombis de noche", "Con amigos", "zombis")
    );

    // La copia no lleva amigos y, sin mundo, empieza uno nuevo.
    for (name, world) in [("Copia", true), ("Sin mundo", false)] {
        let copy = engine.duplicate(&id, name, world).unwrap();
        let now = ready(&engine, &copy).await;
        assert!(now.friends.is_empty() && now.record.friends.is_empty());
        assert_ne!(now.record.port, view(&engine, &id).record.port);
        assert_eq!((now.record.group.as_str(), &now.events[0].what), ("Con amigos", &What::CopiedFrom("Zombis de noche".into())));
        assert_eq!(engine.icon(&copy).unwrap(), engine.icon(&id).unwrap());
        let folder = engine.server_folder(&copy).unwrap();
        assert_eq!((folder.join("mundo/level.dat").exists(), folder.join("mods/jei-1.0.jar").exists()), (world, true));
    }
    engine.rename_group("Con amigos", "Los de siempre").unwrap();
    assert!(engine.snapshot().servers.iter().all(|s| s.record.group == "Los de siempre"));
    engine.fold("Los de siempre", true).unwrap();
    assert_eq!(engine.folded(), ["Los de siempre"]);

    let to = disk.0.join("Zombis.zip");
    engine.export(&id, &to, true).await.unwrap();
    let raw = std::fs::read(&to).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(raw)).unwrap();
    let inside: Vec<String> = zip.file_names().map(|n| n.unwrap().to_string()).collect();
    for wanted in ["bonfire.json", "icono.png", "servidor/mundo/level.dat", "servidor/mods/jei-1.0.jar"] {
        assert!(inside.iter().any(|n| n == wanted), "falta {wanted} en {inside:?}");
    }
    assert!(
        !inside.iter().any(|n| n.contains("libraries") || n.contains("session.lock") || n.ends_with("server.jar")),
        "{inside:?}"
    );
    let mut read = |name: &str| std::io::read_to_string(zip.by_name(name).unwrap()).unwrap();
    let (record, properties) = (read("bonfire.json"), read("servidor/server.properties"));
    assert!(!record.contains("Ana") && !record.contains("java17") && !record.contains("secreta"), "{record}");
    assert!(properties.lines().any(|l| l == "rcon.password=") && !properties.contains("secreta"), "{properties}");

    // En otro PC hay que aceptar las condiciones, y Forge se vuelve a montar.
    let away = Folder::new("exporta-otro");
    let other = open(&away.0, &origin).await.unwrap();
    let found = other.look("minecraft", &to).await.unwrap();
    assert_eq!((found.shape, found.name.as_str(), found.accepted), (Shape::Export, "Zombis de noche", false));
    let import = |terms| NewServer { terms, ..new("Zombis", NewWay::Import(Box::new(found.clone()))) };
    assert!(other.create(import(false)).is_err());
    let there = installed(&other, import(true)).await;
    assert!(other.server_folder(&there).unwrap().join(FORGE).join(motor::loaders::ARGS_FILE).exists());
    assert_eq!(other.icon(&there).unwrap(), engine.icon(&id).unwrap());
    on(&other, &there).await;
    off(&other, &there).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn monta_modpacks_de_los_dos_sitios() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("packs"));
    let engine = open(&home.0, &origin).await.unwrap();
    let pick = async |site, text: &str| {
        let project = engine.search_packs("minecraft", site, text, 0).await.unwrap().remove(0);
        let uploads = engine.pack_uploads(&project).await.unwrap();
        (project, uploads)
    };

    // En Modrinth cada mod se baja de su página, y los de quien juega sobran.
    let (project, uploads) = pick(Provider::Modrinth, "aventura").await;
    let id = installed(&engine, new("Paseo", NewWay::Pack { project, upload: uploads[0].clone() })).await;
    let now = view(&engine, &id);
    assert_eq!(
        (now.record.kind.as_str(), now.record.version.as_str(), now.record.loader.as_deref()),
        ("fabric", "26.3", Some("0.20.1"))
    );
    assert_eq!(names(&now), named(&[("Create", true), ("Lithium", true)]));
    let files = engine.server_folder(&id).unwrap();
    assert_eq!((text(files.join("config/create.toml")).as_str(), files.join("options.txt").exists()), ("trenes = true\n", false));
    assert!(engine.update(&id, "26.4.1").await.unwrap_err().to_string().contains("modpack"));
    assert!(engine.update_addons(&id).await.is_err());

    // CurseForge pide la clave de cada uno, y una mala no se guarda.
    let no_key = engine.search_packs("minecraft", Provider::CurseForge, "", 0).await.unwrap_err();
    assert!(no_key.to_string().contains("clave"), "{no_key}");
    assert!(engine.set_curseforge(Some("$2a$otra")).await.unwrap_err().to_string().contains("no aceptó"));
    assert!(!engine.has_curseforge());
    engine.set_curseforge(Some(&format!(" {KEY}\n"))).await.unwrap();
    let saved = text(home.0.join("preferencias.json"));
    assert!(engine.has_curseforge() && !saved.contains(KEY), "la clave no se guarda a la vista");

    // Si el autor hizo un paquete para servidores, es el que se monta.
    let (project, uploads) = pick(Provider::CurseForge, "cursed").await;
    assert_eq!(uploads.len(), 1, "el paquete para servidores no se ofrece suelto");
    let id = installed(&engine, new("Zombis", NewWay::Pack { project, upload: uploads[0].clone() })).await;
    let now = view(&engine, &id);
    assert_eq!(
        (now.record.kind.as_str(), now.record.version.as_str(), now.record.loader.as_deref()),
        ("forge", "1.20.1", Some("47.4.0"))
    );
    assert_eq!(names(&now), named(&[("Create", true), ("Just Enough Items (JEI)", true)]));
    let files = engine.server_folder(&id).unwrap();
    assert!(files.join("config/zombis.toml").exists() && files.join(FORGE).exists());
    assert_eq!(text(files.join("eula.txt")).trim(), "eula=true");
    on(&engine, &id).await;
    off(&engine, &id).await;

    // Sin él, se monta con la lista, y se dice lo que hay que bajar a mano.
    let (project, uploads) = pick(Provider::CurseForge, "mezcla").await;
    let id = installed(&engine, new("Mezcla", NewWay::Pack { project, upload: uploads[0].clone() })).await;
    let now = view(&engine, &id);
    assert_eq!(names(&now), named(&[("Create", true), ("Just Enough Items (JEI)", true)]));
    let missing = engine.missing(&id);
    assert_eq!(missing[0].0, "Mod reservado");
    assert!(missing[0].1.starts_with("https://www.curseforge.com/minecraft/mc-mods/cerrado"), "{missing:?}");
    // Al traerlo a mano se reconoce, y deja de faltar.
    let by_hand = home.0.join("cerrado-1.0.jar");
    std::fs::write(&by_hand, addon("cerrado", "1.0")).unwrap();
    engine.add_addon_file(&id, &by_hand).await.unwrap();
    assert!(engine.missing(&id).is_empty());
    assert_eq!(view(&engine, &id).addons.last().unwrap().title(), "Mod reservado");
    let left: Vec<_> =
        std::fs::read_dir(home.0.join("descargas")).into_iter().flatten().flatten().map(|e| e.file_name()).collect();
    assert!(left.is_empty(), "no quedan descargas: {left:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn busca_mods_en_varios_sitios_y_cuenta_que_son() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("sitios"));
    let engine = open(&home.0, &origin).await.unwrap();
    let paper = installed(&engine, basic("Plugins")).await;
    let forge = installed(&engine, scratch("Mods", "forge", "26.3")).await;
    assert_eq!(engine.sites(&paper), [Provider::Modrinth, Provider::CurseForge, Provider::Hangar]);
    assert_eq!(engine.sites(&forge), [Provider::Modrinth, Provider::CurseForge]);

    let short = |all: &[Project]| all.iter().map(|p| (p.title.clone(), p.provider)).collect::<Vec<_>>();
    // Sin clave, CurseForge no contesta y los demás sí.
    let all = engine.search_addons(&paper, &engine.sites(&paper), "", 0).await.unwrap();
    assert_eq!(all.failed.len(), 1);
    assert_eq!(all.found.iter().filter(|p| p.title == "Chunky").count(), 1, "el que está en dos sitios sale una vez");
    assert!(short(&all.found).contains(&("EssentialsX".into(), Provider::Hangar)));
    let only = engine.search_addons(&paper, &[Provider::Hangar], "essentials", 0).await.unwrap().found;
    assert_eq!(engine.detail(&only[0]).await.unwrap().body[0], Block::Title("EssentialsX".into()));
    engine.add_addon(&paper, &only[0], None).await.unwrap();
    let voice = engine.search_addons(&paper, &[Provider::Modrinth], "voice", 0).await.unwrap().found.remove(0);
    let detail = engine.detail(&voice).await.unwrap();
    assert!(detail.body.contains(&Block::Title("Qué trae".into())), "{:?}", detail.body);
    assert!(detail.body.contains(&Block::Item("Voz por cercanía".into())), "{:?}", detail.body);
    assert_eq!(detail.links, [("Código", "https://github.com/alguien/voicechat".to_string())]);

    engine.set_curseforge(Some(KEY)).await.unwrap();
    let jei = engine.search_addons(&forge, &[Provider::CurseForge], "just", 0).await.unwrap().found.remove(0);
    let body = engine.detail(&jei).await.unwrap().body;
    assert_eq!(body[1], Block::Text("Mira todas las recetas sin salir del juego.".into()));
    let uploads = engine.uploads(&forge, &jei).await.unwrap();
    assert_eq!(uploads.len(), 2);
    engine.add_addon(&forge, &jei, Some(&uploads[1])).await.unwrap();
    let now = view(&engine, &forge);
    let mod_ = &now.addons[0];
    assert_eq!((mod_.title(), mod_.version().as_deref()), ("Just Enough Items (JEI)", Some("1.0")));
    let fresh = engine.update_addons(&forge).await.unwrap();
    let file = || view(&engine, &forge).addons.iter().map(|a| a.file.clone()).collect::<Vec<_>>();
    assert_eq!((fresh, file()), (vec!["Just Enough Items (JEI)".to_string()], vec!["jei-2.0.jar".to_string()]));
    // Y se puede volver a una versión anterior, sin dejar las dos.
    engine.switch_addon(&forge, "jei-2.0.jar", &uploads[1]).await.unwrap();
    assert_eq!((file(), engine.unnamed(&forge)), (vec!["jei-1.0.jar".to_string()], 0));

    // Uno reservado no se baja, pero dice dónde está.
    let closed = engine.search_addons(&forge, &[Provider::CurseForge], "reservado", 0).await.unwrap().found.remove(0);
    let error = engine.add_addon(&forge, &closed, None).await.unwrap_err().to_string();
    assert!(error.contains("página"), "{error}");
    engine.set_curseforge(None).await.unwrap();
    assert!(!engine.has_curseforge());
}

#[tokio::test(flavor = "multi_thread")]
async fn cambia_el_arranque_y_las_propiedades() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("arranque"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Avanzado")).await;
    let files = engine.server_folder(&id).unwrap();

    let usual = engine.usual_startup(&id).unwrap();
    assert_eq!((usual.java.as_str(), usual.jvm.as_str(), usual.start.as_str()), ("Java 25", "-XX:+UseG1GC", "-jar server.jar"));
    let mine = Startup { jvm: "-Xmx2G -Dmi.opcion=\"con espacio\"".into(), args: "--extra".into(), ..Startup::default() };
    engine.set_startup(&id, &mine).unwrap();
    assert_eq!(view(&engine, &id).record.memory, 2048, "la memoria va a su propio ajuste");
    assert!(engine.command_line(&id).unwrap().contains("\"-Dmi.opcion=con espacio\""), "{}", engine.command_line(&id).unwrap());
    let old = origen::java_home(&home.0.join("java-viejo"), "17");
    let error = engine.set_startup(&id, &Startup { java: old.display().to_string(), ..mine.clone() }).unwrap_err();
    assert!(error.to_string().contains("necesita el 25"), "{error}");

    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    let args = text(files.join("argumentos.txt"));
    let args: Vec<&str> = args.lines().collect();
    assert!(
        args.contains(&"-Xmx2048M") && args.contains(&"-Dmi.opcion=con espacio") && !args.contains(&"-XX:+UseG1GC"),
        "{args:?}"
    );
    assert_eq!(args.last(), Some(&"--extra"));

    // Cada propiedad trae el control que le toca.
    let find = |key: &str| engine.properties(&id).unwrap().into_iter().find(|p| p.key == key);
    assert!(find("rcon.password").is_none_or(|p| p.secret));
    let flight = find("allow-flight").unwrap();
    assert!(matches!(flight.input, Input::Toggle), "{flight:?}");
    engine.set_property(&id, "allow-flight", Value::Bool(true)).unwrap();
    assert_eq!(find("allow-flight").unwrap().value, Value::Bool(true));
    assert!(engine.set_property(&id, "allow-flight", Value::Text("quizá".into())).is_err());
    assert!(engine.set_property(&id, "no-existe", Value::Bool(true)).is_err());
    assert!(engine.set_property(&id, "level-name", Value::Text("../fuera".into())).is_err());
    // La que ya tiene su ajuste cambia ese ajuste.
    engine.set_property(&id, "max-players", Value::Int(7)).unwrap();
    assert_eq!(view(&engine, &id).record.settings.get("jugadores"), Some(&Value::Int(7)));
    assert!(view(&engine, &id).restart_needed);
    off(&engine, &id).await;
    on(&engine, &id).await;
    let properties = text(files.join("server.properties"));
    assert!(properties.contains("allow-flight=true") && properties.contains("max-players=7"), "{properties}");
    off(&engine, &id).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn se_actualiza_desde_internet() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("nueva"));
    let engine = open(&home.0, &origin).await.unwrap();
    let program = home.0.join("programa").join("bonfire.exe");
    put(&home.0, "programa/bonfire.exe", "la de antes");
    // Mientras no haya nada publicado, el sitio no tiene ni el aviso.
    assert!(engine.look_for_update(&program).await.is_err());
    origin.released.store(true, Ordering::Relaxed);
    let fresh = engine.look_for_update(&program).await.unwrap().unwrap();
    assert_eq!((fresh.notice.version.as_str(), fresh.notice.notes.len()), ("9.9.9", 1));
    origin.corrupt.store(true, Ordering::Relaxed);
    assert!(engine.install_update(&fresh, &program, &|_, _| {}).await.is_err());
    assert_eq!(text(program.clone()), "la de antes");
    origin.corrupt.store(false, Ordering::Relaxed);
    engine.install_update(&fresh, &program, &|_, _| {}).await.unwrap();
    assert!(text(program).starts_with("jar de bonfire nuevo"));
}

#[tokio::test(flavor = "multi_thread")]
async fn el_acceso_directo_enciende_ese_servidor() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("atajo"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("¿Quién juega?")).await;
    if cfg!(windows) {
        let link = engine.shortcut_in(&id, &origen::fake_server(), &home.0).unwrap();
        assert_eq!(link.file_name().unwrap().to_string_lossy(), "¿Quién juega.lnk");
        assert!(home.0.join("servidores").join(&id).join("icono.ico").exists());
    }
}
