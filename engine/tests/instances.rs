//! Servers as instances: bringing them in, setting them up with a modpack, copying them, exporting
//! them and adding mods from various sites.

mod common;

use common::origin::{self, FORGE, Origin, addon, pc, put};
use common::*;
use engine::art::{self, Flame, Icon};
use engine::backup::Reason;
use engine::profile::{Input, Value};
use engine::programs::Program;
use engine::providers::{Project, Provider, Query, Sort};
use engine::text::Block;
use engine::*;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};
use std::thread::ThreadId;
use std::time::Duration;

/// All the files with their content, to check that nobody touched them.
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
    until(engine, "it turns on", |s| s.servers.iter().any(|v| v.id == id && v.phase == Phase::On)).await;
    view(engine, id)
}

async fn off(engine: &Engine, id: &str) {
    engine.stop(id).await.unwrap();
    until(engine, "it turns off", |s| s.servers.iter().any(|v| v.id == id && v.phase == Phase::Off)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn brings_a_hand_made_server_and_turns_it_on_just_the_same() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("bring"), Folder::new("disk"));
    let files = origin::handmade(&disk.0);
    let before = photo(&files);
    let engine = open(&home.0, &origin).await.unwrap();

    // The server folder works and so does the one above it.
    for path in [&files, &disk.0] {
        let found = engine.look("minecraft", path).await.unwrap();
        assert_eq!((found.shape, found.name.as_str(), found.kind.as_str()), (Shape::Server, "Cursed walking", "forge"));
        assert_eq!((found.version.as_str(), found.loader.as_deref()), ("1.20.1", Some("47.4.0")));
        assert_eq!((found.memory, found.port, found.world.as_str(), found.mods), (Some(3072), Some(25565), "realm", 3));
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
    assert!(own.join("realm/region/r.0.0.mca").exists() && own.join("config/zombies.toml").exists());
    assert!(!own.join("logs").exists() && !own.join("realm/session.lock").exists());

    // Mods show up with their real name even if bonfire did not put them there.
    let all = [("Create", true), ("Homemade", true), ("Just Enough Items (JEI)", true), ("Sodium", false)];
    assert_eq!(names(&view(&engine, &id)), named(&all));
    // The Modrinth ones were already looked up on bringing it. The other two are not there, and it
    // is not asked again.
    assert_eq!((engine.unnamed(&id), engine.identify(&id).await.unwrap()), (0, 0));
    let now = view(&engine, &id);
    let sites: Vec<Option<Provider>> = now.addons.iter().map(|a| a.record.as_ref().map(|r| r.provider)).collect();
    assert_eq!(sites, [Some(Provider::Modrinth), None, None, Some(Provider::Modrinth)]);
    assert!(now.addons[0].date().is_some());
    assert!(engine.addon_picture(&id, "create-1.0.jar").unwrap().starts_with(b"\x89PNG"));

    engine.edit(&id, |r| r.port = port()).unwrap();
    let on = on(&engine, &id).await;
    let args = text(own.join("arguments.txt"));
    let args: Vec<&str> = args.lines().collect();
    assert!(args.contains(&"-Xmx3072M") && args.contains(&"-XX:+UseG1GC"), "{args:?}");
    assert_eq!(args[args.len() - 2..], [format!("@{FORGE}/{}", engine::loaders::ARGS_FILE).as_str(), "nogui"]);
    let _me = play(&on.address, "Steve").await;
    until(&engine, "Steve", |s| s.servers[0].players.iter().any(|p| p.name == "Steve" && p.who == Who::Owner)).await;
    let properties = text(own.join("server.properties"));
    for line in ["max-players=6", "motd=Zombies", "rcon.password=secret", "level-name=realm", "resource-pack-prompt=Hello"] {
        assert!(properties.lines().any(|l| l == line), "{line} is missing in\n{properties}");
    }
    off(&engine, &id).await;
    assert_eq!(photo(&files), before, "the original is not touched");

    // Forge announces it at home as long as it can be joined from there.
    let told = || text(own.join("defaultconfigs/forge-server.toml"));
    assert!(told().contains("advertiseDedicatedServerToLan = true"), "{}", told());
    engine.edit(&id, |r| r.lan = false).unwrap();
    self::on(&engine, &id).await;
    assert!(told().contains("advertiseDedicatedServerToLan = false"), "{}", told());
    off(&engine, &id).await;
}

/// People who run several servers sometimes keep the worlds apart. Playing there would be playing
/// with the original, and no backup would include it.
#[tokio::test(flavor = "multi_thread")]
async fn brings_inside_the_world_that_was_outside() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("outside"), Folder::new("outside-disk"));
    let files = origin::handmade(&disk.0);
    std::fs::create_dir_all(disk.0.join("worlds")).unwrap();
    std::fs::rename(files.join("realm"), disk.0.join("worlds/island")).unwrap();
    let away = text(files.join("server.properties")).replace("level-name=realm", "level-name=../worlds/island");
    put(&files, "server.properties", away);
    let before = photo(&disk.0);
    let engine = open(&home.0, &origin).await.unwrap();
    let found = engine.look("minecraft", &files).await.unwrap();
    assert_eq!((found.world.as_str(), found.has_world, found.away.is_some(), &found.lost), ("island", true, true, &None));
    let id = installed(&engine, new("Outside", NewWay::Import(Box::new(found)))).await;
    let own = engine.server_folder(&id).unwrap();
    assert_eq!(std::fs::read(own.join("island/region/r.0.0.mca")).unwrap(), [9; 5000]);
    let named = || text(own.join("server.properties")).lines().any(|l| l == "level-name=island");
    assert!(named(), "{}", text(own.join("server.properties")));
    on(&engine, &id).await;
    off(&engine, &id).await;
    assert!(named() && own.join("island/session.lock").exists(), "it was played in the one inside");
    assert!(!own.join("../worlds").exists());
    assert_eq!(photo(&disk.0), before, "the original is not touched");
    engine.backup(&id).await.unwrap();
    let copy = home.0.join("copias").join(&id).join(&view(&engine, &id).backups[0].file);
    assert_eq!(unpacked(&copy, "island/level.dat"), b"usual world");
}

