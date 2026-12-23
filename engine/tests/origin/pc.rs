//! What other programs leave on the PC of someone who already plays: their launchers' instances and
//! what they downloaded with the browser.

use super::{addon, hex, packed, put};
use engine::art::{self, Flame, Icon};
use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::json;
use sha1::{Digest, Sha1};
use std::io::Write;
use std::path::{Path, PathBuf};

/// A single-player world, on hard and keeping everything on death.
pub fn world(folder: &Path, name: &str, version: &str) {
    put(folder, "level.dat", level(name, version, 0));
    put(folder, "region/r.0.0.mca", [7; 3000]);
}

/// The map someone else made, as it is downloaded: in a folder and to be played without breaking
/// anything.
pub fn map(name: &str) -> Vec<u8> {
    let level = level(name, "1.20.1", 2);
    packed(&[
        ("README.txt", b"Thanks for playing"),
        ("The tower/level.dat", &level),
        ("The tower/region/r.0.0.mca", &[8; 2000]),
        ("The tower/datapacks/rules.zip", b"things"),
    ])
}

/// The bare `level.dat`. `mode` is the game mode, by its number.
fn level(name: &str, version: &str, mode: i32) -> Vec<u8> {
    let text = |t: &str| [&(t.len() as u16).to_be_bytes(), t.as_bytes()].concat();
    let tag = |id: u8, name: &str, body: &[u8]| [&[id][..], &text(name), body].concat();
    let rules = [tag(8, "keepInventory", &text("true")), vec![0]].concat();
    let number = [tag(8, "Name", &text(version)), vec![0]].concat();
    let played = 1_797_000_000_000i64.to_be_bytes();
    let data = [
        tag(8, "LevelName", &text(name)),
        tag(4, "LastPlayed", &played),
        tag(1, "Difficulty", &[3]),
        tag(3, "GameType", &mode.to_be_bytes()),
        tag(10, "GameRules", &rules),
        tag(10, "Version", &number),
        vec![0],
    ];
    let mut out = GzEncoder::new(vec![], Compression::fast());
    out.write_all(&tag(10, "", &[tag(10, "Data", &data.concat()), vec![0]].concat())).unwrap();
    out.finish().unwrap()
}

/// A mod that only says its name, for one loader.
pub fn plain(loader: &str, id: &str, title: &str) -> Vec<u8> {
    match loader {
        "fabric" => packed(&[("fabric.mod.json", json!({ "id": id, "version": "1", "name": title }).to_string().as_bytes())]),
        _ => packed(&[("META-INF/mods.toml", format!("[[mods]]\nmodId=\"{id}\"\ndisplayName=\"{title}\"\n").as_bytes())]),
    }
}

/// Prism Launcher with the modpack the user plays, which came from CurseForge. Returns the folder
/// where all its instances are.
pub fn prism(root: &Path) -> PathBuf {
    let dir = root.join("instances/Cursed Walking");
    let pieces = json!({ "formatVersion": 1, "components": [
        { "uid": "org.lwjgl3", "version": "3.3.1" }, { "uid": "net.minecraft", "version": "1.20.1" },
        { "uid": "net.minecraftforge", "version": "47.4.0" },
    ]});
    put(&dir, "mmc-pack.json", pieces.to_string());
    let settings = "[General]\nInstanceType=OneSix\niconKey=curseforge_1\nname=Cursed Walking\nManagedPack=true\n\
                    ManagedPackType=flame\nManagedPackID=682001\nManagedPackName=Cursed Walking\nManagedPackVersionID=8603430\n\
                    ManagedPackVersionName=v3.3 (patch)\n";
    put(&dir, "instance.cfg", settings);
    put(&dir, "flame/overrides.txt", "config/zombies.toml\ntacz/weapons.json\nresourcepacks/signs.zip\noptions.txt\n");
    let icon = art::png(&art::icon(&Icon::Drawing("calavera".into()), Flame::Moss, None)).unwrap();
    put(root, "icons/curseforge_1.png", icon);
    let game = dir.join("minecraft");
    let mods = [
        ("create-1.0.jar", addon("create", "1.0"), "Create", ""),
        ("jei-1.0.jar", addon("jei", "1.0"), "Just Enough Items (JEI)", "both"),
        ("lights.jar", plain("forge", "lights", "Pretty lights"), "Dynamic Lights", "client"),
        ("sodium-1.0.jar", addon("sodium", "1.0"), "Sodium", ""),
    ];
    for (at, (file, body, name, side)) in mods.iter().enumerate() {
        put(&game, &format!("mods/{file}"), body);
        let card = format!(
            "filename = '{file}'\nname = '{name}'\nside = '{side}'\nx-prismlauncher-version-number = '1.0'\n\
             [download]\nhash = '{}'\nhash-format = 'sha1'\nmode = 'metadata:curseforge'\n\
             [update.curseforge]\nfile-id = {}\nproject-id = {}\n",
            hex(&Sha1::digest(body)),
            900 + at,
            100 + at
        );
        put(&game, &format!("mods/.index/{file}.pw.toml"), card);
    }
    put(&game, "mods/off.jar.disabled", plain("forge", "off", "Turned off by the user"));
    put(&game, "config/zombies.toml", "many = 9\n");
    put(&game, "tacz/weapons.json", "{}");
    for own in ["options.txt", "resourcepacks/signs.zip", "logs/latest.log", "XaeroWaypoints/house.txt", "mod_data/mine.dat"] {
        put(&game, own, "the player's");
    }
    world(&game.join("saves/Shelter"), "The shelter", "1.20.1");
    world(&game.join("saves/Future"), "One from the future", "1.21.11");
    root.join("instances")
}

