//! What a mod or a plugin says about itself inside its file: the real name, the version, the
//! drawing, what it needs and whether it is only for players.

use anyhow::{Context, Result};
use chrono::{NaiveDate, NaiveDateTime};
use i18n::t;
use serde_json::Value as Json;
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::Path;
use zip::ZipArchive;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct JarInfo {
    pub name: Option<String>,
    pub version: Option<String>,
    pub summary: String,
    pub author: String,
    /// Where the drawing is inside the file.
    pub icon: Option<String>,
    /// When it was compiled, if the file says.
    pub built: Option<NaiveDateTime>,
    pub client_only: bool,
    /// Someone without it can play all the same, according to what it says itself.
    pub one_sided: bool,
    /// The loaders it carries a card for. Empty if it carries none.
    pub loaders: Vec<&'static str>,
    /// What other mods call it. A file may carry several.
    pub ids: Vec<String>,
    /// The ones it carries inside, packed into its own files.
    pub carried: Vec<String>,
    /// What it will not start without, and with which loader.
    pub needs: Vec<(&'static str, String)>,
}

/// No data file of a mod weighs more than this.
const LIMIT: u64 = 4 << 20;
/// Nor do the mods another one carries inside weigh more than this.
const CARRIED: u64 = 64 << 20;
/// Among all those inside, how many are opened and how much they can weigh.
const ROOM: (usize, u64) = (300, 512 << 20);

type Reader = fn(&str) -> Option<JarInfo>;

/// The card for each loader. If there are several, the first gives the name.
const CARDS: [(&str, &str, Reader); 7] = [
    ("META-INF/neoforge.mods.toml", "neoforge", neoforge),
    ("META-INF/mods.toml", "forge", forge),
    ("fabric.mod.json", "fabric", fabric),
    ("quilt.mod.json", "quilt", quilt),
    ("paper-plugin.yml", "paper", bukkit),
    ("plugin.yml", "bukkit", bukkit),
    ("mcmod.info", "forge", old_forge),
];

/// What the loader itself already provides.
const GIVEN: [&str; 11] = [
    "minecraft",
    "java",
    "forge",
    "neoforge",
    "fml",
    "javafml",
    "fabricloader",
    "fabric-loader",
    "quilt_loader",
    "mixinextras",
    "mixin",
];

type Zip<R> = ZipArchive<R>;

fn entry<R: Read + Seek>(zip: &mut Zip<R>, name: &str) -> Option<Vec<u8>> {
    let mut raw = vec![];
    zip.by_name(name).ok()?.take(LIMIT).read_to_end(&mut raw).ok()?;
    Some(raw)
}

fn text<R: Read + Seek>(zip: &mut Zip<R>, name: &str) -> Option<String> {
    entry(zip, name).map(|raw| String::from_utf8_lossy(&raw).trim_start_matches('\u{feff}').to_string())
}

fn open(path: &Path) -> Result<Zip<BufReader<File>>> {
    Ok(ZipArchive::new(BufReader::new(File::open(path)?))?)
}

/// Whether it is a whole Java program. The index goes at the end: a cut off one will not open.
pub fn is_program(path: &Path) -> bool {
    let manifest = open(path).ok().and_then(|mut zip| text(&mut zip, "META-INF/MANIFEST.MF"));
    manifest.is_some_and(|m| m.contains("Main-Class:"))
}

/// What its cards say.
fn cards<R: Read + Seek>(zip: &mut Zip<R>) -> Option<JarInfo> {
    let mut out: Option<JarInfo> = None;
    for (file, loader, understand) in CARDS {
        let Some(mut found) = text(zip, file).and_then(|t| understand(&t)) else { continue };
        found.needs.iter_mut().for_each(|(on, _)| *on = loader);
        found.needs.retain(|(_, id)| !GIVEN.contains(&id.as_str()));
        match &mut out {
            None => out = Some(JarInfo { loaders: vec![loader], ..found }),
            // Old mods sometimes leave their old card, which no longer counts.
            Some(out) if out.loaders.contains(&loader) => {}
            Some(out) => {
                out.loaders.push(loader);
                out.needs.extend(found.needs);
                out.ids.extend(found.ids.into_iter().filter(|id| !out.ids.contains(id)).collect::<Vec<_>>());
            }
        }
    }
    out
}

/// The mods in the files inside, and in those inside them.
fn carried<R: Read + Seek>(zip: &mut Zip<R>, deep: u8, room: &mut (usize, u64)) -> Vec<String> {
    let names = zip.file_names().filter_map(|n| n.ok().map(|n| n.into_owned()));
    let names: Vec<String> = names.filter(|n| n.ends_with(".jar")).collect();
    let mut out = vec![];
    for name in names {
        let mut raw = vec![];
        let Ok(file) = zip.by_name(&name) else { continue };
        if room.0 == 0 || room.1 == 0 {
            break;
        }
        let whole = file.take(CARRIED.min(room.1)).read_to_end(&mut raw);
        *room = (room.0 - 1, room.1.saturating_sub(raw.len() as u64));
        if whole.is_err() {
            continue;
        }
        let Ok(mut inner) = ZipArchive::new(Cursor::new(raw)) else { continue };
        out.extend(cards(&mut inner).map(|c| c.ids).unwrap_or_default());
        if deep > 0 {
            out.extend(carried(&mut inner, deep - 1, room));
        }
    }
    out.sort();
    out.dedup();
    out
}

impl JarInfo {
    /// Whether a server using those loaders can open it. What the file does not say is taken as
    /// fine.
    pub fn fits(&self, loaders: &[String]) -> bool {
        self.loaders.is_empty() || self.loaders.iter().any(|l| loaders.iter().any(|o| o == l))
    }

    /// Going by what it says about itself, whether the player has to carry it too. What also works
    /// as a plugin usually does its job on the server.
    pub fn for_players(&self) -> bool {
        const MODS: [&str; 4] = ["forge", "neoforge", "fabric", "quilt"];
        let modded = !self.loaders.is_empty() && self.loaders.iter().all(|l| MODS.contains(l));
        modded && !self.client_only && !self.one_sided
    }

    /// Whether it is another version of that same mod.
    pub fn same(&self, other: &JarInfo) -> bool {
        self.ids.iter().any(|id| other.ids.contains(id))
    }

    pub fn has(&self, id: &str) -> bool {
        self.ids.iter().chain(&self.carried).any(|own| own.eq_ignore_ascii_case(id))
    }

    /// What it asks for with those loaders.
    pub fn needs_on<'a>(&'a self, loaders: &'a [String]) -> impl Iterator<Item = &'a str> {
        self.needs.iter().filter(|(on, _)| loaders.iter().any(|l| l == on)).map(|(_, id)| id.as_str())
    }
}

pub fn read(path: &Path) -> Result<JarInfo> {
    let mut zip = open(path).with_context(|| t!("Couldn't read {path}", path = path.display()))?;
    let mut info = cards(&mut zip).unwrap_or_default();
    info.carried = carried(&mut zip, 1, &mut ROOM.clone());
    // What is missing may be in the manifest. The version, besides, can be left to be filled in at
    // build time, and then the good one is the one there.
    let unfilled = info.version.as_ref().is_none_or(|v| v.contains("${") || v.is_empty());
    if unfilled || info.name.is_none() {
        let manifest = text(&mut zip, "META-INF/MANIFEST.MF").unwrap_or_default();
        let word = |key: &str| manifest.lines().find_map(|l| some(l.strip_prefix(key)?.strip_prefix(':')?));
        if unfilled {
            info.version = word("Implementation-Version");
        }
        info.name = info.name.or_else(|| word("Specification-Title")).or_else(|| word("Implementation-Title"));
        if info.author.is_empty() {
            info.author = word("Implementation-Vendor").unwrap_or_default();
        }
    }
    info.icon = info.icon.map(|i| i.trim_start_matches("./").trim_start_matches('/').to_string());
    let usual = ["logo.png", "icon.png", "pack.png"].map(String::from);
    info.icon = info.icon.into_iter().chain(usual).find(|name| zip.by_name(name).is_ok());
    info.built = built(&mut zip);
    for text in [&mut info.summary, &mut info.author] {
        *text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    Ok(info)
}

/// The date of the newest file inside. Many are built with a made-up date so they always come out
/// identical, and that one does not count.
fn built<R: Read + Seek>(zip: &mut Zip<R>) -> Option<NaiveDateTime> {
    let mut newest = None;
    for i in 0..zip.len() {
        let Ok(file) = zip.by_index_raw(i) else { continue };
        let at = file.last_modified().and_then(|t| {
            let day = NaiveDate::from_ymd_opt(t.year().into(), t.month().into(), t.day().into())?;
            day.and_hms_opt(t.hour().into(), t.minute().into(), t.second().into())
        });
        newest = newest.max(at);
    }
    let first = NaiveDate::from_ymd_opt(2010, 1, 1)?.and_hms_opt(0, 0, 0)?;
    newest.filter(|at| *at > first)
}

fn some(text: &str) -> Option<String> {
    Some(text.trim().to_string()).filter(|t| !t.is_empty())
}

fn forge(text: &str) -> Option<JarInfo> {
    // Forge requires saying whether it is mandatory.
    toml_card(text, |need| need.get("mandatory").and_then(|m| m.as_bool()) == Some(true))
}

fn neoforge(text: &str) -> Option<JarInfo> {
    // NeoForge takes it as mandatory if nothing is said.
    toml_card(text, |need| match (need.get("type").and_then(|t| t.as_str()), need.get("mandatory").and_then(|m| m.as_bool())) {
        (Some(kind), _) => kind.eq_ignore_ascii_case("required"),
        (None, told) => told.unwrap_or(true),
    })
}

fn toml_card(text: &str, required: fn(&toml::Value) -> bool) -> Option<JarInfo> {
    let data: toml::Table = text.parse().ok()?;
    let mods = data.get("mods")?.as_array()?;
    let first = mods.first()?;
    let id = |one: &toml::Value| Some(one.get("modId")?.as_str()?.to_string());
    let ids: Vec<String> = mods.iter().filter_map(id).collect();
    let all = data.get("dependencies").and_then(|d| d.as_table());
    let on_player =
        |need: &toml::Value| need.get("side").and_then(|s| s.as_str()).is_some_and(|s| s.eq_ignore_ascii_case("client"));
    let needs = all.into_iter().flat_map(|all| all.values()).filter_map(|list| list.as_array()).flatten();
    let needs = needs.filter(|need| required(need) && !on_player(need)).filter_map(id);
    let needs = needs.filter(|need| !ids.contains(need)).map(|need| ("", need)).collect();
    let word = |key: &str| first.get(key).or(data.get(key));
    let string = |key: &str| word(key).and_then(|v| v.as_str()).and_then(some);
    let authors = match word("authors") {
        Some(toml::Value::Array(all)) => all.iter().filter_map(|a| a.as_str()).collect::<Vec<_>>().join(", "),
        Some(other) => other.as_str().unwrap_or_default().to_string(),
        None => String::new(),
    };
    Some(JarInfo {
        name: string("displayName").or_else(|| string("modId")),
        version: string("version"),
        summary: string("description").unwrap_or_default(),
        author: authors,
        icon: string("logoFile"),
        client_only: data.get("clientSideOnly").and_then(|v| v.as_bool()).unwrap_or(false),
        // That is how it says that it is fine if the other side does not have it.
        one_sided: string("displayTest").is_some_and(|t| ["IGNORE_SERVER_VERSION", "IGNORE_ALL_VERSION"].contains(&t.as_str())),
        ids,
        needs,
        ..JarInfo::default()
    })
}

/// Fabric forgives line breaks inside strings; JSON does not.
fn json(text: &str) -> Option<Json> {
    serde_json::from_str(text).ok().or_else(|| {
        let flat: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        serde_json::from_str(&flat).ok()
    })
}

fn people(list: &Json) -> String {
    let one = |p: &Json| p.as_str().or_else(|| p.get("name")?.as_str()).map(str::to_string);
    list.as_array().into_iter().flatten().filter_map(one).collect::<Vec<_>>().join(", ")
}

/// One drawing, or several by size: then, the largest.
fn picture(icon: &Json) -> Option<String> {
    let biggest = || {
        let sizes = icon.as_object()?;
        sizes.iter().max_by_key(|(size, _)| size.parse::<u32>().unwrap_or(0)).and_then(|(_, path)| path.as_str())
    };
    icon.as_str().or_else(biggest).and_then(some)
}

fn fabric(text: &str) -> Option<JarInfo> {
    let data = json(text)?;
    let string = |key: &str| data[key].as_str().and_then(some);
    Some(JarInfo {
        name: string("name").or_else(|| string("id")),
        version: string("version"),
        summary: string("description").unwrap_or_default(),
        author: people(&data["authors"]),
        icon: picture(&data["icon"]),
        client_only: data["environment"] == "client",
        one_sided: data["environment"] == "server",
        ids: [&data["id"]].into_iter().chain(data["provides"].as_array().into_iter().flatten()).filter_map(word).collect(),
        needs: data["depends"].as_object().into_iter().flatten().map(|(id, _)| ("", id.clone())).collect(),
        ..JarInfo::default()
    })
}

fn word(value: &Json) -> Option<String> {
    value.as_str().and_then(some)
}

fn quilt(text: &str) -> Option<JarInfo> {
    let data = json(text)?;
    let (loader, about) = (&data["quilt_loader"], &data["quilt_loader"]["metadata"]);
    Some(JarInfo {
        name: about["name"].as_str().or(loader["id"].as_str()).and_then(some),
        version: loader["version"].as_str().and_then(some),
        summary: about["description"].as_str().unwrap_or_default().into(),
        author: about["contributors"].as_object().map(|c| c.keys().cloned().collect::<Vec<_>>().join(", ")).unwrap_or_default(),
        icon: picture(&about["icon"]),
        client_only: data["minecraft"]["environment"] == "client",
        one_sided: data["minecraft"]["environment"] == "dedicated_server",
        ids: word(&loader["id"]).into_iter().collect(),
        ..JarInfo::default()
    })
}

fn old_forge(text: &str) -> Option<JarInfo> {
    let data = json(text)?;
    let first = data.get(0).or_else(|| data["modList"].get(0))?;
    let string = |key: &str| first[key].as_str().and_then(some);
    Some(JarInfo {
        name: string("name").or_else(|| string("modid")),
        version: string("version"),
        summary: string("description").unwrap_or_default(),
        author: people(&first["authorList"]),
        icon: string("logoFile"),
        ids: string("modid").into_iter().collect(),
        ..JarInfo::default()
    })
}

/// From `plugin.yml` only single lines of the first level are needed.
fn bukkit(text: &str) -> Option<JarInfo> {
    let word = |key: &str| {
        let line = text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))?;
        some(line.trim().trim_matches(['"', '\'']))
    };
    // Lists go on one line, between brackets, or with one dash per line.
    let list = |key: &str| -> Vec<String> {
        let clean = |item: &str| some(item.trim().trim_matches(['"', '\'']));
        match word(key) {
            Some(inline) => inline.trim_matches(['[', ']']).split(',').filter_map(clean).collect(),
            None => {
                let lines = text.lines().skip_while(|l| *l != format!("{key}:")).skip(1);
                lines.map_while(|l| l.trim().strip_prefix("- ")).filter_map(clean).collect()
            }
        }
    };
    Some(JarInfo {
        name: Some(word("name")?),
        ids: word("name").into_iter().collect(),
        needs: list("depend").into_iter().map(|id| ("", id)).collect(),
        version: word("version"),
        summary: word("description").filter(|d| !["|", ">", ">-", "|-"].contains(&d.as_str())).unwrap_or_default(),
        author: word("author").unwrap_or_else(|| list("authors").join(", ")),
        ..JarInfo::default()
    })
}

