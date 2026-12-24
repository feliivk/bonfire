//! The package that takes the server's mods to the player's launcher: a `.mrpack`. It only carries
//! the list, so it weighs little; the launcher downloads them.

use crate::backup::Zip;
use crate::engine::{Engine, address};
use crate::launchers;
use crate::packs;
use crate::profile::{Kind, Source};
use crate::programs::{Program, Run};
use crate::providers::Provider;
use crate::server::State;
use crate::shortcut::file_name;
use crate::version::Version;
use anyhow::{Context, Result, ensure};
use chrono::Local;
use i18n::t;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};

/// What is needed to build the same Minecraft on another PC.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Kit {
    /// The mod loader version.
    pub loader: String,
    /// The mods that are on Modrinth, each by its published version. That is enough: this way
    /// nobody can slip in an address of their own.
    pub uploads: Vec<String>,
    /// Those that are not, and everyone has to find for themselves.
    #[serde(default)]
    pub others: Vec<String>,
    /// How many there are, even if not all the names fit.
    #[serde(default)]
    pub missing: usize,
}

/// A package already saved.
#[derive(Clone, PartialEq, Debug)]
pub struct KitFile {
    pub path: PathBuf,
    /// What the ones it carries are called, according to their page.
    pub mods: Vec<String>,
    pub others: Vec<String>,
    pub missing: usize,
    /// The launchers on this PC that install it if asked: what tells each one apart, since two may
    /// be called the same, and its name.
    pub launchers: Vec<(String, String)>,
}

impl Kit {
    /// Those that fit in a message along with everything else.
    const UPLOADS: usize = 500;
    const OTHERS: usize = 40;

    /// With a modpack there is no need: the modpack gets installed. And a plugin server is joined
    /// with the usual Minecraft.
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

    /// It arrives from another PC: only what can go in an address or in the window without
    /// surprises is let through.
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

/// The Multiplayer list with the server already added, as Minecraft saves it: an uncompressed NBT.
fn multiplayer(name: &str, address: &str) -> Vec<u8> {
    const END: u8 = 0;
    const TEXT: u8 = 8;
    const LIST: u8 = 9;
    const GROUP: u8 = 10;
    let write = |out: &mut Vec<u8>, text: &str| {
        // Java writes what goes beyond three bytes, such as emojis, its own way.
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
    /// Whether a server of your own needs one.
    pub fn has_kit(&self, id: &str) -> bool {
        self.server(id).is_ok_and(|server| {
            let state = server.state();
            self.kind(&state.record).is_ok_and(|kind| Kit::of(kind, &state).is_some())
        })
    }

    /// The one for a server of your own, since whoever has it plays too.
    pub async fn kit(&self, id: &str) -> Result<KitFile> {
        let server = self.server(id)?;
        let record = server.record();
        let kind = self.kind(&record)?;
        let kit = Kit::of(kind, &server.state()).context(t!("This server has no mods that you need to install to play."))?;
        self.write_kit(kit, kind.source, &record.name, &record.version, &address(record.port)).await
    }

    /// The one for a friend's server, with what it said on connecting.
    pub async fn guest_kit(&self, id: u64) -> Result<KitFile> {
        let view = self.guest(id)?.view();
        let news = view.news.context(t!("Wait until you are connected to your friend."))?;
        let kit = news.kit.context(t!("That server doesn't say which version of each mod it has."))?;
        let source = self.game(&news.game)?.kind(&news.kind)?.source;
        self.write_kit(kit, source, &news.name, &news.version, &view.address.unwrap_or_default()).await
    }

    /// Opens that launcher so it installs it.
    pub async fn install_kit(&self, kit: &KitFile, launcher: &str) -> Result<()> {
        let all = self.installers(&kit.path).await?;
        all.into_iter().find(|(one, _)| one.id() == launcher).context(t!("That launcher is no longer on this PC."))?.1.go()
    }

    async fn installers(&self, pack: &Path) -> Result<Vec<(Program, Run)>> {
        Ok(launchers::installers(&self.programs().await?, pack))
    }

    async fn write_kit(&self, kit: Kit, source: Source, name: &str, version: &str, address: &str) -> Result<KitFile> {
        ensure!(!kit.loader.is_empty(), t!("It's not known which mod loader the server has."));
        ensure!(Version::parse(version).is_some(), t!("It's not known which Minecraft version the server has."));
        let pieces = self.shop().for_players(&kit.uploads).await?;
        ensure!(!pieces.is_empty(), t!("None of those mods are still on Modrinth."));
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
        .context(t!("Couldn't save the package"))?;
        let launchers = self.installers(&path).await?;
        let launchers = launchers.into_iter().map(|(one, _)| (one.id().to_string(), one.name)).collect();
        let mut mods: Vec<String> = pieces.into_iter().map(|p| p.title).collect();
        mods.sort_by_key(|title| title.to_lowercase());
        Ok(KitFile { path, mods, others: kit.others, missing: kit.missing, launchers })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_multiplayer_list_is_minecrafts() {
        let raw = multiplayer("Island 🔥", "127.0.0.1:25565");
        let expected = b"\x0a\x00\x00\x09\x00\x07servers\x0a\x00\x00\x00\x01\x08\x00\x04name\x00\x06Island\x08\x00\x02ip\x00\x0f127.0.0.1:25565\x00\x00";
        assert_eq!(raw, expected);
    }

    #[test]
    fn nothing_odd_from_another_pc_slips_in() {
        let kit = Kit {
            loader: "47.4.0\"},{".into(),
            uploads: vec!["AANobbMI".into(), "../../version".into(), "a\"]&x=[\"b".into(), String::new()],
            others: vec!["One\nmod".into(); 100],
            missing: 0,
        };
        let kit = kit.tidy();
        assert_eq!((kit.loader.as_str(), kit.uploads), ("", vec!["AANobbMI".to_string()]));
        assert_eq!((kit.others.len(), kit.others[0].as_str(), kit.missing), (Kit::OTHERS, "Onemod", 100));
    }
}
