//! Lo que un mod o un plugin dice de sí mismo dentro de su archivo: el nombre
//! de verdad, la versión, el dibujo y si es solo para quien juega.

use anyhow::{Context, Result};
use chrono::{NaiveDate, NaiveDateTime};
use serde_json::Value as Json;
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;
use zip::ZipArchive;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct JarInfo {
    pub name: Option<String>,
    pub version: Option<String>,
    pub summary: String,
    pub author: String,
    /// Dónde está el dibujo dentro del archivo.
    pub icon: Option<String>,
    /// Cuándo se compiló, si el archivo lo dice.
    pub built: Option<NaiveDateTime>,
    pub client_only: bool,
}

/// Ningún archivo de datos de un mod pesa más que esto.
const LIMIT: u64 = 4 << 20;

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

pub fn read(path: &Path) -> Result<JarInfo> {
    let mut zip = open(path).with_context(|| format!("No se pudo leer {}", path.display()))?;
    let mut info = JarInfo::default();
    for (file, understand) in [
        ("META-INF/neoforge.mods.toml", forge as fn(&str) -> Option<JarInfo>),
        ("META-INF/mods.toml", forge),
        ("fabric.mod.json", fabric),
        ("quilt.mod.json", quilt),
        ("paper-plugin.yml", bukkit),
        ("plugin.yml", bukkit),
        ("mcmod.info", old_forge),
    ] {
        if let Some(found) = text(&mut zip, file).and_then(|t| understand(&t)) {
            info = found;
            break;
        }
    }
    // Lo que falte puede estar en el manifiesto. La versión, además, se puede
    // dejar para rellenar al compilar, y entonces la buena es la de ahí.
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

/// La fecha del archivo más nuevo de dentro. Muchos se compilan con una fecha
/// inventada para que salgan siempre iguales, y esa no cuenta.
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
    let data: toml::Table = text.parse().ok()?;
    let first = data.get("mods")?.as_array()?.first()?;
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
        built: None,
        client_only: data.get("clientSideOnly").and_then(|v| v.as_bool()).unwrap_or(false),
    })
}

/// Fabric perdona los saltos de línea dentro de los textos; JSON, no.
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

/// Un dibujo, o varios según el tamaño: entonces, el más grande.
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
        built: None,
        client_only: data["environment"] == "client",
    })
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
        built: None,
        client_only: data["minecraft"]["environment"] == "client",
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
        built: None,
        client_only: false,
    })
}

/// De `plugin.yml` solo hacen falta líneas sueltas del primer nivel.
fn bukkit(text: &str) -> Option<JarInfo> {
    let word = |key: &str| {
        let line = text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))?;
        some(line.trim().trim_matches(['"', '\'']))
    };
    let list = |key: &str| {
        let inline = word(key).map(|l| l.trim_matches(['[', ']']).replace(['"', '\''], ""));
        inline.or_else(|| {
            let mut lines = text.lines().skip_while(|l| *l != format!("{key}:")).skip(1);
            let first = lines.next()?.trim().strip_prefix("- ")?;
            some(first.trim_matches(['"', '\'']))
        })
    };
    Some(JarInfo {
        name: Some(word("name")?),
        version: word("version"),
        summary: word("description").filter(|d| !["|", ">", ">-", "|-"].contains(&d.as_str())).unwrap_or_default(),
        author: word("author").or_else(|| list("authors")).unwrap_or_default(),
        ..JarInfo::default()
    })
}

