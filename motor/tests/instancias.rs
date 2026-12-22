//! Los servidores como instancias: traerlos, montarlos con un modpack,
//! copiarlos, exportarlos y ponerles mods de varios sitios.

mod comun;

use comun::origen::{self, FORGE, Origin, addon, pc, put};
use comun::*;
use motor::art::{self, Flame, Icon};
use motor::backup::Reason;
use motor::profile::{Input, Value};
use motor::providers::{Project, Provider, Query, Sort};
use motor::text::Block;
use motor::*;
use std::collections::BTreeMap;
use std::io::Read;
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

fn unpacked(archive: &Path, name: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(archive).unwrap()).unwrap();
    let mut out = vec![];
    zip.by_name(name).unwrap().read_to_end(&mut out).unwrap();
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
    // Los de Modrinth ya se buscaron al traerlo. Los otros dos no están allí, y
    // no se vuelve a preguntar.
    assert_eq!((engine.unnamed(&id), engine.identify(&id).await.unwrap()), (0, 0));
    let now = view(&engine, &id);
    let sites: Vec<Option<Provider>> = now.addons.iter().map(|a| a.record.as_ref().map(|r| r.provider)).collect();
    assert_eq!(sites, [Some(Provider::Modrinth), None, None, Some(Provider::Modrinth)]);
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

    // Forge lo anuncia en casa mientras desde ella se pueda entrar.
    let told = || text(own.join("defaultconfigs/forge-server.toml"));
    assert!(told().contains("advertiseDedicatedServerToLan = true"), "{}", told());
    engine.edit(&id, |r| r.lan = false).unwrap();
    self::on(&engine, &id).await;
    assert!(told().contains("advertiseDedicatedServerToLan = false"), "{}", told());
    off(&engine, &id).await;
}

/// Quien lleva varios servidores a veces guarda los mundos aparte. Jugar ahí sería
/// jugar con el original, y ninguna copia lo llevaría.
#[tokio::test(flavor = "multi_thread")]
async fn trae_dentro_el_mundo_que_estaba_fuera() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("fuera"), Folder::new("fuera-disco"));
    let files = origen::handmade(&disk.0);
    std::fs::create_dir_all(disk.0.join("mundos")).unwrap();
    std::fs::rename(files.join("mundo"), disk.0.join("mundos/isla")).unwrap();
    let away = text(files.join("server.properties")).replace("level-name=mundo", "level-name=../mundos/isla");
    put(&files, "server.properties", away);
    let before = photo(&disk.0);
    let engine = open(&home.0, &origin).await.unwrap();
    let found = engine.look("minecraft", &files).await.unwrap();
    assert_eq!((found.world.as_str(), found.has_world, found.away.is_some(), &found.lost), ("isla", true, true, &None));
    let id = installed(&engine, new("Fuera", NewWay::Import(Box::new(found)))).await;
    let own = engine.server_folder(&id).unwrap();
    assert_eq!(std::fs::read(own.join("isla/region/r.0.0.mca")).unwrap(), [9; 5000]);
    let named = || text(own.join("server.properties")).lines().any(|l| l == "level-name=isla");
    assert!(named(), "{}", text(own.join("server.properties")));
    on(&engine, &id).await;
    off(&engine, &id).await;
    assert!(named() && own.join("isla/session.lock").exists(), "se jugó en el de dentro");
    assert!(!own.join("../mundos").exists());
    assert_eq!(photo(&disk.0), before, "el original no se toca");
    engine.backup(&id).await.unwrap();
    let copy = home.0.join("copias").join(&id).join(&view(&engine, &id).backups[0].file);
    assert_eq!(unpacked(&copy, "isla/level.dat"), b"mundo de siempre");
}

