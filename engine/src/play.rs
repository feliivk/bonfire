//! Opening the game from bonfire. With a Prism Launcher instance it goes straight into the server.
//! With any other launcher, the server already shows up on its own in the game's list (see
//! `nearby`), so opening it is enough.

use crate::addons::Addon;
use crate::engine::{Engine, address};
use crate::http::hex;
use crate::launchers::{self, Brief};
use crate::profile::{Profile, Source};
use crate::programs::{Program, Run};
use crate::server::{Phase, State};
use anyhow::{Context, Result, ensure};
use i18n::t;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::cmp::Reverse;
use std::collections::HashSet;
use std::path::PathBuf;

/// Whose the server is.
#[derive(Clone, Debug, PartialEq)]
pub enum Whose {
    Own(String),
    Friend(u64),
}

/// A way to play from this PC.
#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    /// Does not change from one time to another: that way the chosen one is remembered.
    pub id: String,
    /// The instance or, if it does not get straight in, the launcher.
    pub name: String,
    pub launcher: String,
    pub icon: Option<Vec<u8>>,
    /// What it uses to load mods, if it has any.
    pub loader: Option<String>,
    pub mods: usize,
    /// Opens the game inside the server. Otherwise, only opens the launcher.
    pub direct: bool,
    /// The server's mods it is missing or has in another version.
    pub lacks: usize,
    /// It is exactly what the server asks for: it can be opened without asking.
    pub sure: bool,
    run: Run,
}

/// What was played with last time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Played {
    way: String,
    /// If more are missing later, it is worth warning before opening it.
    lacks: usize,
}

/// What the game of whoever joins has to have.
struct Need {
    version: String,
    /// The mod loader. Without it, any of that version can join.
    source: Option<Source>,
    /// The mark of each mod that is also needed there.
    marks: Vec<String>,
}

/// A short fingerprint of a file name: it serves to compare mod lists between two PCs without
/// sending them whole.
fn mark(file: &str) -> String {
    hex(&Sha1::digest(file)[..3])
}

/// Those of the mods whoever joins has to have too.
pub(crate) fn marks(addons: &[Addon]) -> Vec<String> {
    addons.iter().filter(|a| a.for_friends()).map(|a| mark(&a.file)).collect()
}

/// They arrive from another PC.
pub(crate) fn is_mark(text: &str) -> bool {
    text.len() == 6 && text.chars().all(|c| c.is_ascii_hexdigit())
}

impl Need {
    fn own(source: Source, state: &State) -> Need {
        let marks = marks(&state.addons);
        let modded = state.record.pack.is_some() || !marks.is_empty();
        Need { version: state.record.version.clone(), source: Some(source).filter(|s| modded && s.modded()), marks }
    }

    /// What joining with that instance is like, or nothing if it cannot be done.
    fn suits(&self, one: &Brief) -> Option<(usize, bool)> {
        if one.version != self.version || self.source.is_some_and(|s| s != one.source) {
            return None;
        }
        let theirs: HashSet<String> = one.mods.iter().map(|file| mark(file)).collect();
        let lacks = self.marks.iter().filter(|m| !theirs.contains(*m)).count();
        // With less than half, it is another server's one.
        if lacks * 2 > self.marks.len() {
            return None;
        }
        let sure = match self.source {
            Some(_) => lacks == 0 && !self.marks.is_empty(),
            // With Forge, some mods do not let you into places that do not have them.
            None => lacks == 0 && matches!(one.source, Source::Mojang | Source::Fabric),
        };
        Some((lacks, sure))
    }
}