/// Opening a world without one of its mods, whatever belonged to that mod disappears.
#[tokio::test(flavor = "multi_thread")]
async fn backs_up_before_opening_the_world_without_a_mod() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("no-mod"), Folder::new("no-mod-disk"));
    let engine = open(&home.0, &origin).await.unwrap();
    let found = engine.look("minecraft", &origin::handmade(&disk.0)).await.unwrap();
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
    // It was already opened without it, and putting it back removes nothing.
    turn().await;
    engine.enable_addon(&id, "jei-1.0.jar", true).unwrap();
    turn().await;
    assert_eq!(copies(), [Reason::Safety]);
    // With another version of the same mod nothing is lost either.
    let files = engine.server_folder(&id).unwrap();
    std::fs::remove_file(files.join("mods/jei-1.0.jar")).unwrap();
    put(&files, "mods/jei-1.1.jar", origin::addon("jei", "1.1"));
    turn().await;
    assert_eq!(copies(), [Reason::Safety]);

    // The later backup already held everything, but someone deleted it. And the world folder was
    // renamed by hand.
    engine.backup(&id).await.unwrap();
    let kept = home.0.join("copias").join(&id);
    std::fs::remove_file(kept.join(&view(&engine, &id).backups[0].file)).unwrap();
    std::fs::rename(files.join("realm"), files.join("island")).unwrap();
    let named = text(files.join("server.properties")).replace("level-name=realm", "level-name=island");
    put(&files, "server.properties", named);
    engine.enable_addon(&id, "jei-1.1.jar", false).unwrap();
    turn().await;
    assert_eq!(copies(), [Reason::Safety; 2]);
    assert_eq!(unpacked(&kept.join(&view(&engine, &id).backups[0].file), "island/level.dat"), b"usual world");

    // If it cannot be saved, it asks instead of opening it.
    engine.enable_addon(&id, "create-1.0.jar", false).unwrap();
    let world = held(&files.join("island/region/r.0.0.mca"));
    assert!(engine.start(&id).await.unwrap_err().is::<NotSaved>());
    assert!(matches!(view(&engine, &id).phase, Phase::Crashed(t) if t.unsaved && t.help.contains("island/region/r.0.0.mca")));
    drop(world);
    engine.start_unsaved(&id).await.unwrap();
    until(&engine, "it turns on all the same", |s| s.servers.iter().any(|v| v.id == id && v.phase == Phase::On)).await;
    off(&engine, &id).await;
    assert_eq!(copies(), [Reason::Safety; 2]);
}

#[tokio::test(flavor = "multi_thread")]
async fn copies_groups_exports_and_brings_back() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("export"), Folder::new("exported"));
    let files = origin::handmade(&disk.0);
    let engine = open(&home.0, &origin).await.unwrap();
    let found = engine.look("minecraft", &files).await.unwrap();
    let id = installed(&engine, new("Zombies", NewWay::Import(Box::new(found)))).await;
    engine.set_picture(&id, &art::png(&art::icon(&Icon::Drawing("house".into()), Flame::Soul, None)).unwrap()).unwrap();
    engine.set_group(&id, " With   friends ").unwrap();
    engine.rename(&id, "Night zombies").unwrap();
    assert!(engine.rename(&id, " ").is_err() && engine.set_icon(&id, Icon::Picture(1)).is_err());
    engine.invite(&id, "Ana").await.unwrap();
    put(&engine.server_folder(&id).unwrap(), "ops.json", r#"[{ "uuid": "0-2", "name": "Luis" }]"#);
    let server = view(&engine, &id);
    assert_eq!(
        (server.record.name.as_str(), server.record.group.as_str(), server.id.as_str()),
        ("Night zombies", "With friends", "zombies")
    );

    // The copy takes no friends and, without a world, starts a new one.
    for (name, world) in [("Copy", true), ("Without world", false)] {
        let copy = engine.duplicate(&id, name, world).unwrap();
        let now = ready(&engine, &copy).await;
        assert!(now.friends.is_empty() && now.record.friends.is_empty());
        assert_ne!(now.record.port, view(&engine, &id).record.port);
        assert_eq!((now.record.group.as_str(), &now.events[0].what), ("With friends", &What::CopiedFrom("Night zombies".into())));
        assert_eq!(engine.icon(&copy).unwrap(), engine.icon(&id).unwrap());
        let folder = engine.server_folder(&copy).unwrap();
        assert_eq!((folder.join("realm/level.dat").exists(), folder.join("mods/jei-1.0.jar").exists()), (world, true));
        // Who can join is up to the game; who is in charge, up to each one's friends.
        assert_eq!((folder.join("whitelist.json").exists(), folder.join("ops.json").exists()), (true, false));
    }
    // With different capitalization it is the same group, and the whole group is renamed.
    engine.set_group(&id, "with FRIENDS").unwrap();
    assert_eq!(view(&engine, &id).record.group, "With friends");
    engine.rename_group("with friends", "The usual ones").unwrap();
    assert!(engine.snapshot().servers.iter().all(|s| s.record.group == "The usual ones"));

    // Before overwriting a template it is possible to know which one.
    assert_eq!(engine.template_named(&id, "With everything"), None);
    engine.save_template(&id, "With everything").unwrap();
    assert_eq!(engine.template_named(&id, "with  EVERYTHING!").as_deref(), Some("With everything"));
    engine.fold("The usual ones", true).unwrap();
    assert!(engine.prefs().folded.contains("The usual ones"));

    let to = disk.0.join("Zombies.zip");
    engine.export(&id, &to, true).await.unwrap();
    let raw = std::fs::read(&to).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(raw)).unwrap();
    let inside: Vec<String> = zip.file_names().map(|n| n.unwrap().to_string()).collect();
    for wanted in ["bonfire.json", "icono.png", "servidor/realm/level.dat", "servidor/mods/jei-1.0.jar"] {
        assert!(inside.iter().any(|n| n == wanted), "{wanted} is missing in {inside:?}");
    }
    assert!(
        !inside.iter().any(|n| n.contains("libraries") || n.contains("session.lock") || n.ends_with("server.jar")),
        "{inside:?}"
    );
    assert!(!inside.iter().any(|n| n.ends_with("ops.json") || n.ends_with("whitelist.json")), "{inside:?}");
    let mut read = |name: &str| std::io::read_to_string(zip.by_name(name).unwrap()).unwrap();
    let (record, properties) = (read("bonfire.json"), read("servidor/server.properties"));
    assert!(!record.contains("Ana") && !record.contains("java17") && !record.contains("secret"), "{record}");
    assert!(properties.lines().any(|l| l == "rcon.password=") && !properties.contains("secret"), "{properties}");

    // On another PC the terms have to be accepted, and Forge is set up again.
    let away = Folder::new("exports-other");
    let other = open(&away.0, &origin).await.unwrap();
    let found = other.look("minecraft", &to).await.unwrap();
    assert_eq!((found.shape, found.name.as_str(), found.accepted), (Shape::Export, "Night zombies", false));
    let import = |terms| NewServer { terms, ..new("Zombies", NewWay::Import(Box::new(found.clone()))) };
    assert!(other.create(import(false)).is_err());
    let there = installed(&other, import(true)).await;
    assert!(other.server_folder(&there).unwrap().join(FORGE).join(engine::loaders::ARGS_FILE).exists());
    assert_eq!(other.icon(&there).unwrap(), engine.icon(&id).unwrap());
    on(&other, &there).await;
    off(&other, &there).await;

    // The previous ones carried who was in charge on them, and nobody from there is in charge here.
    put(&disk.0, "old/bonfire.json", unpacked(&to, "bonfire.json"));
    for file in ["ops.json", "whitelist.json", "usernamecache.json", "realm/level.dat", "server.properties"] {
        put(&disk.0, &format!("old/servidor/{file}"), if file.ends_with("json") { "[]" } else { "level-name=realm" });
    }
    let found = other.look("minecraft", &disk.0.join("old")).await.unwrap();
    assert_eq!((found.shape, found.has_world), (Shape::Export, true));
    let there = installed(&other, new("Old", NewWay::Import(Box::new(found)))).await;
    let files = other.server_folder(&there).unwrap();
    assert!(files.join("realm/level.dat").exists());
    for file in ["ops.json", "whitelist.json", "usernamecache.json"] {
        assert!(!files.join(file).exists(), "{file}");
    }
    // Neither do those written in another way, which Windows opens just the same.
    let card = unpacked(&to, "bonfire.json");
    let odd: [(&str, &[u8]); 6] = [
        ("bonfire.json", &card),
        ("servidor/server.properties", b"level-name=realm"),
        ("servidor/Ops.json", b"[]"),
        ("servidor/whitelist.json/.", b"[]"),
        ("servidor/OPS.txt", b"Luis"),
        ("servidor/config/ops.json", b"of a mod"),
    ];
    put(&disk.0, "odd.zip", origin::packed(&odd));
    let found = other.look("minecraft", &disk.0.join("odd.zip")).await.unwrap();
    let there = installed(&other, new("Odd", NewWay::Import(Box::new(found)))).await;
    let files = other.server_folder(&there).unwrap();
    let loose: Vec<_> =
        std::fs::read_dir(&files).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_lowercase()).collect();
    assert!(!loose.iter().any(|name| ["ops.json", "whitelist.json", "ops.txt"].contains(&name.as_str())), "{loose:?}");
    assert!(files.join("config/ops.json").exists() && files.join("server.properties").exists());
}