/// Al abrir un mundo sin uno de sus mods, lo que era de ese mod desaparece.
#[tokio::test(flavor = "multi_thread")]
async fn antes_de_abrir_el_mundo_sin_un_mod_se_guarda() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("sin-mod"), Folder::new("sin-mod-disco"));
    let engine = open(&home.0, &origin).await.unwrap();
    let found = engine.look("minecraft", &origen::handmade(&disk.0)).await.unwrap();
    let id = installed(&engine, new("Mods", NewWay::Import(Box::new(found)))).await;
    let copies = || view(&engine, &id).backups.iter().map(|b| b.reason).collect::<Vec<_>>();
    let turn = async || {
        on(&engine, &id).await;
        off(&engine, &id).await;
    };
    turn().await;
    assert!(copies().is_empty());
    engine.enable_addon(&id, "jei-1.0.jar", false).unwrap();
    turn().await;
    assert_eq!(copies(), [Reason::Safety]);
    // Ya se abrió sin él, y ponerlo otra vez no quita nada.
    turn().await;
    engine.enable_addon(&id, "jei-1.0.jar", true).unwrap();
    turn().await;
    assert_eq!(copies(), [Reason::Safety]);
    // Con otra versión del mismo mod tampoco se pierde nada.
    let files = engine.server_folder(&id).unwrap();
    std::fs::remove_file(files.join("mods/jei-1.0.jar")).unwrap();
    put(&files, "mods/jei-1.1.jar", origen::addon("jei", "1.1"));
    turn().await;
    assert_eq!(copies(), [Reason::Safety]);

    // La copia de después ya lo llevaba todo, pero alguien la borró. Y la carpeta del
    // mundo cambió de nombre a mano.
    engine.backup(&id).await.unwrap();
    let kept = home.0.join("copias").join(&id);
    std::fs::remove_file(kept.join(&view(&engine, &id).backups[0].file)).unwrap();
    std::fs::rename(files.join("mundo"), files.join("isla")).unwrap();
    let named = text(files.join("server.properties")).replace("level-name=mundo", "level-name=isla");
    put(&files, "server.properties", named);
    engine.enable_addon(&id, "jei-1.1.jar", false).unwrap();
    turn().await;
    assert_eq!(copies(), [Reason::Safety; 2]);
    assert_eq!(unpacked(&kept.join(&view(&engine, &id).backups[0].file), "isla/level.dat"), b"mundo de siempre");

    // Si no se puede guardar, se pregunta en vez de abrirlo.
    engine.enable_addon(&id, "create-1.0.jar", false).unwrap();
    let world = std::fs::File::options().read(true).write(true).open(files.join("isla/region/r.0.0.mca")).unwrap();
    world.lock().unwrap();
    assert!(engine.start(&id).await.unwrap_err().is::<NotSaved>());
    assert!(matches!(view(&engine, &id).phase, Phase::Crashed(t) if t.unsaved && t.help.contains("isla/region/r.0.0.mca")));
    drop(world);
    engine.start_unsaved(&id).await.unwrap();
    until(&engine, "que se encienda igual", |s| s.servers.iter().any(|v| v.id == id && v.phase == Phase::On)).await;
    off(&engine, &id).await;
    assert_eq!(copies(), [Reason::Safety; 2]);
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
    put(&engine.server_folder(&id).unwrap(), "ops.json", r#"[{ "uuid": "0-2", "name": "Luis" }]"#);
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
        // Quién puede entrar es cosa del juego; quién manda, de los amigos de cada uno.
        assert_eq!((folder.join("whitelist.json").exists(), folder.join("ops.json").exists()), (true, false));
    }
    // Con otras mayúsculas es el mismo grupo, y se le cambia el nombre entero.
    engine.set_group(&id, "con AMIGOS").unwrap();
    assert_eq!(view(&engine, &id).record.group, "Con amigos");
    engine.rename_group("con amigos", "Los de siempre").unwrap();
    assert!(engine.snapshot().servers.iter().all(|s| s.record.group == "Los de siempre"));

    // Antes de pisar una plantilla se puede saber cuál.
    assert_eq!(engine.template_named(&id, "Con todo"), None);
    engine.save_template(&id, "Con todo").unwrap();
    assert_eq!(engine.template_named(&id, "con  TODO!").as_deref(), Some("Con todo"));
    engine.fold("Los de siempre", true).unwrap();
    assert!(engine.prefs().folded.contains("Los de siempre"));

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
    assert!(!inside.iter().any(|n| n.ends_with("ops.json") || n.ends_with("whitelist.json")), "{inside:?}");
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

    // Los de antes llevaban quién mandaba en ellos, y aquí no manda nadie de allí.
    put(&disk.0, "viejo/bonfire.json", unpacked(&to, "bonfire.json"));
    for file in ["ops.json", "whitelist.json", "usernamecache.json", "mundo/level.dat", "server.properties"] {
        put(&disk.0, &format!("viejo/servidor/{file}"), if file.ends_with("json") { "[]" } else { "level-name=mundo" });
    }
    let found = other.look("minecraft", &disk.0.join("viejo")).await.unwrap();
    assert_eq!((found.shape, found.has_world), (Shape::Export, true));
    let there = installed(&other, new("Viejo", NewWay::Import(Box::new(found)))).await;
    let files = other.server_folder(&there).unwrap();
    assert!(files.join("mundo/level.dat").exists());
    for file in ["ops.json", "whitelist.json", "usernamecache.json"] {
        assert!(!files.join(file).exists(), "{file}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn monta_un_modpack_de_modrinth_y_el_que_llega_a_descargas() {
    let (origin, home, down) = (Origin::start(0, Duration::ZERO).await, Folder::new("packs"), Folder::new("descargas"));
    let places = Places { downloads: Some(down.0.clone()), ..Places::default() };
    let engine = open_at(&home.0, &origin, places).await.unwrap();

    // En Modrinth cada mod se baja de su página, y los de quien juega sobran.
    let project = engine.search_packs("minecraft", Provider::Modrinth, Query::of("aventura")).await.unwrap().remove(0);
    let upload = engine.pack_uploads(&project).await.unwrap().remove(0);
    let id = installed(&engine, new("Paseo", NewWay::Pack { project, upload })).await;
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
    let left: Vec<_> =
        std::fs::read_dir(home.0.join("descargas")).into_iter().flatten().flatten().map(|e| e.file_name()).collect();
    assert!(left.is_empty(), "no quedan descargas: {left:?}");

    // Lo de CurseForge lo baja el usuario con su navegador, y aquí se reconoce.
    let outside = engine.search_packs("minecraft", Provider::CurseForge, Query::of("")).await.unwrap_err();
    assert!(outside.to_string().contains("su página"), "{outside}");
    assert_eq!(engine.arrivals("minecraft").await, Arrivals::default());
    put(&down.0, "fotos.zip", origen::packed(&[("playa.jpg", b"una foto")]));
    put(&down.0, "Cursed Walking v3.3.zip", pc::client_pack());
    put(&down.0, "server-pack.zip.crdownload", "a medias");
    let now = engine.arrivals("minecraft").await;
    let whats: Vec<&Arrived> = now.list.iter().map(|a| &a.what).collect();
    assert_eq!((whats, now.busy), (vec![&Arrived::OnlyList("Cursed Walking".into())], true));
    std::fs::rename(down.0.join("server-pack.zip.crdownload"), down.0.join("server-pack.zip")).unwrap();
    put(&down.0, "server-pack.zip", pc::server_pack("1.0"));
    let now = engine.arrivals("minecraft").await;
    assert_eq!((now.list.len(), now.busy), (2, false));
    let found = now.list.into_iter().find_map(|a| match a.what {
        Arrived::Server(found) => Some(found),
        _ => None,
    });
    let found = found.unwrap();
    assert_eq!((found.shape, found.mods, found.accepted), (Shape::Server, 2, false));
    let id = installed(&engine, new("Zombis", NewWay::Import(found))).await;
    let now = view(&engine, &id);
    assert_eq!(
        (now.record.kind.as_str(), now.record.version.as_str(), now.record.loader.as_deref()),
        ("forge", "1.20.1", Some("47.4.0"))
    );
    assert_eq!(names(&now), named(&[("Create", true), ("Just Enough Items (JEI)", true)]));
    let files = engine.server_folder(&id).unwrap();
    assert!(files.join("config/zombis.toml").exists() && files.join(FORGE).exists());
    assert_eq!(text(files.join("eula.txt")).trim(), "eula=true");
    assert!(down.0.join("server-pack.zip").exists(), "lo descargado sigue siendo del usuario");
    on(&engine, &id).await;
    off(&engine, &id).await;
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hace_un_servidor_con_la_instancia_de_otro_launcher() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("instancia"), Folder::new("prism"));
    let instances = pc::prism(&disk.0);
    let before = photo(&disk.0);
    let places = Places { launchers: vec![instances.clone()], ..Places::default() };
    let engine = open_at(&home.0, &origin, places).await.unwrap();

    let mut all = engine.instances("minecraft").await;
    assert_eq!(all.len(), 1);
    let mut found = all.remove(0);
    assert_eq!((found.shape, found.name.as_str(), found.kind.as_str()), (Shape::Instance, "Cursed Walking", "forge"));
    assert_eq!((found.version.as_str(), found.loader.as_deref(), found.mods), ("1.20.1", Some("47.4.0"), 4));
    assert!(found.icon.is_some() && !found.accepted && !found.has_world);
    // Un mundo más nuevo que ese Minecraft no se podría abrir.
    assert_eq!(found.saves.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["El refugio"]);
    // La carpeta del juego y la de la instancia son lo mismo.
    let inner = engine.look("minecraft", &found.path.join("minecraft")).await.unwrap();
    assert_eq!(inner.path, found.path);

    found.follow = Some(found.saves[0].folder.clone());
    assert!(engine.create(NewServer { terms: false, ..new("Zombis", NewWay::Import(found.clone().into())) }).is_err());
    let id = installed(&engine, new("Zombis", NewWay::Import(found.into()))).await;
    let now = view(&engine, &id);
    let pack = now.record.pack.clone().unwrap();
    assert_eq!(
        (pack.provider, pack.title.as_str(), pack.version.as_str()),
        (Provider::CurseForge, "Cursed Walking", "v3.3 (patch)")
    );
    assert_eq!(now.record.icon, Icon::Picture(1));
    // Con el nombre que les puso el launcher, y apagado lo que es para jugar.
    let expected = [
        ("Create", true),
        ("Dynamic Lights", false),
        ("Just Enough Items (JEI)", true),
        ("Lo apagó el usuario", false),
        ("Sodium", false),
    ];
    assert_eq!(names(&now), named(&expected));
    let of = |title: &str| now.addons.iter().find(|a| a.title() == title).unwrap().record.clone().unwrap();
    assert!(of("Sodium").for_players && of("Dynamic Lights").for_players && !of("Create").for_players);
    assert!(of("Create").friends && !of("Sodium").friends);
    let jei = of("Just Enough Items (JEI)");
    assert_eq!((jei.provider, jei.page.as_str()), (Provider::CurseForge, "https://www.curseforge.com/projects/101"));
    let files = engine.server_folder(&id).unwrap();
    for here in ["config/zombis.toml", "tacz/armas.json", FORGE, "world/region/r.0.0.mca"] {
        assert!(files.join(here).exists(), "falta {here}");
    }
    for own in ["options.txt", "resourcepacks", "logs", "XaeroWaypoints", "mod_data", "mods/.index", "saves"] {
        assert!(!files.join(own).exists(), "sobra {own}");
    }
    assert_eq!(now.record.settings.get("conservar"), Some(&Value::Bool(true)), "{:?}", now.record.settings);
    on(&engine, &id).await;
    off(&engine, &id).await;
    // Los de CurseForge no se ponen al día solos, y no pasa nada.
    assert!(engine.update_addons(&id).await.is_err(), "los elige el modpack");
    assert_eq!(photo(&disk.0), before, "la instancia no se toca");
    engine.shutdown().await;
}

