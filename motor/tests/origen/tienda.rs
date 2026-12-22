//! La parte de los mods: Modrinth, CurseForge y Hangar de mentira.

use super::{hex, packed};
use motor::art::{self, Flame, Icon};
use motor::providers::fingerprint;
use serde_json::{Value, json};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::collections::HashMap;

/// La única clave que acepta el CurseForge de mentira.
pub const KEY: &str = "$2a$10$clave-de-mentira";

struct Item {
    number: u64,
    slug: &'static str,
    title: &'static str,
    about: &'static str,
    kind: &'static str,
    /// En qué sitios está: Modrinth, CurseForge y Hangar.
    sites: &'static str,
    /// También lo tienen que instalar los amigos.
    both: bool,
    icon: &'static str,
    page: &'static str,
}

const fn item(
    number: u64,
    slug: &'static str,
    title: &'static str,
    about: &'static str,
    kind: &'static str,
    sites: &'static str,
    both: bool,
    icon: &'static str,
) -> Item {
    Item { number, slug, title, about, kind, sites, both, icon, page: "" }
}

const ITEMS: [Item; 13] = [
    item(
        1,
        "chunky",
        "Chunky",
        "Genera el terreno por adelantado para que explorar no dé tirones.",
        "plugin",
        "mh",
        false,
        "pico",
    ),
    Item {
        page: "# Simple Voice Chat\n\n<center>Habla con quien tengas **cerca** dentro del juego.</center>\n\n\
               ![logo](https://x.invalid/logo.png)\n\n## Qué trae\n\n- Voz por cercanía\n- Grupos privados\n- Un botón para silenciar\n\n\
               ## Antes de empezar\n\nTus amigos también lo tienen que [instalar](https://x.invalid).",
        ..item(
            2,
            "voicechat",
            "Simple Voice Chat",
            "Habla con quien tengas cerca dentro del juego.",
            "plugin",
            "m",
            true,
            "corazon",
        )
    },
    item(3, "bluemap", "BlueMap", "Un mapa 3D del mundo que se abre en el navegador.", "plugin", "m", false, "castillo"),
    item(4, "biblioteca", "Biblioteca común", "Piezas que usan otros plugins.", "plugin", "m", false, "engranaje"),
    item(5, "essentialsx", "EssentialsX", "Casas, viajes y saludos con órdenes cortas.", "plugin", "h", false, "casa"),
    item(6, "lithium", "Lithium", "Hace que el servidor trabaje menos sin cambiar el juego.", "mod", "m", false, "pocion"),
    item(7, "create", "Create", "Máquinas, engranajes y trenes.", "mod", "mc", true, "engranaje"),
    Item {
        page: "<h2>Just Enough Items</h2><p>Mira <b>todas</b> las recetas sin salir del juego.</p><ul><li>Recetas</li><li>Usos</li></ul>",
        ..item(8, "jei", "Just Enough Items (JEI)", "Enseña todas las recetas del juego.", "mod", "c", true, "estrella")
    },
    item(9, "sodium", "Sodium", "Más imágenes por segundo.", "mod", "mc", true, "gema"),
    item(10, "cerrado", "Mod reservado", "Su autor solo deja bajarlo a mano.", "mod", "c", true, "portal"),
    item(50, "aventura", "Aventura ligera", "Un paseo corto con pocos mods.", "modpack", "m", true, "barco"),
    item(55, "cursed-walking", "Cursed Walking", "Un apocalipsis zombi con armas y saqueo.", "modpack", "c", true, "calavera"),
    item(56, "mezcla", "Mezcla casera", "Sin paquete para servidores.", "modpack", "c", true, "seta"),
];