/// Whoever deletes the server afterwards would find out on the other PC.
#[tokio::test(flavor = "multi_thread")]
async fn an_export_with_the_world_does_not_go_without_it() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("export-world"), Folder::new("no-world"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Worlds")).await;
    let files = engine.server_folder(&id).unwrap();
    std::fs::create_dir_all(&disk.0).unwrap();
    let to = disk.0.join("Worlds.zip");
    // The export leaves out the first two, and an import the others.
    for folder in ["cache", "versions", "backups", "simplebackups"] {
        engine.set_property(&id, "level-name", Value::Text(folder.into())).unwrap();
        // One that has no world yet has nothing to lose.
        engine.export(&id, &to, true).await.unwrap();
        std::fs::remove_file(&to).unwrap();
        put(&files, &format!("{folder}/level.dat"), "realm");
        let error = explain(&engine.export(&id, &to, true).await.unwrap_err());
        assert!(error.contains(&format!("its folder is called “{folder}”. Change its name")), "{error}");
        assert_eq!(std::fs::read_dir(&disk.0).unwrap().count(), 0, "leaves nothing half done");
        // Without the world, that is what was asked for.
        engine.export(&id, &to, false).await.unwrap();
        std::fs::remove_file(&to).unwrap();
    }
    // With any other name it goes, and it arrives.
    engine.set_property(&id, "level-name", Value::Text("backups of mine".into())).unwrap();
    put(&files, "backups of mine/level.dat", "realm");
    engine.export(&id, &to, true).await.unwrap();
    assert_eq!(unpacked(&to, "servidor/backups of mine/level.dat"), b"realm");
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sets_up_a_modrinth_modpack_and_one_arriving_in_downloads() {
    let (origin, home, down) = (Origin::start(0, Duration::ZERO).await, Folder::new("packs"), Folder::new("descargas"));
    let places = Places { downloads: Some(down.0.clone()), ..Places::default() };
    let engine = open_at(&home.0, &origin, places).await.unwrap();

    // On Modrinth each mod is downloaded from its page, and the player-side ones are not needed.
    let project = engine.search_packs("minecraft", Provider::Modrinth, Query::of("adventure")).await.unwrap().remove(0);
    let upload = engine.pack_uploads(&project).await.unwrap().remove(0);
    let id = installed(&engine, new("Walk", NewWay::Pack { project, upload })).await;
    let now = view(&engine, &id);
    assert_eq!(
        (now.record.kind.as_str(), now.record.version.as_str(), now.record.loader.as_deref()),
        ("fabric", "26.3", Some("0.20.1"))
    );
    assert_eq!(names(&now), named(&[("Create", true), ("Lithium", true)]));
    let files = engine.server_folder(&id).unwrap();
    assert_eq!((text(files.join("config/create.toml")).as_str(), files.join("options.txt").exists()), ("trenes = true\n", false));
    // Whoever made it does not decide who joins nor who is in charge here.
    for file in ["ops.json", "whitelist.json", "banned-ips.json", "ops.txt"] {
        assert!(!files.join(file).exists(), "{file}");
    }
    assert!(engine.update(&id, "26.4.1").await.unwrap_err().to_string().contains("modpack"));
    assert!(engine.update_addons(&id).await.is_err());
    let left: Vec<_> =
        std::fs::read_dir(home.0.join("descargas")).into_iter().flatten().flatten().map(|e| e.file_name()).collect();
    assert!(left.is_empty(), "no downloads are left: {left:?}");

    // The user downloads the CurseForge ones with their browser, and they are recognized here.
    let outside = engine.search_packs("minecraft", Provider::CurseForge, Query::of("")).await.unwrap_err();
    assert!(outside.to_string().contains("its page"), "{outside}");
    assert_eq!(engine.arrivals("minecraft").await, Arrivals::default());
    put(&down.0, "photos.zip", origin::packed(&[("beach.jpg", b"a photo")]));
    put(&down.0, "Cursed Walking v3.3.zip", pc::client_pack());
    put(&down.0, "server-pack.zip.crdownload", "half done");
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
    let id = installed(&engine, new("Zombies", NewWay::Import(found))).await;
    let now = view(&engine, &id);
    assert_eq!(
        (now.record.kind.as_str(), now.record.version.as_str(), now.record.loader.as_deref()),
        ("forge", "1.20.1", Some("47.4.0"))
    );
    assert_eq!(names(&now), named(&[("Create", true), ("Just Enough Items (JEI)", true)]));
    let files = engine.server_folder(&id).unwrap();
    assert!(files.join("config/zombies.toml").exists() && files.join(FORGE).exists());
    assert_eq!(text(files.join("eula.txt")).trim(), "eula=true");
    assert!(down.0.join("server-pack.zip").exists(), "what was downloaded still belongs to the user");
    on(&engine, &id).await;
    off(&engine, &id).await;
    engine.shutdown().await;
}

/// The new version of a modpack may carry the lists of whoever made it, also the ones from before
/// 1.7.6, which Minecraft still reads.
#[tokio::test(flavor = "multi_thread")]
async fn updating_a_modpack_does_not_bring_its_operators() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("operators"), Folder::new("operators-pc"));
    let engine = open(&home.0, &origin).await.unwrap();
    let (first, next) = (disk.0.join("first.zip"), disk.0.join("next.zip"));
    put(&disk.0, "first.zip", pc::server_pack("1.0"));
    let found = engine.look("minecraft", &first).await.unwrap();
    let id = installed(&engine, new("Zombies", NewWay::Import(found.into()))).await;
    let root = engine.server_folder(&id).unwrap();

    let (create, jei) = (addon("create", "2.0"), addon("jei", "1.0"));
    let files: [(&str, &[u8]); 7] = [
        ("forge-auto-install.txt", b"minecraftVersion=1.20.1\nloaderType=Forge\nloaderVersion=47.4.0\n"),
        ("mods/create-2.0.jar", &create),
        ("mods/jei-1.0.jar", &jei),
        ("notes.txt", b"what is new"),
        ("ops.json", b"[{\"uuid\":\"00000000-0000-0000-0000-000000000001\",\"name\":\"Stranger\",\"level\":4}]"),
        ("OPS.txt", b"Stranger\n"),
        ("white-list.txt", b"Stranger\n"),
    ];
    put(&disk.0, "next.zip", origin::packed(&files));
    engine.change_pack(&id, PackFrom::File(next)).await.unwrap();
    assert!(root.join("mods/create-2.0.jar").exists() && root.join("notes.txt").exists(), "the rest does come");
    let brought = |file: &&str| std::fs::read_to_string(root.join(file)).is_ok_and(|text| text.contains("Stranger"));
    assert_eq!(["ops.json", "ops.txt", "OPS.txt", "white-list.txt"].iter().find(|file| brought(file)), None);
    engine.shutdown().await;
}