/// Un servidor de hace tiempo con el modpack con el que se juega en este PC.
#[tokio::test(flavor = "multi_thread")]
async fn prepara_los_mods_para_el_launcher_de_un_amigo() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("paquete"), Folder::new("paquete-amigo"));
    let disk = Folder::new("paquete-disco");
    let files = origen::handmade(&disk.0);
    // Uno que en el PC de quien juega no hace nada.
    put(&files, "mods/lithium-1.0.jar", addon("lithium", "1.0"));
    let engine = open(&home.0, &origin).await.unwrap();
    let found = engine.look("minecraft", &files).await.unwrap();
    let id = installed(&engine, new("Zombis: ¿y ahora?", NewWay::Import(Box::new(found)))).await;
    let code = engine.invite(&id, "Ana").await.unwrap();
    let friend = open(&away.0, &origin).await.unwrap();
    let guest = friend.join_at(&code, engine.host_addr(&id)).unwrap();
    let told = until(&friend, "las noticias", |s| s.guests.first().is_some_and(|g| g.news.is_some())).await.guests.remove(0);

    let kit = friend.guest_kit(guest).await.unwrap();
    assert_eq!(kit.path, away.0.join("paquetes").join("Zombis ¿y ahora.mrpack"));
    assert_eq!((kit.mods, kit.missing), (vec!["Create".to_string()], 2));
    assert_eq!(kit.others, ["Hecho en casa", "Just Enough Items (JEI)"]);
    // Se lee como cualquier otro modpack de Modrinth.
    let read = friend.look("minecraft", &kit.path).await.unwrap();
    assert_eq!((read.shape, read.name.as_str(), read.kind.as_str()), (Shape::Pack, "Zombis: ¿y ahora?", "forge"));
    assert_eq!((read.version.as_str(), read.loader.as_deref(), read.mods), ("1.20.1", Some("47.4.0"), 1));
    // Y ya trae el servidor puesto en Multijugador, cada uno con su dirección.
    let list = unpacked(&kit.path, "overrides/servers.dat");
    assert!(list.ends_with(&[told.address.unwrap().as_bytes(), &[0, 0]].concat()));
    let own = engine.kit(&id).await.unwrap();
    assert!(unpacked(&own.path, "overrides/servers.dat").ends_with(&[view(&engine, &id).address.as_bytes(), &[0, 0]].concat()));
    let index: serde_json::Value = serde_json::from_slice(&unpacked(&own.path, "modrinth.index.json")).unwrap();
    let (create, one) = (addon("create", "1.0"), &index["files"][0]);
    assert_eq!((one["path"].as_str(), one["fileSize"].as_u64()), (Some("mods/create-1.0.jar"), Some(create.len() as u64)));
    assert_eq!(one["hashes"]["sha1"].as_str().map(str::len), Some(40));

    // A uno de plugins se entra con el Minecraft de siempre.
    let plain = installed(&engine, basic("Isla")).await;
    assert!(engine.has_kit(&id) && !engine.has_kit(&plain));
    assert!(engine.kit(&plain).await.unwrap_err().to_string().contains("no lleva mods"));
    friend.shutdown().await;
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pone_al_dia_un_modpack_sin_perder_el_mundo_y_sabe_volver() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("al-dia"), Folder::new("al-dia-pc"));
    let files = origen::handmade(&disk.0.join("servidores"));
    std::fs::remove_dir_all(files.join("mods")).unwrap();
    let mine = ("registro.jar".to_string(), pc::plain("forge", "registro", "Registro de bloques"));
    for (file, body) in pc::dozen("1").iter().chain([&mine]) {
        put(&files, &format!("mods/{file}"), body);
    }
    std::fs::rename(files.join("mods/hornos-1.jar"), files.join("mods/hornos-1.jar.disabled")).unwrap();
    let instance = pc::instance(&disk.0, "v3.3", "47.4.0", &pc::dozen("1"));
    let places = Places { launchers: vec![disk.0.join("instances")], ..Places::default() };
    let engine = open_at(&home.0, &origin, places).await.unwrap();

    // Se sabe qué modpack es porque se juega con él en este PC. Si allí ya es
    // otra versión, se sabe el modpack y no cuál tiene el servidor.
    pc::instance(&disk.0, "v3.4", "47.4.0", &pc::dozen("2"));
    let pack = engine.look("minecraft", &files).await.unwrap().pack.unwrap();
    assert_eq!((pack.title.as_str(), pack.version.as_str()), ("Zombis", ""));
    pc::instance(&disk.0, "v3.3", "47.4.0", &pc::dozen("1"));
    let found = engine.look("minecraft", &files).await.unwrap();
    let pack = found.pack.clone().unwrap();
    assert_eq!((pack.title.as_str(), pack.version.as_str(), found.mods), ("Zombis", "v3.3", 11));
    let id = installed(&engine, new("Zombis", NewWay::Import(found.into()))).await;
    let old = view(&engine, &id);
    assert_eq!(old.record.pack.as_ref().unwrap().version, "v3.3");
    assert_eq!((old.record.from_pack.len(), old.record.from_pack.contains("registro.jar")), (11, false));
    assert!(engine.update_addons(&id).await.unwrap_err().to_string().contains("modpack"));
    let root = engine.server_folder(&id).unwrap();
    // Uno que se metió a mano en la carpeta, sin que la ventana lo sepa todavía.
    let kites = ("mods/cometas.jar", pc::plain("forge", "cometas", "Cometas"));
    [&root, &files].iter().for_each(|dir| put(dir, kites.0, &kites.1));
    let before = photo(&root);
    let mods = |view: &ServerView| view.addons.iter().map(|a| (a.file.clone(), a.enabled)).collect::<BTreeMap<_, _>>();
    let all_old = mods(&old).into_iter().chain([("cometas.jar".to_string(), true)]).collect::<BTreeMap<_, _>>();

    // Lo que no es ese modpack no entra, y no se toca nada.
    let other = disk.0.join("otro.zip");
    std::fs::write(&other, pc::server_pack("1.0")).unwrap();
    let refused = engine.change_pack(&id, PackFrom::File(other)).await.unwrap_err().to_string();
    assert!(refused.contains("otro modpack") && refused.contains("0 de los 10"), "{refused}");
    // Y si falla a la mitad, todo vuelve a su sitio.
    let mut next: Vec<_> = pc::dozen("2").into_iter().filter(|(file, _)| file != "jaulas-1.jar").collect();
    next.push(("lunas.jar".into(), pc::plain("forge", "lunas", "Lunas")));
    pc::instance(&disk.0, "v3.4", "47.4.99", &next);
    let broken = engine.change_pack(&id, PackFrom::File(instance.clone())).await.unwrap_err();
    assert!(format!("{broken:#}").contains("Todo quedó como estaba"), "{broken:#}");
    assert_eq!(photo(&root), before);
    assert_eq!(view(&engine, &id).record.pack, old.record.pack);
    on(&engine, &id).await;
    off(&engine, &id).await;

    // Ahora sí: la instancia ya está al día y pide otra compilación de Forge.
    pc::instance(&disk.0, "v3.4", "47.4.10", &next);
    let change = engine.change_pack(&id, PackFrom::File(instance.clone())).await.unwrap();
    assert_eq!((change.version.as_str(), change.updated), ("v3.4", vec!["Armas".to_string()]));
    assert_eq!((change.added, change.removed), (vec!["Lunas".to_string()], vec!["Jaulas".to_string()]));
    assert_eq!((change.kept, change.waiting), (["Cometas", "Registro de bloques"].map(String::from).to_vec(), false));
    let now = view(&engine, &id);
    assert_eq!((now.record.loader.as_deref(), now.record.pack.as_ref().unwrap().version.as_str()), (Some("47.4.10"), "v3.4"));
    let here = mods(&now);
    assert_eq!((here.get("armas-2.jar"), here.get("armas-1.jar"), here.get("jaulas-1.jar")), (Some(&true), None, None));
    assert_eq!((here.get("registro.jar"), here.get("hornos-1.jar")), (Some(&true), Some(&false)), "lo del usuario sigue igual");
    assert_eq!(text(root.join("config/zombis.toml")), "version = v3.4\n");
    assert_eq!(text(root.join("mundo/level.dat")), "mundo de siempre");
    let before = now.record.before.as_ref().unwrap();
    assert!(before.version == "v3.3" && now.backups.iter().any(|b| b.file == before.copy));
    assert!(matches!(&now.events[0].what, What::PackChanged { version, .. } if version == "v3.4"));
    on(&engine, &id).await;
    assert_eq!(view(&engine, &id).backups.len(), now.backups.len(), "ese mundo ya estaba en la copia de antes");
    assert!(engine.undo_pack(&id, false).await.is_err(), "encendido no");
    off(&engine, &id).await;

    // Volver trae los mods y el mundo de entonces, y lo de ahora queda en una copia.
    put(&root, "mundo/level.dat", "mundo con lunas");
    let copies = view(&engine, &id).backups.len();
    let then = |view: &ServerView| view.record.pack_then(view.backups.last().unwrap().at).map(String::from);
    assert_eq!(then(&view(&engine, &id)).as_deref(), Some("v3.3"), "esa copia es de cuando llevaba otros mods");
    engine.undo_pack(&id, false).await.unwrap();
    let again = view(&engine, &id);
    assert_eq!((mods(&again), &again.record.pack, &again.record.loader), (all_old, &old.record.pack, &old.record.loader));
    assert_eq!(then(&again), None, "y ahora vuelve a llevar los mismos");
    assert_eq!(text(root.join("mundo/level.dat")), "mundo de siempre");
    assert_eq!((again.record.before.as_ref(), again.backups.len()), (None, copies + 1));
    assert_eq!(photo(&root.join("mods")), photo(&files.join("mods")));
    assert!(engine.undo_pack(&id, false).await.is_err(), "solo una vez");
    on(&engine, &id).await;
    off(&engine, &id).await;

    // Si al cambiar no había mundo, el que haya después es de la versión nueva:
    // al volver se aparta en una copia.
    std::fs::remove_dir_all(root.join("mundo")).unwrap();
    engine.change_pack(&id, PackFrom::File(instance.clone())).await.unwrap();
    put(&root, "mundo/level.dat", "mundo que empezó con la v3.4");
    let copies = view(&engine, &id).backups.len();
    engine.undo_pack(&id, false).await.unwrap();
    assert_eq!((root.join("mundo").exists(), view(&engine, &id).backups.len()), (false, copies + 1));
    assert_eq!(photo(&root.join("mods")), photo(&files.join("mods")));

    // Quien prefiera cuidar los mods uno a uno, puede.
    engine.leave_pack(&id).await.unwrap();
    assert_eq!(view(&engine, &id).record.pack, None);
    engine.shutdown().await;
    let later = Folder::new("al-dia-luego");
    photo(&home.0.join("servidores")).iter().for_each(|(file, body)| put(&later.0.join("servidores"), file, body));
    let places = Places { launchers: vec![disk.0.join("instances")], ..Places::default() };
    let engine = open_at(&later.0, &origin, places).await.unwrap();
    until(&engine, "los mods", |s| !s.servers[0].addons.is_empty()).await;
    engine.shutdown().await;
    assert_eq!(view(&engine, &id).record.pack, None, "y no se le vuelve a poner");
}

