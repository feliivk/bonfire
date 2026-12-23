//! Lo que otros programas dejan en el PC de alguien que ya juega: las instancias
//! de sus launchers y lo que bajó con el navegador.

use super::{addon, hex, packed, put};
use engine::art::{self, Flame, Icon};
use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::json;
use sha1::{Digest, Sha1};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Un mundo de un jugador, difícil y sin perder nada al morir.
pub fn world(folder: &Path, name: &str, version: &str) {
    put(folder, "level.dat", level(name, version, 0));
    put(folder, "region/r.0.0.mca", [7; 3000]);
}

/// El mapa que hizo otra persona, como se descarga: en una carpeta y para
/// jugarlo sin romper nada.
pub fn map(name: &str) -> Vec<u8> {
    let level = level(name, "1.20.1", 2);
    packed(&[
        ("LEEME.txt", b"Gracias por jugar"),
        ("La torre/level.dat", &level),
        ("La torre/region/r.0.0.mca", &[8; 2000]),
        ("La torre/datapacks/reglas.zip", b"cosas"),
    ])
}

/// El `level.dat` justo. `mode` es el modo de juego, por su número.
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

/// Un mod que solo dice cómo se llama, para un cargador.
pub fn plain(loader: &str, id: &str, title: &str) -> Vec<u8> {
    match loader {
        "fabric" => packed(&[("fabric.mod.json", json!({ "id": id, "version": "1", "name": title }).to_string().as_bytes())]),
        _ => packed(&[("META-INF/mods.toml", format!("[[mods]]\nmodId=\"{id}\"\ndisplayName=\"{title}\"\n").as_bytes())]),
    }
}

/// Prism Launcher con el modpack con el que juega el usuario, que vino de
/// CurseForge. Devuelve la carpeta donde están todas sus instancias.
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
    put(&dir, "flame/overrides.txt", "config/zombis.toml\ntacz/armas.json\nresourcepacks/carteles.zip\noptions.txt\n");
    let icon = art::png(&art::icon(&Icon::Drawing("calavera".into()), Flame::Musgo, None)).unwrap();
    put(root, "icons/curseforge_1.png", icon);
    let game = dir.join("minecraft");
    let mods = [
        ("create-1.0.jar", addon("create", "1.0"), "Create", ""),
        ("jei-1.0.jar", addon("jei", "1.0"), "Just Enough Items (JEI)", "both"),
        ("luces.jar", plain("forge", "luces", "Luces bonitas"), "Dynamic Lights", "client"),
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
    put(&game, "mods/apagado.jar.disabled", plain("forge", "apagado", "Lo apagó el usuario"));
    put(&game, "config/zombis.toml", "cuantos = 9\n");
    put(&game, "tacz/armas.json", "{}");
    for own in ["options.txt", "resourcepacks/carteles.zip", "logs/latest.log", "XaeroWaypoints/casa.txt", "mod_data/mio.dat"] {
        put(&game, own, "del jugador");
    }
    world(&game.join("saves/Refugio"), "El refugio", "1.20.1");
    world(&game.join("saves/Futuro"), "Uno del futuro", "1.21.11");
    root.join("instances")
}

/// Los mods de un modpack de tamaño normal. Con cada versión cambia el primero.
pub fn dozen(version: &str) -> Vec<(String, Vec<u8>)> {
    let names =
        ["Armas", "Brújula", "Cuevas", "Dragones", "Escaleras", "Faroles", "Grúas", "Hornos", "Islas", "Jaulas", "Kayaks"];
    let id = |name: &str| name.chars().filter(char::is_ascii).collect::<String>().to_lowercase();
    let mut all: Vec<_> = names.iter().skip(1).map(|n| (format!("{}-1.jar", id(n)), plain("forge", &id(n), n))).collect();
    let first = format!("[[mods]]\nmodId=\"armas\"\nversion=\"{version}\"\ndisplayName=\"Armas\"\n");
    all.push((format!("armas-{version}.jar"), packed(&[("META-INF/mods.toml", first.as_bytes())])));
    all
}

/// Una instancia de Prism Launcher con `mods`, que sigue a un modpack.
pub fn instance(root: &Path, version: &str, forge: &str, mods: &[(String, Vec<u8>)]) -> PathBuf {
    let dir = root.join("instances/Zombis");
    let _ = std::fs::remove_dir_all(&dir);
    let pieces = json!({ "formatVersion": 1, "components": [
        { "uid": "net.minecraft", "version": "1.20.1" }, { "uid": "net.minecraftforge", "version": forge },
    ]});
    put(&dir, "mmc-pack.json", pieces.to_string());
    let settings = format!(
        "[General]\nname=Zombis\nManagedPack=true\nManagedPackType=flame\nManagedPackID=7\nManagedPackName=Zombis\n\
         ManagedPackVersionID=1\nManagedPackVersionName={version}\n"
    );
    put(&dir, "instance.cfg", settings);
    for (file, body) in mods {
        put(&dir, &format!("minecraft/mods/{file}"), body);
    }
    put(&dir, "minecraft/config/zombis.toml", format!("version = {version}\n"));
    dir
}

/// El paquete para servidores de un modpack: todo menos Forge, y dentro de una
/// carpeta de más, como el de verdad. Con `create` cambia la versión de un mod.
pub fn server_pack(create: &str) -> Vec<u8> {
    let root = "Cursed Walking - 1.20.1 - v3.3 Server Pack";
    let (name, create, jei) = (format!("mods/create-{create}.jar"), addon("create", create), addon("jei", "1.0"));
    let files: [(&str, &[u8]); 8] = [
        ("eula.txt", b"#EULA\neula=false\n"),
        ("forge-auto-install.txt", b"minecraftVersion=1.20.1\nloaderType=Forge\nloaderVersion=47.4.0\n"),
        ("server.jar", b"arranca otra cosa"),
        ("start_server.bat", b"java @user_jvm_args.txt -jar server.jar nogui\r\npause\r\n"),
        ("user_jvm_args.txt", b"# Memoria\r\n-Xms6G\r\n-Xmx6G\r\n-XX:+UseG1GC\r\n"),
        ("config/zombis.toml", b"cuantos = 9\n"),
        (&name, &create),
        ("mods/jei-1.0.jar", &jei),
    ];
    let files: Vec<(String, &[u8])> = files.iter().map(|(n, b)| (format!("{root}/{n}"), *b)).collect();
    packed(&files.iter().map(|(n, b)| (n.as_str(), *b)).collect::<Vec<_>>())
}

/// El mismo modpack, pero el de jugar: solo la lista de los mods.
pub fn client_pack() -> Vec<u8> {
    let manifest = json!({
        "minecraft": { "version": "1.20.1", "modLoaders": [{ "id": "forge-47.4.0", "primary": true }] },
        "manifestType": "minecraftModpack", "manifestVersion": 1, "name": "Cursed Walking", "version": "v3.3",
        "files": [{ "projectID": 100, "fileID": 900, "required": true }, { "projectID": 101, "fileID": 901, "required": true }],
        "overrides": "overrides",
    });
    packed(&[("manifest.json", manifest.to_string().as_bytes()), ("overrides/config/jei.toml", b"recetas = true\n")])
}