/// What there is on this PC to play with, best first.
fn find(homes: &[PathBuf], programs: &[Program], game: &Profile, need: &Need, address: &str) -> Vec<Way> {
    let mut direct = vec![];
    for home in homes {
        let Some(program) = launchers::opener(home, programs) else { continue };
        for one in launchers::briefs(home) {
            let Some((lacks, sure)) = need.suits(&one) else { continue };
            let folder = one.dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let args = ["--launch", &folder, "--server", address].map(String::from).into();
            let Some(run) = program.with(args) else { continue };
            let loader = game.kinds.iter().find(|k| k.source == one.source && k.source.modded()).map(|k| k.name.to_string());
            let order = (!sure, lacks, one.source.modded() && need.source.is_none(), Reverse(one.played));
            let way = Way {
                id: format!("{}/{folder}", program.flatpak.as_ref().unwrap_or(&program.name)),
                icon: one.icon(),
                name: one.name,
                launcher: program.name.clone(),
                mods: one.mods.len(),
                loader,
                direct: true,
                lacks,
                sure,
                run,
            };
            direct.push((order, way));
        }
    }
    direct.sort_by_key(|(order, _)| *order);
    let mut out: Vec<Way> = direct.into_iter().map(|(_, way)| way).collect();
    for program in game.launchers.iter().flat_map(|name| programs.iter().filter(move |p| p.is(name))) {
        let id = program.id().to_string();
        let Some(run) = program.open().filter(|_| !out.iter().any(|w| w.id == id)) else { continue };
        let (name, launcher) = (program.name.clone(), program.name.clone());
        out.push(Way { id, name, launcher, icon: None, loader: None, mods: 0, direct: false, lacks: 0, sure: false, run });
    }
    out
}

/// Which one to open without asking: the last one used or, if only one really works, that one.
fn usual<'a>(ways: &'a [Way], last: Option<&Played>) -> Option<&'a Way> {
    let known = last.and_then(|last| ways.iter().find(|w| w.id == last.way && w.lacks <= last.lacks));
    // Someone who only opened the launcher will prefer to get straight in as soon as it is
    // possible.
    let known = known.filter(|k| k.direct || !ways.iter().any(|w| w.sure && w.launcher == k.launcher));
    let mut sure = ways.iter().filter(|w| w.sure);
    known.or_else(|| sure.next().filter(|_| sure.next().is_none()))
}

impl Engine {
    /// What is needed to join, where from and what was played with last time.
    fn entry(&self, whose: &Whose) -> Result<(Profile, Need, String, Option<Played>)> {
        match whose {
            Whose::Own(id) => {
                let server = self.server(id)?;
                let state = server.state();
                ensure!(state.phase == Phase::On, t!("Turn on the server first."));
                let record = &state.record;
                let need = Need::own(self.kind(record)?.source, &state);
                Ok((self.game(&record.game)?.clone(), need, address(record.port), record.played.clone()))
            }
            Whose::Friend(id) => {
                let guest = self.guest(*id)?;
                let (_, _, port) = guest.open().context(t!("Your friend's server is not ready yet."))?;
                let (view, last) = (guest.view(), guest.played());
                let news = view.news.context(t!("Wait until you are connected to your friend."))?;
                let game = self.game(&news.game)?.clone();
                let source = game.kind(&news.kind)?.source;
                let modded = source.modded() && (news.pack.is_some() || !news.mods.is_empty());
                let need = Need { version: news.version, source: modded.then_some(source), marks: news.marks };
                Ok((game, need, address(port), last))
            }
        }
    }

    /// Everything on this PC for joining that server.
    pub async fn ways(&self, whose: &Whose) -> Result<Vec<Way>> {
        let (game, need, address, _) = self.entry(whose)?;
        let (programs, places) = (self.programs().await?, self.0.places.clone());
        Ok(tokio::task::spawn_blocking(move || find(&places.instances(), &programs, &game, &need, &address)).await?)
    }

    /// What is installed on this PC.
    pub(crate) async fn programs(&self) -> Result<Vec<Program>> {
        let list = self.0.places.programs;
        Ok(tokio::task::spawn_blocking(move || list.map(|list| list()).unwrap_or_default()).await?)
    }

    /// Opens the game without asking anything, if it is clear what with.
    pub async fn play(&self, whose: &Whose) -> Result<Option<Way>> {
        let ways = self.ways(whose).await?;
        let last = self.entry(whose)?.3;
        let Some(way) = usual(&ways, last.as_ref()).cloned() else { return Ok(None) };
        way.run.go()?;
        self.remember(whose, &way)?;
        Ok(Some(way))
    }