#[tokio::test(flavor = "multi_thread")]
async fn busca_mods_en_varios_sitios_y_cuenta_que_son() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("sitios"));
    let engine = open(&home.0, &origin).await.unwrap();
    let paper = installed(&engine, basic("Plugins")).await;
    let forge = installed(&engine, scratch("Mods", "forge", "26.3")).await;
    assert_eq!(engine.sites(&paper), [Provider::Modrinth, Provider::Hangar]);
    assert_eq!(engine.sites(&forge), [Provider::Modrinth]);

    let short = |all: &[Project]| all.iter().map(|p| (p.title.clone(), p.provider)).collect::<Vec<_>>();
    let all = engine.search_addons(&paper, &engine.sites(&paper), Query::of("")).await.unwrap();
    assert!(all.failed.is_empty());
    assert_eq!(all.found.iter().filter(|p| p.title == "Chunky").count(), 1, "el que está en dos sitios sale una vez");
    assert!(short(&all.found).contains(&("EssentialsX".into(), Provider::Hangar)));

    // Cada orden se pide con el nombre que le da cada sitio.
    let sites = engine.sites(&paper);
    let by = async |sort| engine.search_addons(&paper, &sites, Query { sort, ..Query::of("") }).await.unwrap();
    for sort in [Sort::Popularity, Sort::Downloads, Sort::Updated, Sort::Newest] {
        let other = by(sort).await;
        assert!(other.failed.is_empty() && other.found.len() == all.found.len(), "{sort:?}: {:?}", other.failed);
    }
    let most = by(Sort::Downloads).await.found;
    assert!(most.is_sorted_by_key(|p| std::cmp::Reverse(p.downloads)), "mezclados siguen en orden");
    assert_eq!(by(Sort::Newest).await.found[0].title, "Biblioteca común");

    let only = engine.search_addons(&paper, &[Provider::Hangar], Query::of("essentials")).await.unwrap().found;
    assert_eq!(engine.detail(&only[0]).await.unwrap().body[0], Block::Title("EssentialsX".into()));
    engine.add_addon(&paper, &only[0], None).await.unwrap();
    let voice = engine.search_addons(&paper, &[Provider::Modrinth], Query::of("voice")).await.unwrap().found.remove(0);
    let detail = engine.detail(&voice).await.unwrap();
    assert!(detail.body.contains(&Block::Title("Qué trae".into())), "{:?}", detail.body);
    assert!(detail.body.contains(&Block::Item("Voz por cercanía".into())), "{:?}", detail.body);
    assert_eq!(detail.links, [("Código", "https://github.com/alguien/voicechat".to_string())]);

    let create = engine.search_addons(&forge, &[Provider::Modrinth], Query::of("create")).await.unwrap().found.remove(0);
    let uploads = engine.uploads(&forge, &create).await.unwrap();
    assert_eq!(uploads.len(), 2);
    engine.add_addon(&forge, &create, Some(&uploads[1])).await.unwrap();
    let now = view(&engine, &forge);
    assert_eq!((now.addons[0].title(), now.addons[0].version()), ("Create", Some("1.0")));
    let fresh = engine.update_addons(&forge).await.unwrap();
    let file = || view(&engine, &forge).addons.iter().map(|a| a.file.clone()).collect::<Vec<_>>();
    assert_eq!((fresh, file()), (vec!["Create".to_string()], vec!["create-2.0.jar".to_string()]));
    // Y se puede volver a una versión anterior, sin dejar las dos.
    engine.switch_addon(&forge, "create-2.0.jar", &uploads[1]).await.unwrap();
    assert_eq!((file(), engine.unnamed(&forge)), (vec!["create-1.0.jar".to_string()], 0));

    // CurseForge se abre en el navegador, con el Minecraft del servidor puesto.
    let page = engine.curseforge(&forge, "just enough", Sort::Relevance).unwrap();
    assert!(page.starts_with("https://www.curseforge.com/minecraft/search?") && page.contains("&version=26.3&"), "{page}");
    assert!(engine.curseforge(&paper, "", Sort::Relevance).unwrap().contains("class=bukkit-plugins"));
}

