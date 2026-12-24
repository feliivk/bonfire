//! The mods part: fake Modrinth and Hangar.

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
    /// Which sites it is on: Modrinth and Hangar. JEI is on neither.
    sites: &'static str,
    /// Friends have to install it too.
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
        "Generates the terrain ahead of time so that exploring does not stutter.",
        "plugin",
        "mh",
        false,
        "pico",
    ),
    Item {
        page: "# Simple Voice Chat\n\n<center>Talk to whoever is **near you** inside the game.</center>\n\n\
               ![logo](https://x.invalid/logo.png)\n\n## What it brings\n\n- Proximity voice\n- Private groups\n- A button to mute yourself\n\n\
               ## Before you start\n\nYour friends have to [install](https://x.invalid) it too.",
        ..item(
            2,
            "voicechat",
            "Simple Voice Chat",
            "Talk to whoever is near you inside the game.",
            "plugin",
            "m",
            true,
            "corazon",
        )
    },
    item(3, "bluemap", "BlueMap", "A 3D map of the world that opens in the browser.", "plugin", "m", false, "castillo"),
    item(4, "library", "Common library", "Pieces that other plugins use.", "plugin", "m", false, "engranaje"),
    item(5, "essentialsx", "EssentialsX", "Homes, trips and greetings with short commands.", "plugin", "h", false, "house"),
    item(6, "lithium", "Lithium", "Makes the server work less without changing the game.", "mod", "m", false, "pocion"),
    item(7, "create", "Create", "Machines, gears and trains.", "mod", "m", true, "engranaje"),
    item(8, "jei", "Just Enough Items (JEI)", "Shows all the recipes of the game.", "mod", "", true, "estrella"),
    item(9, "sodium", "Sodium", "More frames per second.", "mod", "m", true, "gema"),
    item(50, "adventure", "Light adventure", "A short walk with few mods.", "modpack", "m", true, "barco"),
];

/// The file of a mod or a plugin, with its data inside.
pub fn addon(slug: &str, version: &str) -> Vec<u8> {
    let item = ITEMS.iter().find(|i| i.slug == slug).expect("that mod does not exist");
    let logo = art::png(&art::icon(&Icon::Drawing(item.icon.into()), Flame::default(), None)).unwrap();
    // With some weight, to see the progress.
    let filling = vec![7u8; 300_000];
    let mut files: Vec<(&str, Vec<u8>)> = vec![("logo.png", logo), ("data.bin", filling)];
    let Item { title, about, .. } = item;
    if item.kind == "plugin" {
        files.push((
            "plugin.yml",
            format!("name: {slug}\nversion: {version}\ndescription: {about}\nauthor: someone\n").into_bytes(),
        ));
    } else {
        let client = if slug == "sodium" { "client" } else { "*" };
        let fabric = json!({
            "id": slug, "version": version, "name": title, "description": about, "authors": ["someone"],
            "icon": "logo.png", "environment": client,
        });
        let forge = format!(
            "clientSideOnly={}\n[[mods]]\nmodId=\"{slug}\"\nversion=\"{version}\"\ndisplayName=\"{title}\"\nlogoFile=\"logo.png\"\n\
             authors=\"someone\"\ndescription='''{about}'''\n",
            slug == "sodium"
        );
        files.push(("fabric.mod.json", fabric.to_string().into_bytes()));
        files.push(("META-INF/mods.toml", forge.into_bytes()));
    }
    packed(&files.iter().map(|(n, b)| (*n, b.as_slice())).collect::<Vec<_>>())
}

/// The voice and map plugins, which open a port each.
pub fn side_mods(files: &std::path::Path) {
    for slug in ["voicechat", "bluemap"] {
        super::put(&files.join("plugins"), &format!("{slug}-1.0.jar"), addon(slug, "1.0"));
    }
}

pub struct Shelf {
    url: String,
    /// For each hash, which file it is.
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

/// The modpack numbers its own way.
fn pack_number(version: &str) -> &'static str {
    if version == "1.0" { "3.1" } else { "3.2" }
}

/// What `key=value` asks for in an address.
fn asked<'a>(query: &'a str, name: &str) -> &'a str {
    query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('=')).unwrap_or("")
}