/// The mod's drawing, small and in PNG.
pub fn picture_of(path: &Path, icon: &str) -> Result<Vec<u8>> {
    let raw = entry(&mut open(path)?, icon).context(t!("The picture is not there."))?;
    crate::art::thumbnail(&raw, 64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn jar(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        // Some tests use the same name at the same time.
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("bonfire-{name}-{}-{made}.jar", std::process::id()));
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        let date = zip::DateTime::from_date_and_time(2025, 11, 3, 10, 20, 30).unwrap();
        for (file, body) in files {
            zip.start_file(*file, SimpleFileOptions::default().last_modified_time(date)).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        crate::tree::tests::zip(files)
    }

    fn info(files: &[(&str, &str)]) -> JarInfo {
        let path = jar(&files[0].0.replace('/', "-"), files);
        let info = read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        info
    }

    #[test]
    fn understands_forge_with_the_version_elsewhere() {
        let toml = "modLoader=\"javafml\"\nlogoFile=\"logo.png\"\n[[mods]]\nmodId=\"clumps\"\nversion=\"${file.jarVersion}\"\n\
                    displayName=\"Clumps\"\nauthors=[\"Jared\",\"Other\"]\ndescription='''\nJoins the\nexperience.\n'''\n";
        let found = info(&[
            ("META-INF/mods.toml", toml),
            ("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nImplementation-Version: 12.0.0.4\r\n"),
            ("logo.png", "x"),
        ]);
        assert_eq!(found.name.as_deref(), Some("Clumps"));
        assert_eq!(found.version.as_deref(), Some("12.0.0.4"));
        assert_eq!((found.summary.as_str(), found.author.as_str()), ("Joins the experience.", "Jared, Other"));
        assert_eq!(found.icon.as_deref(), Some("logo.png"));
        assert_eq!(found.built.unwrap().to_string(), "2025-11-03 10:20:30");
        assert!(!found.client_only);
        assert_eq!((found.ids, found.loaders), (vec!["clumps".to_string()], vec!["forge"]));
    }

    #[test]
    fn knows_what_it_needs_and_what_it_carries_inside() {
        let need = |id: &str, more: &str| format!("[[dependencies.map]]\nmodId=\"{id}\"\n{more}\n");
        let toml = format!(
            "[[mods]]\nmodId=\"map\"\n[[mods]]\nmodId=\"map_extra\"\n{}{}{}{}{}{}",
            need("minecraft", "mandatory=true\nside=\"BOTH\""),
            need("architectury", "mandatory=true"),
            need("pretty", "mandatory=false"),
            need("screen", "mandatory=true\nside=\"CLIENT\""),
            need("map_extra", "mandatory=true"),
            need("library", "mandatory=true\nside=\"BOTH\""),
        );
        let card = |id: &str| format!("{{\"id\":\"{id}\",\"version\":\"1\",\"provides\":[\"{id}-old\"]}}");
        let deep = zip_of(&[("fabric.mod.json", card("deep").as_bytes())]);
        let inner = zip_of(&[("META-INF/mods.toml", b"[[mods]]\nmodId=\"library\"\n"), ("META-INF/jars/h.jar", &deep)]);
        let path = std::env::temp_dir().join(format!("bonfire-inside-{}.jar", std::process::id()));
        std::fs::write(&path, zip_of(&[("META-INF/mods.toml", toml.as_bytes()), ("META-INF/jarjar/b.jar", &inner)])).unwrap();
        let found = read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let (forge, fabric) = (["forge".to_string()], ["fabric".to_string()]);
        assert_eq!(found.ids, ["map", "map_extra"]);
        assert_eq!(found.carried, ["deep", "deep-old", "library"]);
        assert_eq!(found.needs_on(&forge).collect::<Vec<_>>(), ["architectury", "library"]);
        assert!(found.has("Library") && !found.has("architectury"));
        assert_eq!((found.fits(&forge), found.fits(&fabric), found.needs_on(&fabric).count()), (true, false, 0));
        // NeoForge takes it as mandatory if it says nothing.
        let neo = neoforge(
            "[[mods]]\nmodId=\"a\"\n[[dependencies.a]]\nmodId=\"b\"\n[[dependencies.a]]\nmodId=\"c\"\ntype=\"optional\"\n",
        );
        assert_eq!(neo.unwrap().needs, [("", "b".to_string())]);
        // One made for two loaders asks for different things on each.
        let both = info(&[
            ("META-INF/mods.toml", "[[mods]]\nmodId=\"two\"\n[[dependencies.two]]\nmodId=\"cloth_config\"\nmandatory=true\n"),
            ("fabric.mod.json", "{\"id\":\"two\",\"version\":\"1\",\"depends\":{\"cloth-config\":\"*\",\"fabricloader\":\"*\"}}"),
        ]);
        assert_eq!(
            (both.needs_on(&forge).collect::<Vec<_>>(), both.needs_on(&fabric).collect::<Vec<_>>()),
            (vec!["cloth_config"], vec!["cloth-config"])
        );
        assert!(both.same(&JarInfo { ids: vec!["two".into()], ..JarInfo::default() }) && !both.same(&found));
    }

    #[test]
    fn understands_fabric_even_if_not_quite_json() {
        let found = info(&[(
            "fabric.mod.json",
            "{\"id\":\"zoom\",\"version\":\"5.0\",\"name\":\"Zoomify\",\"description\":\"Zooms\nthe view\",\"environment\":\"client\",\
             \"authors\":[{\"name\":\"isXander\"},\"Other\"],\"icon\":{\"16\":\"a.png\",\"128\":\"not-there.png\"}}",
        )]);
        assert_eq!((found.name.as_deref(), found.summary.as_str()), (Some("Zoomify"), "Zooms the view"));
        assert_eq!((found.author.as_str(), found.icon, found.client_only), ("isXander, Other", None, true));
    }

    #[test]
    fn knows_whether_the_player_needs_it_too() {
        let forge = |more: &str| info(&[("META-INF/mods.toml", &format!("[[mods]]\nmodId=\"a\"\n{more}"))]);
        let fabric =
            |side: &str| info(&[("fabric.mod.json", &format!("{{\"id\":\"a\",\"version\":\"1\",\"environment\":\"{side}\"}}"))]);
        assert!(forge("").for_players() && forge("displayTest=\"MATCH_VERSION\"\n").for_players() && fabric("*").for_players());
        assert!(!forge("displayTest=\"IGNORE_SERVER_VERSION\"\n").for_players());
        assert!(!fabric("client").for_players() && !fabric("server").for_players());
        let plugin = ("plugin.yml", "name: Mapa\nversion: 1\n");
        assert!(
            !info(&[plugin]).for_players()
                && !info(&[plugin, ("fabric.mod.json", "{\"id\":\"a\",\"version\":\"1\"}")]).for_players()
        );
        assert!(!info(&[("nothing.txt", "x")]).for_players(), "about what is not known nothing is said");
    }

    #[test]
    fn understands_plugins_and_old_mods() {
        let plugin = info(&[(
            "plugin.yml",
            "name: \"Chunky\"\nversion: 1.4.40\nmain: org.x.Y\ndescription: Generates the map\nauthors:\n  - pop4959\ndepend: [Vault, \"ProtocolLib\"]\ncommands:\n  name: no\n",
        )]);
        assert_eq!(plugin.needs_on(&["bukkit".into()]).collect::<Vec<_>>(), ["Vault", "ProtocolLib"]);
        assert_eq!((plugin.name.as_deref(), plugin.version.as_deref()), (Some("Chunky"), Some("1.4.40")));
        assert_eq!((plugin.summary.as_str(), plugin.author.as_str()), ("Generates the map", "pop4959"));
        let old = info(&[(
            "mcmod.info",
            "[{\"modid\":\"jei\",\"name\":\"Just Enough Items\",\"version\":\"4.16\",\"authorList\":[\"mezz\"]}]",
        )]);
        assert_eq!((old.name.as_deref(), old.author.as_str()), (Some("Just Enough Items"), "mezz"));
        // Some libraries only say it in the manifest.
        let library = info(&[
            (
                "META-INF/MANIFEST.MF",
                "Manifest-Version: 1.0\r\nImplementation-Title: Music Triggers\r\nImplementation-Version: 7.0.4\r\n",
            ),
            ("logo.png", "x"),
        ]);
        assert_eq!((library.name.as_deref(), library.version.as_deref()), (Some("Music Triggers"), Some("7.0.4")));
        assert_eq!(library.icon.as_deref(), Some("logo.png"));
        assert_eq!(info(&[("nothing.txt", "x")]).name, None);
        let broken = jar("broken", &[]);
        std::fs::write(&broken, "this is not a zip").unwrap();
        assert!(read(&broken).is_err());
        std::fs::remove_file(broken).unwrap();
    }
}