/// The threads that looked for the folders of the launchers.
static LOOKED: Mutex<Vec<ThreadId>> = Mutex::new(vec![]);

fn looked() -> Vec<PathBuf> {
    LOOKED.lock().unwrap().push(std::thread::current().id());
    vec![]
}

/// Those folders may be on a disk that is asleep or on another PC that is off, and just asking
/// whether they are there takes a while. Here, as in the window, a single thread does everything
/// that is not sent elsewhere.
#[tokio::test]
async fn the_window_does_not_wait_for_the_folders_of_the_launchers() {
    let (origin, home, down) = (Origin::start(0, Duration::ZERO).await, Folder::new("looked"), Folder::new("looked-down"));
    let places = Places { downloads: Some(down.0.clone()), installed: Some(looked), ..Places::default() };
    let engine = open_at(&home.0, &origin, places).await.unwrap();
    let mut waited = vec![];
    let mut after = |what: &'static str| {
        let threads = std::mem::take(&mut *LOOKED.lock().unwrap());
        waited.extend(threads.contains(&std::thread::current().id()).then_some(what));
        threads.len()
    };
    put(&down.0, "server-pack.zip", pc::server_pack("1.0"));
    put(&down.0, "photos.zip", origin::packed(&[("beach.jpg", b"a photo")]));
    let found = engine.arrivals("minecraft").await.list.remove(0);
    assert_eq!(after("downloads"), 1);
    // The page asks all the time, and that would not even let the disk sleep.
    assert_eq!(engine.arrivals("minecraft").await.list.len(), 1);
    engine.arrived_worlds("minecraft").await;
    assert_eq!(after("the same downloads"), 0);
    engine.look("minecraft", &found.path).await.unwrap();
    assert_eq!(after("a file"), 1);
    engine.instances("minecraft").await;
    engine.worlds("minecraft").await;
    engine.nearby("minecraft").await;
    assert_eq!(after("the lists"), 3);
    let Arrived::Server(found) = found.what else { panic!("it is a server") };
    let id = installed(&engine, new("Zombies", NewWay::Import(found))).await;
    assert!(after("setting it up") > 0);
    on(&engine, &id).await;
    engine.ways(&Whose::Own(id)).await.unwrap();
    assert_eq!(after("playing"), 1);
    assert!(waited.is_empty(), "the window waited for: {waited:?}");
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn makes_a_server_from_another_launchers_instance() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("instance"), Folder::new("prism"));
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
    // A world newer than that Minecraft could not be opened.
    assert_eq!(found.saves.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["The shelter"]);
    // The game folder and the instance folder are the same.
    let inner = engine.look("minecraft", &found.path.join("minecraft")).await.unwrap();
    assert_eq!(inner.path, found.path);

    found.follow = Some(found.saves[0].folder.clone());
    assert!(engine.create(NewServer { terms: false, ..new("Zombies", NewWay::Import(found.clone().into())) }).is_err());
    let id = installed(&engine, new("Zombies", NewWay::Import(found.into()))).await;
    let now = view(&engine, &id);
    let pack = now.record.pack.clone().unwrap();
    assert_eq!(
        (pack.provider, pack.title.as_str(), pack.version.as_str()),
        (Provider::CurseForge, "Cursed Walking", "v3.3 (patch)")
    );
    assert_eq!(now.record.icon, Icon::Picture(1));
    // With the name the launcher gave them, and what is only for playing turned off.
    let expected = [
        ("Create", true),
        ("Dynamic Lights", false),
        ("Just Enough Items (JEI)", true),
        ("Sodium", false),
        ("Turned off by the user", false),
    ];
    assert_eq!(names(&now), named(&expected));
    let of = |title: &str| now.addons.iter().find(|a| a.title() == title).unwrap().record.clone().unwrap();
    assert!(of("Sodium").for_players && of("Dynamic Lights").for_players && !of("Create").for_players);
    assert!(of("Create").friends && !of("Sodium").friends);
    let jei = of("Just Enough Items (JEI)");
    assert_eq!((jei.provider, jei.page.as_str()), (Provider::CurseForge, "https://www.curseforge.com/projects/101"));
    let files = engine.server_folder(&id).unwrap();
    for here in ["config/zombies.toml", "tacz/weapons.json", FORGE, "world/region/r.0.0.mca"] {
        assert!(files.join(here).exists(), "{here} is missing");
    }
    for own in ["options.txt", "resourcepacks", "logs", "XaeroWaypoints", "mod_data", "mods/.index", "saves"] {
        assert!(!files.join(own).exists(), "extra {own}");
    }
    assert_eq!(now.record.settings.get("conservar"), Some(&Value::Bool(true)), "{:?}", now.record.settings);
    on(&engine, &id).await;
    off(&engine, &id).await;
    // The CurseForge ones are not updated by themselves, and that is fine.
    assert!(engine.update_addons(&id).await.is_err(), "the modpack chooses them");
    assert_eq!(photo(&disk.0), before, "the instance is not touched");
    engine.shutdown().await;
}

