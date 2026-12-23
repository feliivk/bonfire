//! El paquete que lleva los mods del servidor al launcher de quien juega: un
//! `.mrpack`. Solo trae la lista, así que pesa poco; los descarga el launcher.

use crate::backup::Zip;
use crate::engine::{Engine, address};
use crate::launchers;
use crate::packs;
use crate::profile::{Kind, Source};
use crate::programs::Run;
use crate::providers::Provider;
use crate::server::State;
use crate::shortcut::file_name;
use crate::version::Version;
use anyhow::{Context, Result, ensure};
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};

/// Lo que hace falta para armar el mismo Minecraft en otro PC.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Kit {
    /// La versión del cargador de mods.
    pub loader: String,
    /// Los mods que están en Modrinth, cada uno por su versión publicada. Con
    /// eso basta: así nadie puede colar una dirección suya.
    pub uploads: Vec<String>,
    /// Los que no están, y cada quien tiene que buscar.
    #[serde(default)]
    pub others: Vec<String>,
    /// Cuántos son, aunque no quepan todos los nombres.
    #[serde(default)]
    pub missing: usize,
}

/// Un paquete ya guardado.
#[derive(Clone, PartialEq, Debug)]
pub struct KitFile {
    pub path: PathBuf,
    /// Cómo se llaman los que lleva, según su página.
    pub mods: Vec<String>,
    pub others: Vec<String>,
    pub missing: usize,
    /// Los launchers de este PC que lo instalan si se les pide.
    pub launchers: Vec<String>,
}

impl Kit {
    /// Los que caben en un mensaje junto con todo lo demás.
    const UPLOADS: usize = 500;
    const OTHERS: usize = 40;

    /// Con un modpack no hace falta: se instala el modpack. Y a un servidor de
    /// plugins se entra con el Minecraft de siempre.
    pub(crate) fn of(kind: &Kind, state: &State) -> Option<Kit> {
        let record = &state.record;
        if !kind.source.modded() || record.pack.is_some() || !state.addons.iter().any(|a| a.for_friends()) {
            return None;
        }
        let loader = record.loader.clone().or_else(|| Some(record.build.as_ref()?.label.clone())).filter(|l| !l.is_empty())?;
        let (mut uploads, mut others) = (vec![], vec![]);
        for addon in state.addons.iter().filter(|a| a.enabled) {
            match &addon.record {
                Some(r) if r.provider == Provider::Modrinth && !r.upload.is_empty() => uploads.push(r.upload.clone()),
                _ => others.push(addon.title().to_string()),
            }
        }
        let fits = (1..=Self::UPLOADS).contains(&uploads.len());
        fits.then_some(Kit { loader, uploads, missing: others.len(), others })
    }

    /// Llega de otro PC: solo se deja lo que puede ir en una dirección o en la
    /// ventana sin sorpresas.
    pub(crate) fn tidy(mut self) -> Kit {
        let plain = |text: &str| {
            !text.is_empty() && text.len() <= 32 && text.chars().all(|c| c.is_ascii_alphanumeric() || ".+-_".contains(c))
        };
        if !plain(&self.loader) {
            self.loader.clear();
        }
        self.uploads.retain(|id| plain(id));
        self.uploads.truncate(Self::UPLOADS);
        self.missing = self.missing.max(self.others.len());
        self.others.truncate(Self::OTHERS);
        self.others.iter_mut().for_each(|o| *o = tunnel::tidy(o, 60));
        self
    }
}

/// La lista de Multijugador con el servidor ya puesto, como la guarda Minecraft:
/// un NBT sin comprimir.
fn multiplayer(name: &str, address: &str) -> Vec<u8> {
    const END: u8 = 0;
    const TEXT: u8 = 8;
    const LIST: u8 = 9;
    const GROUP: u8 = 10;
    let write = |out: &mut Vec<u8>, text: &str| {
        // Java escribe a su manera lo que pasa de tres bytes, como los emojis.
        let text: String = text.chars().filter(|c| c.len_utf8() < 4 && *c != '\0').take(200).collect();
        let raw = text.trim().as_bytes();
        out.extend((raw.len() as u16).to_be_bytes());
        out.extend(raw);
    };
    let mut out = vec![GROUP, 0, 0, LIST];
    write(&mut out, "servers");
    out.extend([GROUP, 0, 0, 0, 1]);
    for (key, value) in [("name", name), ("ip", address)] {
        out.push(TEXT);
        write(&mut out, key);
        write(&mut out, value);
    }
    out.extend([END, END]);
    out
}