#[tokio::test(flavor = "multi_thread")]
async fn reconoce_los_mods_que_llegan_a_descargas() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("llegan"));
    let (disk, down) = (Folder::new("llegan-prism"), Folder::new("llegan-bajados"));
    let places = Places { launchers: vec![pc::prism(&disk.0)], downloads: Some(down.0.clone()), ..Places::default() };
    let engine = open_at(&home.0, &origin, places).await.unwrap();
    let id = installed(&engine, scratch("Mods", "forge", "1.20.1")).await;
    let seen = async || {
        let all = engine.arrived_addons(&id).await.list;
        let one = |a: Arrival| match a.what {
            Arrived::Addon(info, old) => (info.name.clone().unwrap(), old),
            other => panic!("{other:?}"),
        };
        all.into_iter().map(one).collect::<Vec<_>>()
    };
    put(&down.0, "jei-1.0.jar", addon("jei", "1.0"));
    put(&down.0, "jei-1.0 (1).jar", addon("jei", "1.0"));
    put(&down.0, "plugin.jar", addon("chunky", "1.0"));
    put(&down.0, "otra-cosa.jar", origen::packed(&[("nada.txt", b"nada")]));
    let fabric = down.0.join("solo-fabric.jar");
    std::fs::write(&fabric, pc::plain("fabric", "modmenu", "Mod Menu")).unwrap();
    assert_eq!(seen().await, [("Just Enough Items (JEI)".to_string(), None)]);

    // Modrinth no lo conoce, y el launcher del usuario sí.
    engine.add_addon_file(&id, &down.0.join("jei-1.0.jar")).await.unwrap();
    let jei = view(&engine, &id).addons[0].record.clone().unwrap();
    assert_eq!((jei.provider, jei.page.as_str()), (Provider::CurseForge, "https://www.curseforge.com/projects/101"));
    assert!(seen().await.is_empty());

    // Otra versión ocupa el lugar de la que había.
    put(&down.0, "jei-2.0.jar", addon("jei", "2.0"));
    assert_eq!(seen().await, [("Just Enough Items (JEI)".to_string(), Some("jei-1.0.jar".to_string()))]);
    engine.add_addon_file(&id, &down.0.join("jei-2.0.jar")).await.unwrap();
    let files: Vec<String> = view(&engine, &id).addons.iter().map(|a| a.file.clone()).collect();
    assert_eq!(files, ["jei-2.0.jar"]);
    assert!(seen().await.is_empty(), "no ofrece volver al más viejo");

    let wrong = engine.add_addon_file(&id, &fabric).await.unwrap_err().to_string();
    assert_eq!(wrong, "Mod Menu es para Fabric, y este servidor usa Forge.");

    // Si a uno le falta otro, se sabe cuál.
    assert!(engine.lacking(&id).is_empty());
    let needy = "[[mods]]\nmodId=\"tren\"\ndisplayName=\"Trenes\"\n[[dependencies.tren]]\nmodId=\"railways\"\nmandatory=true\n";
    put(&down.0, "tren.jar", origen::packed(&[("META-INF/mods.toml", needy.as_bytes())]));
    engine.add_addon_file(&id, &down.0.join("tren.jar")).await.unwrap();
    assert_eq!(engine.lacking(&id), [("railways".to_string(), vec!["Trenes".to_string()])]);
    // No se sabe nada de su página: a quien entre se le dice que lo ponga.
    let told = view(&engine, &id);
    let told: Vec<&str> = told.addons.iter().filter(|a| a.for_friends()).map(|a| a.title()).collect();
    assert!(told.contains(&"Trenes"), "{told:?}");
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
    assert_eq!(engine.look_for_update(&program).await.unwrap(), None);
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
    let (origin, home, desk) = (Origin::start(0, Duration::ZERO).await, Folder::new("atajo"), Folder::new("escritorio"));
    std::fs::create_dir_all(&desk.0).unwrap();
    let places = Places { desktop: Some(desk.0.clone()), ..Places::default() };
    let engine = open_at(&home.0, &origin, places).await.unwrap();
    let id = installed(&engine, basic("¿Quién juega?")).await;
    if cfg!(windows) {
        let link = engine.shortcut(&id, &origen::fake_server()).unwrap();
        assert_eq!(link, desk.0.join("¿Quién juega.lnk"));
        // Si el nombre ya es de otro, ese no se pisa; el propio se renueva.
        put(&desk.0, "¿Quién juega.lnk", "de otro programa");
        for _ in 0..2 {
            let link = engine.shortcut(&id, &origen::fake_server()).unwrap();
            assert_eq!(link.file_name().unwrap().to_string_lossy(), "¿Quién juega (2).lnk");
        }
        assert_eq!(text(desk.0.join("¿Quién juega.lnk")), "de otro programa");
        assert!(home.0.join("servidores").join(&id).join("icono.ico").exists());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn se_abre_con_el_pc_solo_si_se_pide() {
    let (origin, home, start) = (Origin::start(0, Duration::ZERO).await, Folder::new("inicio"), Folder::new("inicio-pc"));
    std::fs::create_dir_all(&start.0).unwrap();
    let away = open(&home.0.join("sin"), &origin).await.unwrap();
    assert_eq!(away.opens_with_pc(), None, "sin esa carpeta no se ofrece");
    let places = Places { startup: Some(start.0.clone()), ..Places::default() };
    let engine = open_at(&home.0.join("con"), &origin, places).await.unwrap();
    assert_eq!(engine.opens_with_pc(), Some(false));
    let (old, now) = (start.0.join("viejo.exe"), origen::fake_server());
    engine.mend_startup(&now);
    assert_eq!(engine.opens_with_pc(), Some(false), "nadie lo pidió");
    #[cfg(windows)]
    {
        use motor::shortcut::{HIDDEN, read_link};
        // Windows puede devolver la misma ruta escrita de otra manera.
        let same = |a: &Path, b: &Path| a.canonicalize().unwrap() == b.canonicalize().unwrap();
        let link = start.0.join("bonfire.lnk");
        std::fs::write(&old, "").unwrap();
        engine.open_with_pc(true, &old).unwrap();
        assert_eq!(engine.opens_with_pc(), Some(true));
        // Con otra copia abierta, manda la que se eligió.
        engine.mend_startup(&now);
        let (target, words) = read_link(&link).unwrap();
        assert!(same(&target, &old) && words == HIDDEN, "{} {words}", target.display());
        // Si esa ya no está, la relevan.
        std::fs::remove_file(&old).unwrap();
        engine.mend_startup(&now);
        assert!(same(&read_link(&link).unwrap().0, &now));
    }
    engine.open_with_pc(false, &now).unwrap();
    engine.open_with_pc(false, &now).unwrap();
    assert_eq!(engine.opens_with_pc(), Some(false));
    let _ = old;
}