/// El dibujo del mod, pequeño y en PNG.
pub fn picture_of(path: &Path, icon: &str) -> Result<Vec<u8>> {
    let raw = entry(&mut open(path)?, icon).context("El dibujo no está.")?;
    crate::art::thumbnail(&raw, 64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn jar(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("bonfire-{name}-{}.jar", std::process::id()));
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        let date = zip::DateTime::from_date_and_time(2025, 11, 3, 10, 20, 30).unwrap();
        for (file, body) in files {
            zip.start_file(*file, SimpleFileOptions::default().last_modified_time(date)).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    fn info(files: &[(&str, &str)]) -> JarInfo {
        let path = jar(&files[0].0.replace('/', "-"), files);
        let info = read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        info
    }

    #[test]
    fn entiende_forge_con_la_version_en_otro_sitio() {
        let toml = "modLoader=\"javafml\"\nlogoFile=\"logo.png\"\n[[mods]]\nmodId=\"clumps\"\nversion=\"${file.jarVersion}\"\n\
                    displayName=\"Clumps\"\nauthors=[\"Jared\",\"Otro\"]\ndescription='''\nJunta la\nexperiencia.\n'''\n";
        let found = info(&[
            ("META-INF/mods.toml", toml),
            ("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nImplementation-Version: 12.0.0.4\r\n"),
            ("logo.png", "x"),
        ]);
        assert_eq!(found.name.as_deref(), Some("Clumps"));
        assert_eq!(found.version.as_deref(), Some("12.0.0.4"));
        assert_eq!((found.summary.as_str(), found.author.as_str()), ("Junta la experiencia.", "Jared, Otro"));
        assert_eq!(found.icon.as_deref(), Some("logo.png"));
        assert_eq!(found.built.unwrap().to_string(), "2025-11-03 10:20:30");
        assert!(!found.client_only);
    }

    #[test]
    fn entiende_fabric_aunque_no_sea_json_del_todo() {
        let found = info(&[(
            "fabric.mod.json",
            "{\"id\":\"zoom\",\"version\":\"5.0\",\"name\":\"Zoomify\",\"description\":\"Acerca\nla vista\",\"environment\":\"client\",\
             \"authors\":[{\"name\":\"isXander\"},\"Otra\"],\"icon\":{\"16\":\"a.png\",\"128\":\"no-existe.png\"}}",
        )]);
        assert_eq!((found.name.as_deref(), found.summary.as_str()), (Some("Zoomify"), "Acerca la vista"));
        assert_eq!((found.author.as_str(), found.icon, found.client_only), ("isXander, Otra", None, true));
    }

    #[test]
    fn entiende_plugins_y_los_mods_viejos() {
        let plugin = info(&[(
            "plugin.yml",
            "name: \"Chunky\"\nversion: 1.4.40\nmain: org.x.Y\ndescription: Genera el mapa\nauthors:\n  - pop4959\ncommands:\n  name: no\n",
        )]);
        assert_eq!((plugin.name.as_deref(), plugin.version.as_deref()), (Some("Chunky"), Some("1.4.40")));
        assert_eq!((plugin.summary.as_str(), plugin.author.as_str()), ("Genera el mapa", "pop4959"));
        let old = info(&[(
            "mcmod.info",
            "[{\"modid\":\"jei\",\"name\":\"Just Enough Items\",\"version\":\"4.16\",\"authorList\":[\"mezz\"]}]",
        )]);
        assert_eq!((old.name.as_deref(), old.author.as_str()), (Some("Just Enough Items"), "mezz"));
        // Algunas bibliotecas solo lo cuentan en el manifiesto.
        let library = info(&[
            (
                "META-INF/MANIFEST.MF",
                "Manifest-Version: 1.0\r\nImplementation-Title: Music Triggers\r\nImplementation-Version: 7.0.4\r\n",
            ),
            ("logo.png", "x"),
        ]);
        assert_eq!((library.name.as_deref(), library.version.as_deref()), (Some("Music Triggers"), Some("7.0.4")));
        assert_eq!(library.icon.as_deref(), Some("logo.png"));
        assert_eq!(info(&[("nada.txt", "x")]).name, None);
        let broken = jar("roto", &[]);
        std::fs::write(&broken, "esto no es un zip").unwrap();
        assert!(read(&broken).is_err());
        std::fs::remove_file(broken).unwrap();
    }
}