/// El archivo de un mod o de un plugin, con sus datos por dentro.
pub fn addon(slug: &str, version: &str) -> Vec<u8> {
    let item = ITEMS.iter().find(|i| i.slug == slug).expect("ese mod no existe");
    let logo = art::png(&art::icon(&Icon::Drawing(item.icon.into()), Flame::default(), None)).unwrap();
    // Con algo de peso, para ver el avance.
    let filling = vec![7u8; 300_000];
    let mut files: Vec<(&str, Vec<u8>)> = vec![("logo.png", logo), ("datos.bin", filling)];
    let Item { title, about, .. } = item;
    if item.kind == "plugin" {
        files.push((
            "plugin.yml",
            format!("name: {slug}\nversion: {version}\ndescription: {about}\nauthor: alguien\n").into_bytes(),
        ));
    } else {
        let client = if slug == "sodium" { "client" } else { "*" };
        let fabric = json!({
            "id": slug, "version": version, "name": title, "description": about, "authors": ["alguien"],
            "icon": "logo.png", "environment": client,
        });
        let forge = format!(
            "clientSideOnly={}\n[[mods]]\nmodId=\"{slug}\"\nversion=\"{version}\"\ndisplayName=\"{title}\"\nlogoFile=\"logo.png\"\n\
             authors=\"alguien\"\ndescription='''{about}'''\n",
            slug == "sodium"
        );
        files.push(("fabric.mod.json", fabric.to_string().into_bytes()));
        files.push(("META-INF/mods.toml", forge.into_bytes()));
    }
    packed(&files.iter().map(|(n, b)| (*n, b.as_slice())).collect::<Vec<_>>())
}

pub struct Shelf {
    url: String,
    /// De cada huella, qué archivo es.
    known: HashMap<String, (&'static Item, &'static str)>,
    marks: HashMap<u32, (&'static Item, &'static str)>,
}

const VERSIONS: [&str; 2] = ["1.0", "2.0"];
const DATES: [&str; 2] = ["2026-08-14T10:00:00Z", "2026-12-02T10:00:00Z"];

fn date(version: &str) -> &'static str {
    DATES[VERSIONS.iter().position(|v| *v == version).unwrap_or(0)]
}

impl Item {
    fn on(&self, site: char) -> bool {
        self.sites.contains(site)
    }

    /// El número de un archivo suyo en CurseForge.
    fn file(&self, version: &str) -> u64 {
        self.number * 100 + if version == "2.0" { 2 } else { 1 }
    }
}

/// Lo que pide `clave=valor` en una dirección.
fn asked<'a>(query: &'a str, name: &str) -> &'a str {
    query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('=')).unwrap_or("")
}

fn numbers(body: &Value, name: &str) -> Vec<u64> {
    body[name].as_array().into_iter().flatten().filter_map(Value::as_u64).collect()
}

impl Shelf {
    pub fn new(url: &str) -> Shelf {
        let (mut known, mut marks) = (HashMap::new(), HashMap::new());
        for item in ITEMS.iter().filter(|i| i.kind != "modpack") {
            for version in VERSIONS {
                let raw = addon(item.slug, version);
                known.insert(hex(&Sha512::digest(&raw)), (item, version));
                marks.insert(fingerprint(&raw), (item, version));
            }
        }
        Shelf { url: url.into(), known, marks }
    }

    pub fn file(&self, path: &str) -> Option<Vec<u8>> {
        if let Some(slug) = path.strip_prefix("/iconos/") {
            let item = ITEMS.iter().find(|i| Some(i.slug) == slug.strip_suffix(".png"))?;
            return art::png(&art::icon(&Icon::Drawing(item.icon.into()), Flame::default(), None)).ok();
        }
        if let Some(id) = path.strip_prefix("/api/v1/pages/main/") {
            let item = ITEMS.iter().find(|i| i.on('h') && id.parse() == Ok(i.number))?;
            return Some(format!("# {}\n\n{}", item.title, item.about).into_bytes());
        }
        let name = path.strip_prefix("/mods/").or(path.strip_prefix("/cf/"))?;
        match name {
            "aventura.mrpack" => return Some(self.modrinth_pack()),
            "cursed-walking-server.zip" => return Some(server_pack()),
            "cursed-walking.zip" | "mezcla.zip" => return Some(curseforge_pack()),
            _ => {}
        }
        let (slug, version) = name.strip_suffix(".jar")?.rsplit_once('-')?;
        ITEMS.iter().any(|i| i.slug == slug).then(|| addon(slug, version))
    }

    /// Un modpack pequeño para Fabric, con un mod que en un servidor sobra.
    fn modrinth_pack(&self) -> Vec<u8> {
        let file = |slug: &str, server: &str| {
            let raw = addon(slug, "1.0");
            json!({
                "path": format!("mods/{slug}-1.0.jar"), "env": { "client": "required", "server": server },
                "hashes": { "sha1": hex(&Sha1::digest(&raw)), "sha512": hex(&Sha512::digest(&raw)) },
                "downloads": [format!("{}/mods/{slug}-1.0.jar", self.url)], "fileSize": raw.len(),
            })
        };
        let index = json!({
            "formatVersion": 1, "game": "minecraft", "versionId": "3.1", "name": "Aventura ligera",
            "files": [file("lithium", "required"), file("create", "required"), file("sodium", "unsupported")],
            "dependencies": { "minecraft": "26.3", "fabric-loader": "0.20.1" },
        });
        packed(&[
            ("modrinth.index.json", index.to_string().as_bytes()),
            ("overrides/config/create.toml", b"trenes = true\n"),
            ("overrides/server.properties", b"motd=De paseo\ndifficulty=hard\n"),
            ("client-overrides/options.txt", b"fov:90\n"),
        ])
    }

