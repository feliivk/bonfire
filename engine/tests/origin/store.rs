//! La parte de los mods: Modrinth y Hangar de mentira.

use super::{hex, packed};
use engine::art::{self, Flame, Icon};
use serde_json::{Value, json};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::collections::HashMap;

struct Item {
    number: u64,
    slug: &'static str,
    title: &'static str,
    about: &'static str,
    kind: &'static str,
    /// En qué sitios está: Modrinth y Hangar. JEI no está en ninguno de los dos.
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

const ITEMS: [Item; 10] = [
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
    item(7, "create", "Create", "Máquinas, engranajes y trenes.", "mod", "m", true, "engranaje"),
    item(8, "jei", "Just Enough Items (JEI)", "Enseña todas las recetas del juego.", "mod", "", true, "estrella"),
    item(9, "sodium", "Sodium", "Más imágenes por segundo.", "mod", "m", true, "gema"),
    item(50, "aventura", "Aventura ligera", "Un paseo corto con pocos mods.", "modpack", "m", true, "barco"),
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

/// Los plugins de voz y de mapa, que abren un puerto cada uno.
pub fn side_mods(files: &std::path::Path) {
    for slug in ["voicechat", "bluemap"] {
        super::put(&files.join("plugins"), &format!("{slug}-1.0.jar"), addon(slug, "1.0"));
    }
}

pub struct Shelf {
    url: String,
    /// De cada huella, qué archivo es.
    known: HashMap<String, (&'static Item, &'static str)>,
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
}

/// El modpack numera a su manera.
fn pack_number(version: &str) -> &'static str {
    if version == "1.0" { "3.1" } else { "3.2" }
}

/// Lo que pide `clave=valor` en una dirección.
fn asked<'a>(query: &'a str, name: &str) -> &'a str {
    query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('=')).unwrap_or("")
}

/// Como los de verdad, un orden que no conoce lo rechaza. Los que no son el suyo
/// salen al revés, para que se note.
fn sorted(mut all: Vec<Value>, usual: &[&str], reversed: &[&str], order: &str) -> Option<Vec<Value>> {
    if reversed.contains(&order) {
        all.reverse();
        return Some(all);
    }
    usual.contains(&order).then_some(all)
}

impl Shelf {
    pub fn new(url: &str) -> Shelf {
        let mut known = HashMap::new();
        for item in ITEMS.iter().filter(|i| i.kind != "modpack") {
            for version in VERSIONS {
                known.insert(hex(&Sha512::digest(addon(item.slug, version))), (item, version));
            }
        }
        Shelf { url: url.into(), known }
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
        let name = path.strip_prefix("/mods/")?;
        if let Some(version) = name.strip_prefix("aventura-").and_then(|n| n.strip_suffix(".mrpack")) {
            return Some(self.modrinth_pack(version));
        }
        let (slug, version) = name.strip_suffix(".jar")?.rsplit_once('-')?;
        ITEMS.iter().any(|i| i.slug == slug).then(|| addon(slug, version))
    }

    /// Un modpack pequeño para Fabric, con un mod que en un servidor sobra. En la
    /// segunda versión cambia uno, se va otro y llega otro.
    fn modrinth_pack(&self, version: &str) -> Vec<u8> {
        let file = |slug: &str, version: &str, server: &str| {
            let raw = addon(slug, version);
            json!({
                "path": format!("mods/{slug}-{version}.jar"), "env": { "client": "required", "server": server },
                "hashes": { "sha1": hex(&Sha1::digest(&raw)), "sha512": hex(&Sha512::digest(&raw)) },
                "downloads": [format!("{}/mods/{slug}-{version}.jar", self.url)], "fileSize": raw.len(),
            })
        };
        let other = if version == "1.0" { "create" } else { "jei" };
        let index = json!({
            "formatVersion": 1, "game": "minecraft", "versionId": pack_number(version), "name": "Aventura ligera",
            "files": [file("lithium", version, "required"), file(other, "1.0", "required"), file("sodium", "1.0", "unsupported")],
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
            "modpack" => (format!("aventura-{version}.mrpack"), self.modrinth_pack(version)),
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
            "version_number": if item.kind == "modpack" { pack_number(version) } else { version }, "version_type": "release",
            "date_published": date(version), "game_versions": ["26.3"], "dependencies": needs,
            "loaders": [if item.kind == "plugin" { "paper" } else { "fabric" }],
            "files": [{
                "url": format!("{}/mods/{name}", self.url), "filename": name, "primary": true, "size": raw.len(),
                "hashes": { "sha1": hex(&Sha1::digest(&raw)), "sha512": hex(&Sha512::digest(&raw)) },
            }],
        })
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
                let hits = found.enumerate().map(|(at, i)| self.modrinth(i, at)).collect();
                let order = asked(query, "index");
                json!({ "hits": sorted(hits, &["relevance", "downloads"], &["follows", "updated", "newest"], order)? })
            }
            ["v2", "project", id, "version"] => {
                let item = modrinth(id)?;
                let newer = query.contains("26.4");
                if item.slug == "bluemap" && newer && !late {
                    return Some(json!([]));
                }
                // Create tiene dos para el mismo Minecraft.
                match item.slug {
                    "create" => json!(["2.0", "1.0"].map(|v| self.release(item, v))),
                    "aventura" if late => json!(["2.0", "1.0"].map(|v| self.release(item, v))),
                    _ => json!([self.release(item, if newer { "2.0" } else { "1.0" })]),
                }
            }
            ["v2", "project", id] => self.modrinth(modrinth(id)?, 0),
            ["v2", "projects"] => {
                let ids: Vec<String> = serde_json::from_str(asked(query, "ids")).ok()?;
                json!(ids.iter().filter_map(|id| Some(self.modrinth(modrinth(id)?, 0))).collect::<Vec<_>>())
            }
            ["v2", "versions"] => {
                let ids: Vec<String> = serde_json::from_str(asked(query, "ids")).ok()?;
                let one = |id: &String| {
                    let (slug, version) = id.rsplit_once('-')?;
                    Some(self.release(modrinth(slug)?, version))
                };
                json!(ids.iter().filter_map(one).collect::<Vec<_>>())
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
            ["api", "v1", "projects"] => {
                let found = ITEMS.iter().filter(|_| first("offset")).filter(|i| i.on('h') && says(i, asked(query, "query")));
                let result = found.map(|i| self.hangar(i)).collect();
                json!({ "result": sorted(result, &["-downloads"], &["-stars", "-updated", "-newest"], asked(query, "sort"))? })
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