static LAUNCHERS: OnceLock<PathBuf> = OnceLock::new();

/// The same launcher installed in two ways, as happens on Linux.
fn two_prisms() -> Vec<Program> {
    let Some(root) = LAUNCHERS.get() else { return vec![] };
    let one = |name: &str, flatpak: Option<&str>, folder: &str| Program {
        name: name.into(),
        path: Some(root.join(folder).join("prismlauncher.exe")),
        flatpak: flatpak.map(String::from),
        ..Program::default()
    };
    vec![one("Prism Launcher", None, "usual"), one("Prism Launcher", Some("org.prismlauncher.PrismLauncher"), "apart")]
}

/// A server from a while ago with the modpack played on this PC.
#[tokio::test(flavor = "multi_thread")]
async fn prepares_the_mods_for_a_friends_launcher() {
    let (origin, home, away) = (Origin::start(0, Duration::ZERO).await, Folder::new("package"), Folder::new("package-friend"));
    let disk = Folder::new("package-disk");
    let files = origin::handmade(&disk.0);
    // One that does nothing on the player's PC.
    put(&files, "mods/lithium-1.0.jar", addon("lithium", "1.0"));
    for folder in ["usual", "apart"] {
        std::fs::create_dir_all(disk.0.join(folder)).unwrap();
        std::fs::copy(origin::fake_server(), disk.0.join(folder).join("prismlauncher.exe")).unwrap();
    }
    LAUNCHERS.set(disk.0.clone()).unwrap();
    let engine = open_at(&home.0, &origin, Places { programs: Some(two_prisms), ..Places::default() }).await.unwrap();
    let found = engine.look("minecraft", &files).await.unwrap();
    let id = installed(&engine, new("Zombies: what now?", NewWay::Import(Box::new(found)))).await;
    let code = engine.invite(&id, "Ana").await.unwrap();
    let friend = open(&away.0, &origin).await.unwrap();
    let guest = friend.join_at(&code, engine.host_addr(&id)).unwrap();
    let told = until(&friend, "the news", |s| s.guests.first().is_some_and(|g| g.news.is_some())).await.guests.remove(0);

    let kit = friend.guest_kit(guest).await.unwrap();
    assert_eq!(kit.path, away.0.join("paquetes").join("Zombies what now.mrpack"));
    assert_eq!((kit.mods, kit.missing), (vec!["Create".to_string()], 2));
    assert_eq!(kit.others, ["Homemade", "Just Enough Items (JEI)"]);
    // It is read like any other Modrinth modpack.
    let read = friend.look("minecraft", &kit.path).await.unwrap();
    assert_eq!((read.shape, read.name.as_str(), read.kind.as_str()), (Shape::Pack, "Zombies: what now?", "forge"));
    assert_eq!((read.version.as_str(), read.loader.as_deref(), read.mods), ("1.20.1", Some("47.4.0"), 1));
    // And it already has the server added in Multiplayer, each with its address.
    let list = unpacked(&kit.path, "overrides/servers.dat");
    assert!(list.ends_with(&[told.address.unwrap().as_bytes(), &[0, 0]].concat()));
    let own = engine.kit(&id).await.unwrap();
    assert!(unpacked(&own.path, "overrides/servers.dat").ends_with(&[view(&engine, &id).address.as_bytes(), &[0, 0]].concat()));
    let index: serde_json::Value = serde_json::from_slice(&unpacked(&own.path, "modrinth.index.json")).unwrap();
    let (create, one) = (addon("create", "1.0"), &index["files"][0]);
    assert_eq!((one["path"].as_str(), one["fileSize"].as_u64()), (Some("mods/create-1.0.jar"), Some(create.len() as u64)));
    assert_eq!(one["hashes"]["sha1"].as_str().map(str::len), Some(40));
    // With two launchers called the same, the chosen one is the one that opens.
    let ids: Vec<&str> = own.launchers.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["Prism Launcher", "org.prismlauncher.PrismLauncher"]);
    engine.install_kit(&own, ids[1]).await.unwrap();
    assert_eq!(opened(&disk.0.join("apart")).await, format!("--import|{}.", own.path.display()));
    assert!(!disk.0.join("usual/opened.txt").exists());
    assert!(engine.install_kit(&own, "Another one").await.is_err());

    // A plugin server is joined with plain Minecraft.
    let plain = installed(&engine, basic("Island")).await;
    assert!(engine.has_kit(&id) && !engine.has_kit(&plain));
    assert!(engine.kit(&plain).await.unwrap_err().to_string().contains("has no mods"));
    friend.shutdown().await;
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn updates_a_modpack_keeping_the_world_and_can_go_back() {
    let (origin, home, disk) = (Origin::start(0, Duration::ZERO).await, Folder::new("up-to-date"), Folder::new("up-to-date-pc"));
    let files = origin::handmade(&disk.0.join("servidores"));
    std::fs::remove_dir_all(files.join("mods")).unwrap();
    let mine = ("registry.jar".to_string(), pc::plain("forge", "registry", "Block registry"));
    for (file, body) in pc::dozen("1").iter().chain([&mine]) {
        put(&files, &format!("mods/{file}"), body);
    }
    std::fs::rename(files.join("mods/furnaces-1.jar"), files.join("mods/furnaces-1.jar.disabled")).unwrap();
    let instance = pc::instance(&disk.0, "v3.3", "47.4.0", &pc::dozen("1"));
    let places = Places { launchers: vec![disk.0.join("instances")], ..Places::default() };
    let engine = open_at(&home.0, &origin, places).await.unwrap();

    // It is known which modpack it is because it is played on this PC. If it is already another
    // version there, the modpack is known but not which one the server has.
    pc::instance(&disk.0, "v3.4", "47.4.0", &pc::dozen("2"));
    let pack = engine.look("minecraft", &files).await.unwrap().pack.unwrap();
    assert_eq!((pack.title.as_str(), pack.version.as_str()), ("Zombies", ""));
    pc::instance(&disk.0, "v3.3", "47.4.0", &pc::dozen("1"));
    let found = engine.look("minecraft", &files).await.unwrap();
    let pack = found.pack.clone().unwrap();
    assert_eq!((pack.title.as_str(), pack.version.as_str(), found.mods), ("Zombies", "v3.3", 11));
    let id = installed(&engine, new("Zombies", NewWay::Import(found.into()))).await;
    let old = view(&engine, &id);
    assert_eq!(old.record.pack.as_ref().unwrap().version, "v3.3");
    assert_eq!((old.record.from_pack.len(), old.record.from_pack.contains("registry.jar")), (11, false));
    assert!(engine.update_addons(&id).await.unwrap_err().to_string().contains("modpack"));
    let root = engine.server_folder(&id).unwrap();
    // One added to the folder by hand, without the window knowing yet.
    let kites = ("mods/kites.jar", pc::plain("forge", "kites", "Kites"));
    [&root, &files].iter().for_each(|dir| put(dir, kites.0, &kites.1));
    let before = photo(&root);
    let mods = |view: &ServerView| view.addons.iter().map(|a| (a.file.clone(), a.enabled)).collect::<BTreeMap<_, _>>();
    let all_old = mods(&old).into_iter().chain([("kites.jar".to_string(), true)]).collect::<BTreeMap<_, _>>();

    // What is not that modpack does not get in, and nothing is touched.
    let other = disk.0.join("another.zip");
    std::fs::write(&other, pc::server_pack("1.0")).unwrap();
    let refused = engine.change_pack(&id, PackFrom::File(other)).await.unwrap_err().to_string();
    assert!(refused.contains("another modpack") && refused.contains("0 of the 10"), "{refused}");
    // And if it fails halfway, everything goes back to its place.
    let mut next: Vec<_> = pc::dozen("2").into_iter().filter(|(file, _)| file != "cages-1.jar").collect();
    next.push(("moons.jar".into(), pc::plain("forge", "moons", "Moons")));
    pc::instance(&disk.0, "v3.4", "47.4.99", &next);
    let broken = engine.change_pack(&id, PackFrom::File(instance.clone())).await.unwrap_err();
    assert!(format!("{broken:#}").contains("Everything stayed as it was"), "{broken:#}");
    assert_eq!(photo(&root), before);
    assert_eq!(view(&engine, &id).record.pack, old.record.pack);
    on(&engine, &id).await;
    off(&engine, &id).await;

    // Now it is: the instance is up to date and asks for another Forge build.
    pc::instance(&disk.0, "v3.4", "47.4.10", &next);
    let change = engine.change_pack(&id, PackFrom::File(instance.clone())).await.unwrap();
    assert_eq!((change.version.as_str(), change.updated), ("v3.4", vec!["Weapons".to_string()]));
    assert_eq!((change.added, change.removed), (vec!["Moons".to_string()], vec!["Cages".to_string()]));
    assert_eq!((change.kept, change.waiting), (["Block registry", "Kites"].map(String::from).to_vec(), false));
    let now = view(&engine, &id);
    assert_eq!((now.record.loader.as_deref(), now.record.pack.as_ref().unwrap().version.as_str()), (Some("47.4.10"), "v3.4"));
    let here = mods(&now);
    assert_eq!((here.get("weapons-2.jar"), here.get("weapons-1.jar"), here.get("cages-1.jar")), (Some(&true), None, None));
    assert_eq!(
        (here.get("registry.jar"), here.get("furnaces-1.jar")),
        (Some(&true), Some(&false)),
        "what is the user's stays the same"
    );
    assert_eq!(text(root.join("config/zombies.toml")), "version = v3.4\n");
    assert_eq!(text(root.join("realm/level.dat")), "usual world");
    let before = now.record.before.as_ref().unwrap();
    assert!(before.version == "v3.3" && now.backups.iter().any(|b| b.file == before.copy));
    assert!(matches!(&now.events[0].what, What::PackChanged { version, .. } if version == "v3.4"));
    on(&engine, &id).await;
    assert_eq!(view(&engine, &id).backups.len(), now.backups.len(), "that world was already in the previous backup");
    assert!(engine.undo_pack(&id, false).await.is_err(), "not while it is on");
    off(&engine, &id).await;

    // Going back brings the mods and the world from then, and the current one is kept in a backup.
    put(&root, "realm/level.dat", "world with moons");
    let copies = view(&engine, &id).backups.len();
    let then = |view: &ServerView| view.record.pack_then(view.backups.last().unwrap().at).map(String::from);
    assert_eq!(then(&view(&engine, &id)).as_deref(), Some("v3.3"), "that backup is from when it had other mods");
    engine.undo_pack(&id, false).await.unwrap();
    let again = view(&engine, &id);
    assert_eq!((mods(&again), &again.record.pack, &again.record.loader), (all_old, &old.record.pack, &old.record.loader));
    assert_eq!(then(&again), None, "and now it has the same ones again");
    assert_eq!(text(root.join("realm/level.dat")), "usual world");
    assert_eq!((again.record.before.as_ref(), again.backups.len()), (None, copies + 1));
    assert_eq!(photo(&root.join("mods")), photo(&files.join("mods")));
    assert!(engine.undo_pack(&id, false).await.is_err(), "only once");
    on(&engine, &id).await;
    off(&engine, &id).await;

    // If there was no world when changing, any later one is from the new version: on going back it
    // is set aside in a backup.
    std::fs::remove_dir_all(root.join("realm")).unwrap();
    engine.change_pack(&id, PackFrom::File(instance.clone())).await.unwrap();
    put(&root, "realm/level.dat", "world that started with v3.4");
    let copies = view(&engine, &id).backups.len();
    engine.undo_pack(&id, false).await.unwrap();
    assert_eq!((root.join("realm").exists(), view(&engine, &id).backups.len()), (false, copies + 1));
    assert_eq!(photo(&root.join("mods")), photo(&files.join("mods")));

    // Whoever prefers to look after the mods one by one can.
    engine.leave_pack(&id).await.unwrap();
    assert_eq!(view(&engine, &id).record.pack, None);
    engine.shutdown().await;
    let later = Folder::new("up-to-date-later");
    photo(&home.0.join("servidores")).iter().for_each(|(file, body)| put(&later.0.join("servidores"), file, body));
    let places = Places { launchers: vec![disk.0.join("instances")], ..Places::default() };
    let engine = open_at(&later.0, &origin, places).await.unwrap();
    until(&engine, "the mods", |s| !s.servers[0].addons.is_empty()).await;
    engine.shutdown().await;
    assert_eq!(view(&engine, &id).record.pack, None, "and it is not added again");
}