    fn icon(&self, item: &Item) -> String {
        format!("{}/iconos/{}.png", self.url, item.slug)
    }

    // ── Modrinth ──────────────────────────────────────────────

    fn modrinth(&self, item: &Item, at: usize) -> Value {
        json!({
            "project_id": format!("id-{}", item.slug), "id": format!("id-{}", item.slug), "slug": item.slug,
            "title": item.title, "description": item.about, "author": "alguien", "project_type": item.kind,
            "downloads": 4_200_000 / (at * at + 1), "client_side": if item.both { "required" } else { "unsupported" },
            "icon_url": self.icon(item), "date_modified": DATES[1], "updated": DATES[1], "body": item.page,
            "source_url": format!("https://github.com/alguien/{}", item.slug), "issues_url": null, "wiki_url": null, "discord_url": null,
        })
    }

    fn release(&self, item: &Item, version: &str) -> Value {
        let (name, raw) = match item.kind {
            "modpack" => ("aventura.mrpack".to_string(), self.modrinth_pack()),
            _ => (format!("{}-{version}.jar", item.slug), addon(item.slug, version)),
        };
        let needs = match item.slug {
            "voicechat" => json!([
                { "project_id": "id-biblioteca", "dependency_type": "required" },
                { "project_id": "id-chunky", "dependency_type": "optional" },
            ]),
            // Se necesitan una a otra: no debe quedarse dando vueltas.
            "biblioteca" => json!([{ "project_id": "id-voicechat", "dependency_type": "required" }]),
            _ => json!([]),
        };
        json!({
            "id": format!("{}-{version}", item.slug), "project_id": format!("id-{}", item.slug),
            "version_number": if item.kind == "modpack" { "3.1" } else { version }, "version_type": "release",
            "date_published": date(version), "game_versions": ["26.3"], "dependencies": needs,
            "loaders": [if item.kind == "plugin" { "paper" } else { "fabric" }],
            "files": [{
                "url": format!("{}/mods/{name}", self.url), "filename": name, "primary": true, "size": raw.len(),
                "hashes": { "sha512": hex(&Sha512::digest(&raw)) },
            }],
        })
    }

    // ── CurseForge ────────────────────────────────────────────

    fn curseforge(&self, item: &Item) -> Value {
        let (class, place) = match item.kind {
            "modpack" => (4471, "modpacks"),
            "plugin" => (5, "bukkit-plugins"),
            _ => (6, "mc-mods"),
        };
        json!({
            "id": item.number, "slug": item.slug, "name": item.title, "summary": item.about, "classId": class,
            "downloadCount": 9_000_000.0 / item.number as f64, "authors": [{ "name": "alguien" }],
            "logo": { "thumbnailUrl": self.icon(item) }, "dateModified": DATES[1],
            "links": {
                "websiteUrl": format!("https://www.curseforge.com/minecraft/{place}/{}", item.slug),
                "wikiUrl": null, "issuesUrl": null, "sourceUrl": format!("https://github.com/alguien/{}", item.slug),
            },
        })
    }

    fn curseforge_file(&self, id: u64) -> Option<Value> {
        let item = ITEMS.iter().find(|i| i.number == id / 100 && i.on('c'))?;
        let version = VERSIONS[(id % 100).checked_sub(1)? as usize % 2];
        let pack = item.kind == "modpack";
        let (name, raw) = match (item.slug, id % 100) {
            ("cursed-walking", 2) => ("cursed-walking-server.zip".into(), server_pack()),
            (slug, _) if pack => (format!("{slug}.zip"), curseforge_pack()),
            (slug, _) => (format!("{slug}-{version}.jar"), addon(slug, version)),
        };
        let games = match item.slug {
            "sodium" => json!(["26.3", "Client", "Forge"]),
            _ if pack => json!(["1.20.1", "Forge"]),
            _ => json!(["1.20.1", "26.3", "Forge", "Client", "Server"]),
        };
        Some(json!({
            "id": id, "modId": item.number, "displayName": format!("{} {version}", item.title), "fileName": name,
            "releaseType": 1, "hashes": [{ "value": hex(&Sha1::digest(&raw)), "algo": 1 }], "fileDate": date(version),
            "fileLength": raw.len(), "fileFingerprint": fingerprint(&raw), "gameVersions": games, "dependencies": [],
            "downloadUrl": (item.slug != "cerrado").then(|| format!("{}/cf/{name}", self.url)),
            "isServerPack": item.slug == "cursed-walking" && id % 100 == 2,
            "serverPackFileId": (id == 5501).then_some(5502),
        }))
    }