/// Like the real ones, it rejects an order it does not know. The ones that are not its own come out
/// reversed, so it shows.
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
        if let Some(slug) = path.strip_prefix("/icons/") {
            let item = ITEMS.iter().find(|i| Some(i.slug) == slug.strip_suffix(".png"))?;
            return art::png(&art::icon(&Icon::Drawing(item.icon.into()), Flame::default(), None)).ok();
        }
        if let Some(id) = path.strip_prefix("/api/v1/pages/main/") {
            let item = ITEMS.iter().find(|i| i.on('h') && id.parse() == Ok(i.number))?;
            return Some(format!("# {}\n\n{}", item.title, item.about).into_bytes());
        }
        let name = path.strip_prefix("/mods/")?;
        if let Some(version) = name.strip_prefix("adventure-").and_then(|n| n.strip_suffix(".mrpack")) {
            return Some(self.modrinth_pack(version));
        }
        let (slug, version) = name.strip_suffix(".jar")?.rsplit_once('-')?;
        ITEMS.iter().any(|i| i.slug == slug).then(|| addon(slug, version))
    }

    /// A small modpack for Fabric, with a mod a server does not need. In the second version one
    /// changes, another goes and another arrives.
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
        // It also tries to bring its own people, in the list and inside.
        let mut banned = file("lithium", version, "required");
        banned["path"] = "Banned-ips.json".into();
        let index = json!({
            "formatVersion": 1, "game": "minecraft", "versionId": pack_number(version), "name": "Light adventure",
            "files": [file("lithium", version, "required"), file(other, "1.0", "required"), file("sodium", "1.0", "unsupported"), banned],
            "dependencies": { "minecraft": "26.3", "fabric-loader": "0.20.1" },
        });
        packed(&[
            ("modrinth.index.json", index.to_string().as_bytes()),
            ("overrides/config/create.toml", b"trenes = true\n"),
            ("overrides/server.properties", b"motd=Out for a walk\ndifficulty=hard\n"),
            ("overrides/ops.json", br#"[{ "uuid": "0-3", "name": "Stranger", "level": 4 }]"#),
            ("server-overrides/Whitelist.json", b"[]"),
            ("overrides/ops.txt", b"Stranger"),
            ("client-overrides/options.txt", b"fov:90\n"),
        ])
    }

    fn icon(&self, item: &Item) -> String {
        format!("{}/icons/{}.png", self.url, item.slug)
    }

    // ── Modrinth ────────────────────────────────────────────────────

    fn modrinth(&self, item: &Item, at: usize) -> Value {
        json!({
            "project_id": format!("id-{}", item.slug), "id": format!("id-{}", item.slug), "slug": item.slug,
            "title": item.title, "description": item.about, "author": "someone", "project_type": item.kind,
            "downloads": 4_200_000 / (at * at + 1), "client_side": if item.both { "required" } else { "unsupported" },
            "icon_url": self.icon(item), "date_modified": DATES[1], "updated": DATES[1], "body": item.page,
            "source_url": format!("https://github.com/someone/{}", item.slug), "issues_url": null, "wiki_url": null, "discord_url": null,
        })
    }

    fn release(&self, item: &Item, version: &str) -> Value {
        let (name, raw) = match item.kind {
            "modpack" => (format!("adventure-{version}.mrpack"), self.modrinth_pack(version)),
            _ => (format!("{}-{version}.jar", item.slug), addon(item.slug, version)),
        };
        let needs = match item.slug {
            "voicechat" => json!([
                { "project_id": "id-library", "dependency_type": "required" },
                { "project_id": "id-chunky", "dependency_type": "optional" },
            ]),
            // They need each other: it must not go around in circles.
            "library" => json!([{ "project_id": "id-voicechat", "dependency_type": "required" }]),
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

    // ── Hangar ──────────────────────────────────────────────────────

    fn hangar(&self, item: &Item) -> Value {
        json!({
            "id": item.number, "name": item.title, "namespace": { "owner": "someone", "slug": item.title },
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
                // Create has two for the same Minecraft.
                match item.slug {
                    "create" => json!(["2.0", "1.0"].map(|v| self.release(item, v))),
                    "adventure" if late => json!(["2.0", "1.0"].map(|v| self.release(item, v))),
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