#[tokio::test(flavor = "multi_thread")]
async fn searches_mods_on_several_sites_and_says_what_they_are() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("sites"));
    let engine = open(&home.0, &origin).await.unwrap();
    let paper = installed(&engine, basic("Plugins")).await;
    let forge = installed(&engine, scratch("Mods", "forge", "26.3")).await;
    assert_eq!(engine.sites(&paper), [Provider::Modrinth, Provider::Hangar]);
    assert_eq!(engine.sites(&forge), [Provider::Modrinth]);

    let short = |all: &[Project]| all.iter().map(|p| (p.title.clone(), p.provider)).collect::<Vec<_>>();
    let all = engine.search_addons(&paper, &engine.sites(&paper), Query::of("")).await.unwrap();
    assert!(all.failed.is_empty());
    assert_eq!(all.found.iter().filter(|p| p.title == "Chunky").count(), 1, "the one that is in two places comes up once");
    assert!(short(&all.found).contains(&("EssentialsX".into(), Provider::Hangar)));

    // Each order is requested by the name each site gives it.
    let sites = engine.sites(&paper);
    let by = async |sort| engine.search_addons(&paper, &sites, Query { sort, ..Query::of("") }).await.unwrap();
    for sort in [Sort::Popularity, Sort::Downloads, Sort::Updated, Sort::Newest] {
        let other = by(sort).await;
        assert!(other.failed.is_empty() && other.found.len() == all.found.len(), "{sort:?}: {:?}", other.failed);
    }
    let most = by(Sort::Downloads).await.found;
    assert!(most.is_sorted_by_key(|p| std::cmp::Reverse(p.downloads)), "mixed, they stay in order");
    assert_eq!(by(Sort::Newest).await.found[0].title, "Common library");

    let only = engine.search_addons(&paper, &[Provider::Hangar], Query::of("essentials")).await.unwrap().found;
    assert_eq!(engine.detail(&only[0]).await.unwrap().body[0], Block::Title("EssentialsX".into()));
    engine.add_addon(&paper, &only[0], None).await.unwrap();
    let voice = engine.search_addons(&paper, &[Provider::Modrinth], Query::of("voice")).await.unwrap().found.remove(0);
    let detail = engine.detail(&voice).await.unwrap();
    assert!(detail.body.contains(&Block::Title("What it brings".into())), "{:?}", detail.body);
    assert!(detail.body.contains(&Block::Item("Proximity voice".into())), "{:?}", detail.body);
    assert_eq!(detail.links, [("Code", "https://github.com/someone/voicechat".to_string())]);

    let create = engine.search_addons(&forge, &[Provider::Modrinth], Query::of("create")).await.unwrap().found.remove(0);
    let uploads = engine.uploads(&forge, &create).await.unwrap();
    assert_eq!(uploads.len(), 2);
    engine.add_addon(&forge, &create, Some(&uploads[1])).await.unwrap();
    let now = view(&engine, &forge);
    assert_eq!((now.addons[0].title(), now.addons[0].version()), ("Create", Some("1.0")));
    let fresh = engine.update_addons(&forge).await.unwrap();
    let file = || view(&engine, &forge).addons.iter().map(|a| a.file.clone()).collect::<Vec<_>>();
    assert_eq!((fresh, file()), (vec!["Create".to_string()], vec!["create-2.0.jar".to_string()]));
    // And it is possible to go back to a previous version, without leaving both.
    engine.switch_addon(&forge, "create-2.0.jar", &uploads[1]).await.unwrap();
    assert_eq!((file(), engine.unnamed(&forge)), (vec!["create-1.0.jar".to_string()], 0));

    // CurseForge opens in the browser, with the server's Minecraft set.
    let page = engine.curseforge(&forge, "just enough", Sort::Relevance).unwrap();
    assert!(page.starts_with("https://www.curseforge.com/minecraft/search?") && page.contains("&version=26.3&"), "{page}");
    assert!(engine.curseforge(&paper, "", Sort::Relevance).unwrap().contains("class=bukkit-plugins"));
}