    // ── Hangar ────────────────────────────────────────────────

    fn hangar(&self, item: &Item) -> Value {
        json!({
            "id": item.number, "name": item.title, "namespace": { "owner": "alguien", "slug": item.title },
            "description": item.about, "stats": { "downloads": 120_000 }, "lastUpdated": DATES[1],
            "avatarUrl": self.icon(item),
        })
    }

    fn hangar_release(&self, item: &Item) -> Value {
        let (name, raw) = (format!("{}-1.0.jar", item.slug), addon(item.slug, "1.0"));
        json!({
            "id": item.number * 100, "projectId": item.number, "name": "1.0", "createdAt": DATES[0],
            "channel": { "name": "Release" }, "pluginDependencies": {}, "platformDependencies": { "PAPER": ["26.3"] },
            "downloads": { "PAPER": {
                "fileInfo": { "name": name, "sizeBytes": raw.len(), "sha256Hash": hex(&Sha256::digest(&raw)) },
                "downloadUrl": format!("{}/mods/{name}", self.url),
            }},
        })
    }

    pub fn answer(&self, parts: &[&str], query: &str, body: &Value, late: bool) -> Option<Value> {
        let modrinth = |id: &str| ITEMS.iter().find(|i| i.on('m') && (id == i.slug || id.strip_prefix("id-") == Some(i.slug)));
        let numbered = |id: &str, site: char| ITEMS.iter().find(|i| i.on(site) && id.parse() == Ok(i.number));
        let says = |item: &&Item, text: &str| item.title.to_lowercase().contains(&text.to_lowercase());
        let first = |name: &str| asked(query, name) == "0";
        Some(match parts[..] {
            ["v2", "search"] => {
                let wanted = |i: &&Item| i.on('m') && query.contains(&format!("project_type:{}\"", i.kind));
                let found = ITEMS.iter().filter(|_| first("offset")).filter(wanted).filter(|i| says(i, asked(query, "query")));
                json!({ "hits": found.enumerate().map(|(at, i)| self.modrinth(i, at)).collect::<Vec<_>>() })
            }
            ["v2", "project", id, "version"] => {
                let item = modrinth(id)?;
                let newer = query.contains("26.4");
                if item.slug == "bluemap" && newer && !late {
                    return Some(json!([]));
                }
                json!([self.release(item, if newer { "2.0" } else { "1.0" })])
            }
            ["v2", "project", id] => self.modrinth(modrinth(id)?, 0),
            ["v2", "projects"] => {
                let ids: Vec<String> = serde_json::from_str(asked(query, "ids")).ok()?;
                json!(ids.iter().filter_map(|id| Some(self.modrinth(modrinth(id)?, 0))).collect::<Vec<_>>())
            }
            ["v2", "version", id] => {
                let (slug, version) = id.rsplit_once('-')?;
                self.release(modrinth(slug)?, version)
            }
            ["v2", "version_files"] => {
                let hashes = body["hashes"].as_array()?.iter().filter_map(Value::as_str);
                let found = hashes.filter_map(|h| {
                    let (item, version) = self.known.get(h).filter(|(i, _)| i.on('m'))?;
                    Some((h.to_string(), self.release(item, version)))
                });
                Value::Object(found.collect())
            }
            ["v1", "games", "432"] => json!({ "data": { "id": 432, "name": "Minecraft" } }),
            ["v1", "mods", "search"] => {
                let class = asked(query, "classId");
                let wanted =
                    |i: &&Item| i.on('c') && [("6", "mod"), ("5", "plugin"), ("4471", "modpack")].contains(&(class, i.kind));
                let found =
                    ITEMS.iter().filter(|_| first("index")).filter(wanted).filter(|i| says(i, asked(query, "searchFilter")));
                json!({ "data": found.map(|i| self.curseforge(i)).collect::<Vec<_>>() })
            }
            ["v1", "mods", "files"] => {
                json!({ "data": numbers(body, "fileIds").into_iter().filter_map(|id| self.curseforge_file(id)).collect::<Vec<_>>() })
            }
            ["v1", "mods"] => {
                let found =
                    numbers(body, "modIds").into_iter().filter_map(|id| Some(self.curseforge(numbered(&id.to_string(), 'c')?)));
                json!({ "data": found.collect::<Vec<_>>() })
            }
            ["v1", "mods", id] => json!({ "data": self.curseforge(numbered(id, 'c')?) }),
            ["v1", "mods", id, "description"] => json!({ "data": numbered(id, 'c')?.page }),
            ["v1", "mods", id, "files"] => {
                let item = numbered(id, 'c')?;
                let all = [2, 1].into_iter().filter_map(|n| self.curseforge_file(item.number * 100 + n));
                let fits = |f: &Value| item.kind != "modpack" || item.slug != "mezcla" || f["id"] == 5601;
                json!({ "data": all.filter(fits).collect::<Vec<_>>() })
            }
            ["v1", "fingerprints", "432"] => {
                let found = numbers(body, "fingerprints").into_iter().filter_map(|mark| {
                    let (item, version) = self.marks.get(&(mark as u32)).filter(|(i, _)| i.on('c'))?;
                    Some(json!({ "id": item.number, "file": self.curseforge_file(item.file(version))? }))
                });
                json!({ "data": { "exactMatches": found.collect::<Vec<_>>() } })
            }
            ["api", "v1", "projects"] => {
                let found = ITEMS.iter().filter(|_| first("offset")).filter(|i| i.on('h') && says(i, asked(query, "query")));
                json!({ "result": found.map(|i| self.hangar(i)).collect::<Vec<_>>() })
            }
            ["api", "v1", "projects", id] => self.hangar(numbered(id, 'h')?),
            ["api", "v1", "projects", id, "versions"] => {
                let item = numbered(id, 'h')?;
                json!({ "result": if query.contains("26.4") { vec![] } else { vec![self.hangar_release(item)] } })
            }
            _ => return None,
        })
    }
}