    /// Opens it that way, and next time too.
    pub async fn play_with(&self, whose: &Whose, id: &str) -> Result<Way> {
        // The address may have changed while choosing.
        let way = self.ways(whose).await?.into_iter().find(|w| w.id == id).context(t!("That is no longer on this PC."))?;
        way.run.go()?;
        self.remember(whose, &way)?;
        Ok(way)
    }

    fn remember(&self, whose: &Whose, way: &Way) -> Result<()> {
        let played = Some(Played { way: way.id.clone(), lacks: way.lacks });
        match whose {
            Whose::Own(id) => self.server(id)?.edit(|r| r.played = played),
            Whose::Friend(id) => self.guest_played(*id, played),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::builtin;
    use crate::tree::tests::{put, temp};
    use std::path::Path;

    fn instance(home: &Path, folder: &str, version: &str, loader: Option<(&str, &str)>, mods: &[&str], played: u64) {
        let mut pieces = vec![format!(r#"{{"uid":"net.minecraft","version":"{version}"}}"#)];
        pieces.extend(loader.map(|(uid, version)| format!(r#"{{"uid":"{uid}","version":"{version}"}}"#)));
        put(home, &format!("{folder}/mmc-pack.json"), format!(r#"{{"components":[{}],"formatVersion":1}}"#, pieces.join(",")));
        put(home, &format!("{folder}/instance.cfg"), format!("[General]\nname=The {folder} one\nlastLaunchTime={played}\n"));
        put(home, &format!("{folder}/minecraft/options.txt"), "");
        for file in mods {
            put(home, &format!("{folder}/minecraft/mods/{file}"), "1");
        }
    }

    fn programs() -> Vec<Program> {
        let one = |name: &str| Program {
            name: name.into(),
            path: Some(format!("C:/{name}.exe").into()),
            app: Some(format!("id-{name}")),
            ..Program::default()
        };
        vec![one("Notepad"), one("Modrinth App"), one("Prism Launcher"), one("Uninstall Prism Launcher")]
    }

    fn look(home: &Path, need: &Need) -> Vec<Way> {
        find(&[home.to_path_buf()], &programs(), &builtin().unwrap()[0], need, "127.0.0.1:25570")
    }

    const FORGE: Option<(&str, &str)> = Some(("net.minecraftforge", "47.4.0"));
    const FABRIC: Option<(&str, &str)> = Some(("net.fabricmc.fabric-loader", "0.16.10"));

    #[test]
    fn without_mods_any_of_that_version_works() {
        let home = temp("play-without-mods");
        instance(&home, "old", "1.20.1", None, &[], 5);
        instance(&home, "new", "1.21.1", None, &[], 1);
        instance(&home, "pretty", "1.21.1", FABRIC, &["sodium.jar", "off.jar.disabled"], 9);
        instance(&home, "huge", "1.21.1", Some(("net.neoforged", "21.1.77")), &["create.jar"], 20);
        let need = Need { version: "1.21.1".into(), source: None, marks: vec![] };
        let ways = look(&home, &need);
        let told: Vec<_> = ways.iter().map(|w| (w.name.as_str(), w.direct, w.sure, w.loader.as_deref(), w.mods)).collect();
        assert_eq!(
            told,
            [
                ("The new one", true, true, None, 0),
                ("The pretty one", true, true, Some("Fabric"), 1),
                ("The huge one", true, false, Some("NeoForge"), 1),
                ("Prism Launcher", false, false, None, 0),
                ("Modrinth App", false, false, None, 0),
            ]
        );
        assert_eq!(ways[0].run.program, Path::new("C:/Prism Launcher.exe"));
        assert_eq!(ways[0].run.args, ["--launch", "new", "--server", "127.0.0.1:25570"]);
        assert_eq!(ways[4].run.args, ["shell:AppsFolder\\id-Modrinth App"]);
        // With two that work, it asks; afterwards it remembers.
        assert!(usual(&ways, None).is_none());
        let last = |at: usize| Played { way: ways[at].id.clone(), lacks: 0 };
        assert_eq!(usual(&ways, Some(&last(1))), Some(&ways[1]));
        // Prism can now get straight in; the other app cannot.
        assert_eq!(usual(&ways[1..], Some(&last(3))), Some(&ways[1]));
        assert_eq!(usual(&ways, Some(&last(4))), Some(&ways[4]));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn with_mods_it_has_to_have_the_same_ones() {
        let home = temp("play-with-mods");
        let all = ["create.jar", "jei.jar", "tacz.jar", "zombies.jar"];
        instance(&home, "good", "1.20.1", FORGE, &[&all[..], &["lights.jar"]].concat(), 1);
        instance(&home, "half-done", "1.20.1", FORGE, &all[..3], 2);
        instance(&home, "other", "1.20.1", FORGE, &["jei.jar"], 3);
        instance(&home, "fabric", "1.20.1", FABRIC, &all, 4);
        instance(&home, "no mods", "1.20.1", None, &[], 5);
        let need = Need { version: "1.20.1".into(), source: Some(Source::Forge), marks: all.map(mark).into() };
        let ways = look(&home, &need);
        let told: Vec<_> = ways.iter().filter(|w| w.direct).map(|w| (w.name.as_str(), w.lacks, w.sure)).collect();
        assert_eq!(told, [("The good one", 0, true), ("The half-done one", 1, false)]);
        assert_eq!(usual(&ways, None), Some(&ways[0]));
        // The one chosen despite missing one still counts, until it is missing another.
        let half = Played { way: ways[1].id.clone(), lacks: 1 };
        assert_eq!(usual(&ways, Some(&half)), Some(&ways[1]));
        let before = Played { way: ways[1].id.clone(), lacks: 0 };
        assert_eq!(usual(&ways[1..], Some(&before)), None);
        // A host that does not say which mods it has: nothing is opened without asking.
        let unknown = Need { marks: vec![], ..need };
        assert!(look(&home, &unknown).iter().all(|w| !w.sure));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn each_prism_opens_only_its_own_instances() {
        let root = temp("play-two-prisms");
        let id = "org.prismlauncher.PrismLauncher";
        let homes =
            [".local/share".to_string(), format!(".var/app/{id}/data")].map(|at| root.join(at).join("PrismLauncher/instances"));
        for (home, folder) in homes.iter().zip(["usual", "apart"]) {
            instance(home, folder, "1.21.1", None, &[], 1);
            std::fs::write(home.with_file_name("prismlauncher.cfg"), "").unwrap();
        }
        let usual = Program { name: "Prism Launcher".into(), path: Some("prismlauncher".into()), ..Program::default() };
        let run = ["run", id].map(String::from).into();
        let apart = Program { path: Some("flatpak".into()), before: run, flatpak: Some(id.into()), ..usual.clone() };
        let need = Need { version: "1.21.1".into(), source: None, marks: vec![] };
        let look = |programs: &[Program]| {
            let ways = find(&homes, programs, &builtin().unwrap()[0], &need, "127.0.0.1:25570");
            ways.into_iter().filter(|w| w.direct).map(|w| (w.id, w.run.args.join(" "))).collect::<Vec<_>>()
        };
        let own = ("Prism Launcher/usual".to_string(), "--launch usual --server 127.0.0.1:25570".to_string());
        let other = (format!("{id}/apart"), format!("run {id} --launch apart --server 127.0.0.1:25570"));
        let mut both = look(&[apart.clone(), usual.clone()]);
        both.sort();
        assert_eq!(both, [own.clone(), other.clone()]);
        assert_eq!(look(&[usual]), [own]);
        assert_eq!(look(&[apart]), [other]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_launcher_installs_the_package() {
        let all = launchers::installers(&programs(), Path::new("C:/The island.mrpack"));
        let told: Vec<_> = all.iter().map(|(one, run)| (one.name.as_str(), run.args.join("|"))).collect();
        assert_eq!(
            told,
            [("Prism Launcher", "--import|C:/The island.mrpack".into()), ("Modrinth App", "C:/The island.mrpack".to_string())]
        );
    }

    #[test]
    fn a_mark_does_not_say_which_mod_it_is() {
        assert!(is_mark(&mark("create-1.20.1-0.5.1.jar")) && mark("a.jar") != mark("b.jar"));
        assert!(!is_mark("xyz") && !is_mark("12345\n") && !is_mark("1234567"));
    }
}