#[tokio::test(flavor = "multi_thread")]
async fn recognizes_the_mods_that_arrive_in_downloads() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("arrive"));
    let (disk, down) = (Folder::new("arrive-prism"), Folder::new("arrive-downloaded"));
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
    put(&down.0, "something-else.jar", origin::packed(&[("nothing.txt", b"nothing")]));
    let fabric = down.0.join("fabric-only.jar");
    std::fs::write(&fabric, pc::plain("fabric", "modmenu", "Mod Menu")).unwrap();
    assert_eq!(seen().await, [("Just Enough Items (JEI)".to_string(), None)]);

    // Modrinth does not know it, and the user's launcher does.
    engine.add_addon_file(&id, &down.0.join("jei-1.0.jar")).await.unwrap();
    let jei = view(&engine, &id).addons[0].record.clone().unwrap();
    assert_eq!((jei.provider, jei.page.as_str()), (Provider::CurseForge, "https://www.curseforge.com/projects/101"));
    assert!(seen().await.is_empty());

    // Another version takes the place of the one that was there.
    put(&down.0, "jei-2.0.jar", addon("jei", "2.0"));
    assert_eq!(seen().await, [("Just Enough Items (JEI)".to_string(), Some("jei-1.0.jar".to_string()))]);
    engine.add_addon_file(&id, &down.0.join("jei-2.0.jar")).await.unwrap();
    let files: Vec<String> = view(&engine, &id).addons.iter().map(|a| a.file.clone()).collect();
    assert_eq!(files, ["jei-2.0.jar"]);
    assert!(seen().await.is_empty(), "does not offer to go back to the oldest one");

    let wrong = engine.add_addon_file(&id, &fabric).await.unwrap_err().to_string();
    assert_eq!(wrong, "Mod Menu is for Fabric, and this server uses Forge.");

    // If one is missing another, it is known which.
    assert!(engine.lacking(&id).is_empty());
    let needy = "[[mods]]\nmodId=\"train\"\ndisplayName=\"Trains\"\n[[dependencies.train]]\nmodId=\"railways\"\nmandatory=true\n";
    put(&down.0, "train.jar", origin::packed(&[("META-INF/mods.toml", needy.as_bytes())]));
    engine.add_addon_file(&id, &down.0.join("train.jar")).await.unwrap();
    assert_eq!(engine.lacking(&id), [("railways".to_string(), vec!["Trains".to_string()])]);
    // Nothing is known about its page: whoever joins is told to install it.
    let told = view(&engine, &id);
    let told: Vec<&str> = told.addons.iter().filter(|a| a.for_friends()).map(|a| a.title()).collect();
    assert!(told.contains(&"Trains"), "{told:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_startup_and_properties() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("own-startup"));
    let engine = open(&home.0, &origin).await.unwrap();
    let id = installed(&engine, basic("Advanced")).await;
    let files = engine.server_folder(&id).unwrap();

    let usual = engine.usual_startup(&id).unwrap();
    assert_eq!((usual.java.as_str(), usual.jvm.as_str(), usual.start.as_str()), ("Java 25", "-XX:+UseG1GC", "-jar server.jar"));
    let mine = Startup { jvm: "-Xmx2G -Dmy.option=\"with space\"".into(), args: "--extra".into(), ..Startup::default() };
    engine.set_startup(&id, &mine).unwrap();
    assert_eq!(view(&engine, &id).record.memory, 2048, "memory goes to its own setting");
    assert!(engine.command_line(&id).unwrap().contains("\"-Dmy.option=with space\""), "{}", engine.command_line(&id).unwrap());
    let old = origin::java_home(&home.0.join("java-old"), "17");
    let error = engine.set_startup(&id, &Startup { java: old.display().to_string(), ..mine.clone() }).unwrap_err();
    assert!(error.to_string().contains("needs 25"), "{error}");

    engine.start(&id).await.unwrap();
    phase(&engine, Phase::On).await;
    let args = text(files.join("arguments.txt"));
    let args: Vec<&str> = args.lines().collect();
    assert!(
        args.contains(&"-Xmx2048M") && args.contains(&"-Dmy.option=with space") && !args.contains(&"-XX:+UseG1GC"),
        "{args:?}"
    );
    assert_eq!(args.last(), Some(&"--extra"));

    // Each property comes with its proper control.
    let find = |key: &str| engine.properties(&id).unwrap().into_iter().find(|p| p.key == key);
    assert!(find("rcon.password").is_none_or(|p| p.secret));
    let flight = find("allow-flight").unwrap();
    assert!(matches!(flight.input, Input::Toggle), "{flight:?}");
    engine.set_property(&id, "allow-flight", Value::Bool(true)).unwrap();
    assert_eq!(find("allow-flight").unwrap().value, Value::Bool(true));
    assert!(engine.set_property(&id, "allow-flight", Value::Text("perhaps".into())).is_err());
    assert!(engine.set_property(&id, "does-not-exist", Value::Bool(true)).is_err());
    assert!(engine.set_property(&id, "level-name", Value::Text("../outside".into())).is_err());
    // The one that already has its setting changes that setting.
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
async fn updates_from_the_internet() {
    let (origin, home) = (Origin::start(0, Duration::ZERO).await, Folder::new("new"));
    let engine = open(&home.0, &origin).await.unwrap();
    let program = home.0.join("program").join("bonfire.exe");
    put(&home.0, "program/bonfire.exe", "the previous one");
    // While nothing is published, the site does not even have the notice.
    assert_eq!(engine.look_for_update(&program).await.unwrap(), None);
    origin.released.store(true, Ordering::Relaxed);
    let fresh = engine.look_for_update(&program).await.unwrap().unwrap();
    assert_eq!((fresh.notice.version.as_str(), fresh.notice.notes.len()), ("9.9.9", 1));
    origin.corrupt.store(true, Ordering::Relaxed);
    assert!(engine.install_update(&fresh, &program, &|_, _| {}).await.is_err());
    assert_eq!(text(program.clone()), "the previous one");
    origin.corrupt.store(false, Ordering::Relaxed);
    engine.install_update(&fresh, &program, &|_, _| {}).await.unwrap();
    assert!(text(program).starts_with("jar of new bonfire"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_shortcut_turns_on_that_server() {
    let (origin, home, desk) = (Origin::start(0, Duration::ZERO).await, Folder::new("shortcut"), Folder::new("desktop"));
    std::fs::create_dir_all(&desk.0).unwrap();
    let places = Places { desktop: Some(desk.0.clone()), ..Places::default() };
    let engine = open_at(&home.0, &origin, places).await.unwrap();
    let id = installed(&engine, basic("Who plays?")).await;
    if cfg!(windows) {
        let link = engine.shortcut(&id, &origin::fake_server()).unwrap();
        assert_eq!(link, desk.0.join("Who plays.lnk"));
        // If the name already belongs to another, that one is not overwritten; its own is renewed.
        put(&desk.0, "Who plays.lnk", "from another program");
        for _ in 0..2 {
            let link = engine.shortcut(&id, &origin::fake_server()).unwrap();
            assert_eq!(link.file_name().unwrap().to_string_lossy(), "Who plays (2).lnk");
        }
        assert_eq!(text(desk.0.join("Who plays.lnk")), "from another program");
        assert!(home.0.join("servidores").join(&id).join("icono.ico").exists());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn opens_with_the_pc_only_if_asked() {
    let (origin, home, start) = (Origin::start(0, Duration::ZERO).await, Folder::new("startup"), Folder::new("startup-pc"));
    std::fs::create_dir_all(&start.0).unwrap();
    let away = open(&home.0.join("without"), &origin).await.unwrap();
    assert_eq!(away.opens_with_pc(), None, "without that folder it is not offered");
    let places = Places { startup: Some(start.0.clone()), ..Places::default() };
    let engine = open_at(&home.0.join("with"), &origin, places).await.unwrap();
    assert_eq!(engine.opens_with_pc(), Some(false));
    let (old, now) = (start.0.join("old.exe"), origin::fake_server());
    engine.mend_startup(&now);
    assert_eq!(engine.opens_with_pc(), Some(false), "nobody asked for it");
    #[cfg(windows)]
    {
        use engine::shortcut::{HIDDEN, read_link};
        // Windows may return the same path written another way.
        let same = |a: &Path, b: &Path| a.canonicalize().unwrap() == b.canonicalize().unwrap();
        let link = start.0.join("bonfire.lnk");
        std::fs::write(&old, "").unwrap();
        engine.open_with_pc(true, &old).unwrap();
        assert_eq!(engine.opens_with_pc(), Some(true));
        // With another copy open, the chosen one is in charge.
        engine.mend_startup(&now);
        let (target, words) = read_link(&link).unwrap();
        assert!(same(&target, &old) && words == HIDDEN, "{} {words}", target.display());
        // If that one is gone, another takes over.
        std::fs::remove_file(&old).unwrap();
        engine.mend_startup(&now);
        assert!(same(&read_link(&link).unwrap().0, &now));
    }
    engine.open_with_pc(false, &now).unwrap();
    engine.open_with_pc(false, &now).unwrap();
    assert_eq!(engine.opens_with_pc(), Some(false));
    let _ = old;
}