/// The mods of a normal-sized modpack. The first one changes with each version.
pub fn dozen(version: &str) -> Vec<(String, Vec<u8>)> {
    let names =
        ["Weapons", "Compass", "Caves", "Dragons", "Stairs", "Lanterns", "Cranes", "Furnaces", "Islands", "Cages", "Kayaks"];
    let id = |name: &str| name.chars().filter(char::is_ascii).collect::<String>().to_lowercase();
    let mut all: Vec<_> = names.iter().skip(1).map(|n| (format!("{}-1.jar", id(n)), plain("forge", &id(n), n))).collect();
    let first = format!("[[mods]]\nmodId=\"weapons\"\nversion=\"{version}\"\ndisplayName=\"Weapons\"\n");
    all.push((format!("weapons-{version}.jar"), packed(&[("META-INF/mods.toml", first.as_bytes())])));
    all
}

/// A Prism Launcher instance with `mods`, which follows a modpack.
pub fn instance(root: &Path, version: &str, forge: &str, mods: &[(String, Vec<u8>)]) -> PathBuf {
    let dir = root.join("instances/Zombies");
    let _ = std::fs::remove_dir_all(&dir);
    let pieces = json!({ "formatVersion": 1, "components": [
        { "uid": "net.minecraft", "version": "1.20.1" }, { "uid": "net.minecraftforge", "version": forge },
    ]});
    put(&dir, "mmc-pack.json", pieces.to_string());
    let settings = format!(
        "[General]\nname=Zombies\nManagedPack=true\nManagedPackType=flame\nManagedPackID=7\nManagedPackName=Zombies\n\
         ManagedPackVersionID=1\nManagedPackVersionName={version}\n"
    );
    put(&dir, "instance.cfg", settings);
    for (file, body) in mods {
        put(&dir, &format!("minecraft/mods/{file}"), body);
    }
    put(&dir, "minecraft/config/zombies.toml", format!("version = {version}\n"));
    dir
}

/// A modpack's server pack: everything but Forge, and inside an extra folder, like the real one.
/// With `create` one mod's version changes.
pub fn server_pack(create: &str) -> Vec<u8> {
    let root = "Cursed Walking - 1.20.1 - v3.3 Server Pack";
    let (name, create, jei) = (format!("mods/create-{create}.jar"), addon("create", create), addon("jei", "1.0"));
    let files: [(&str, &[u8]); 8] = [
        ("eula.txt", b"#EULA\neula=false\n"),
        ("forge-auto-install.txt", b"minecraftVersion=1.20.1\nloaderType=Forge\nloaderVersion=47.4.0\n"),
        ("server.jar", b"starts something else"),
        ("start_server.bat", b"java @user_jvm_args.txt -jar server.jar nogui\r\npause\r\n"),
        ("user_jvm_args.txt", b"# Memoria\r\n-Xms6G\r\n-Xmx6G\r\n-XX:+UseG1GC\r\n"),
        ("config/zombies.toml", b"many = 9\n"),
        (&name, &create),
        ("mods/jei-1.0.jar", &jei),
    ];
    let files: Vec<(String, &[u8])> = files.iter().map(|(n, b)| (format!("{root}/{n}"), *b)).collect();
    packed(&files.iter().map(|(n, b)| (n.as_str(), *b)).collect::<Vec<_>>())
}

/// The same modpack, but the one for playing: only the list of mods.
pub fn client_pack() -> Vec<u8> {
    let manifest = json!({
        "minecraft": { "version": "1.20.1", "modLoaders": [{ "id": "forge-47.4.0", "primary": true }] },
        "manifestType": "minecraftModpack", "manifestVersion": 1, "name": "Cursed Walking", "version": "v3.3",
        "files": [{ "projectID": 100, "fileID": 900, "required": true }, { "projectID": 101, "fileID": 901, "required": true }],
        "overrides": "overrides",
    });
    packed(&[("manifest.json", manifest.to_string().as_bytes()), ("overrides/config/jei.toml", b"recipes = true\n")])
}