/// El paquete para servidores de un modpack: todo menos Forge, y dentro de una
/// carpeta de más, como el de verdad.
fn server_pack() -> Vec<u8> {
    let root = "Cursed Walking - 1.20.1 - v3.3 Server Pack";
    let (create, jei) = (addon("create", "1.0"), addon("jei", "1.0"));
    let files: [(&str, &[u8]); 8] = [
        ("eula.txt", b"#EULA\neula=false\n"),
        ("forge-auto-install.txt", b"minecraftVersion=1.20.1\nloaderType=Forge\nloaderVersion=47.4.0\n"),
        ("server.jar", b"arranca otra cosa"),
        ("start_server.bat", b"java @user_jvm_args.txt -jar server.jar nogui\r\npause\r\n"),
        ("user_jvm_args.txt", b"# Memoria\r\n-Xms6G\r\n-Xmx6G\r\n-XX:+UseG1GC\r\n"),
        ("config/zombis.toml", b"cuantos = 9\n"),
        ("mods/create-1.0.jar", &create),
        ("mods/jei-1.0.jar", &jei),
    ];
    let files: Vec<(String, &[u8])> = files.iter().map(|(n, b)| (format!("{root}/{n}"), *b)).collect();
    packed(&files.iter().map(|(n, b)| (n.as_str(), *b)).collect::<Vec<_>>())
}

/// Un modpack de CurseForge sin paquete para servidores.
fn curseforge_pack() -> Vec<u8> {
    let manifest = json!({
        "minecraft": { "version": "1.20.1", "modLoaders": [{ "id": "forge-47.4.0", "primary": true }] },
        "manifestType": "minecraftModpack", "manifestVersion": 1, "name": "Mezcla casera", "version": "1.4",
        "files": [
            { "projectID": 7, "fileID": 701, "required": true }, { "projectID": 8, "fileID": 801, "required": true },
            { "projectID": 9, "fileID": 901, "required": true }, { "projectID": 10, "fileID": 1001, "required": true },
        ],
        "overrides": "overrides",
    });
    packed(&[("manifest.json", manifest.to_string().as_bytes()), ("overrides/config/jei.toml", b"recetas = true\n")])
}