impl Engine {
    /// Si a un servidor propio le hace falta uno.
    pub fn has_kit(&self, id: &str) -> bool {
        self.server(id).is_ok_and(|server| {
            let state = server.state();
            self.kind(&state.record).is_ok_and(|kind| Kit::of(kind, &state).is_some())
        })
    }

    /// El de un servidor propio, que quien lo tiene también juega.
    pub async fn kit(&self, id: &str) -> Result<KitFile> {
        let server = self.server(id)?;
        let record = server.record();
        let kind = self.kind(&record)?;
        let kit = Kit::of(kind, &server.state()).context("Este servidor no lleva mods que haya que instalar para jugar.")?;
        self.write_kit(kit, kind.source, &record.name, &record.version, &address(record.port)).await
    }

    /// El del servidor de un amigo, con lo que contó al conectarse.
    pub async fn guest_kit(&self, id: u64) -> Result<KitFile> {
        let view = self.guest(id)?.view();
        let news = view.news.context("Espera a que se complete la conexión con tu amigo.")?;
        let kit = news.kit.context("Ese servidor no cuenta qué versión lleva de cada mod.")?;
        let source = self.game(&news.game)?.kind(&news.kind)?.source;
        self.write_kit(kit, source, &news.name, &news.version, &view.address.unwrap_or_default()).await
    }

    /// Abre ese launcher para que lo instale.
    pub async fn install_kit(&self, kit: &KitFile, launcher: &str) -> Result<()> {
        let all = self.installers(&kit.path).await?;
        all.into_iter().find(|(name, _)| name == launcher).context("Ese launcher ya no está en este PC.")?.1.go()
    }

    async fn installers(&self, pack: &Path) -> Result<Vec<(String, Run)>> {
        Ok(launchers::installers(&self.programs().await?, pack))
    }

    async fn write_kit(&self, kit: Kit, source: Source, name: &str, version: &str, address: &str) -> Result<KitFile> {
        ensure!(!kit.loader.is_empty(), "No se sabe qué cargador de mods lleva el servidor.");
        ensure!(Version::parse(version).is_some(), "No se sabe qué versión de Minecraft lleva el servidor.");
        let pieces = self.shop().for_players(&kit.uploads).await?;
        ensure!(!pieces.is_empty(), "Ninguno de esos mods sigue en Modrinth.");
        let files = pieces.iter().map(|p| {
            json!({
                "path": format!("mods/{}", p.name), "fileSize": p.size, "downloads": [p.url],
                "hashes": { "sha1": p.sha1, "sha512": p.sha512 }, "env": { "client": "required", "server": "required" },
            })
        });
        let index = json!({
            "formatVersion": 1, "game": "minecraft", "name": name,
            "versionId": Local::now().format("%Y.%m.%d-%H.%M").to_string(),
            "files": files.collect::<Vec<_>>(), "dependencies": packs::dependencies(source, version, &kit.loader)?,
        });
        let folder = self.0.dirs.kits();
        std::fs::create_dir_all(&folder)?;
        let path = folder.join(format!("{}.mrpack", file_name(name)));
        Zip::write(&path, |zip| {
            zip.bytes(packs::INDEX, &serde_json::to_vec_pretty(&index)?)?;
            zip.bytes("overrides/servers.dat", &multiplayer(name, address))
        })
        .context("No se pudo guardar el paquete")?;
        let launchers = self.installers(&path).await?.into_iter().map(|(name, _)| name).collect();
        let mut mods: Vec<String> = pieces.into_iter().map(|p| p.title).collect();
        mods.sort_by_key(|title| title.to_lowercase());
        Ok(KitFile { path, mods, others: kit.others, missing: kit.missing, launchers })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_lista_de_multijugador_es_la_de_minecraft() {
        let raw = multiplayer("Isla 🔥", "127.0.0.1:25565");
        let expected = b"\x0a\x00\x00\x09\x00\x07servers\x0a\x00\x00\x00\x01\x08\x00\x04name\x00\x04Isla\x08\x00\x02ip\x00\x0f127.0.0.1:25565\x00\x00";
        assert_eq!(raw, expected);
    }

    #[test]
    fn no_se_cuela_nada_raro_de_otro_pc() {
        let kit = Kit {
            loader: "47.4.0\"},{".into(),
            uploads: vec!["AANobbMI".into(), "../../version".into(), "a\"]&x=[\"b".into(), String::new()],
            others: vec!["Un\nmod".into(); 100],
            missing: 0,
        };
        let kit = kit.tidy();
        assert_eq!((kit.loader.as_str(), kit.uploads), ("", vec!["AANobbMI".to_string()]));
        assert_eq!((kit.others.len(), kit.others[0].as_str(), kit.missing), (Kit::OTHERS, "Unmod", 100));
    }
}
