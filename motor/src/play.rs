//! Abrir el juego desde bonfire. Con una instancia de Prism Launcher se entra
//! directo en el servidor. Con cualquier otro launcher, el servidor ya sale solo
//! en la lista del juego (ver `nearby`), así que basta con abrirlo.

use crate::addons::Addon;
use crate::engine::{Engine, address};
use crate::http::hex;
use crate::launchers::{self, Brief};
use crate::profile::{Profile, Source};
use crate::programs::{Program, Run};
use crate::server::{Phase, State};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::cmp::Reverse;
use std::collections::HashSet;
use std::path::PathBuf;

/// De quién es el servidor.
#[derive(Clone, Debug, PartialEq)]
pub enum Whose {
    Own(String),
    Friend(u64),
}

/// Una forma de jugar desde este PC.
#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    /// No cambia de una vez a otra: así se recuerda la elegida.
    pub id: String,
    /// La instancia o, si no entra directo, el launcher.
    pub name: String,
    pub launcher: String,
    pub icon: Option<Vec<u8>>,
    /// Lo que usa para cargar mods, si lleva algo.
    pub loader: Option<String>,
    pub mods: usize,
    /// Abre el juego dentro del servidor. Si no, solo abre el launcher.
    pub direct: bool,
    /// Los mods del servidor que le faltan o que tiene en otra versión.
    pub lacks: usize,
    /// Es justo lo que pide el servidor: se puede abrir sin preguntar.
    pub sure: bool,
    run: Run,
}

/// Con qué se jugó la última vez.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Played {
    way: String,
    /// Si después le faltan más, conviene avisar antes de abrirlo.
    lacks: usize,
}

/// Lo que tiene que llevar el juego de quien entra.
struct Need {
    version: String,
    /// El cargador de mods. Sin él se entra con cualquiera de esa versión.
    source: Option<Source>,
    /// La marca de cada mod que también hace falta allí.
    marks: Vec<String>,
}

/// Una huella corta del nombre de un archivo: sirve para comparar listas de
/// mods entre dos PC sin mandarlas enteras.
fn mark(file: &str) -> String {
    hex(&Sha1::digest(file)[..3])
}

/// Las de los mods que también tiene que llevar quien entra.
pub(crate) fn marks(addons: &[Addon]) -> Vec<String> {
    addons.iter().filter(|a| a.for_friends()).map(|a| mark(&a.file)).collect()
}

/// Llegan de otro PC.
pub(crate) fn is_mark(text: &str) -> bool {
    text.len() == 6 && text.chars().all(|c| c.is_ascii_hexdigit())
}

impl Need {
    fn own(source: Source, state: &State) -> Need {
        let marks = marks(&state.addons);
        let modded = state.record.pack.is_some() || !marks.is_empty();
        Need { version: state.record.version.clone(), source: Some(source).filter(|s| modded && s.modded()), marks }
    }

    /// Cómo es entrar con esa instancia, o nada si no se puede.
    fn suits(&self, one: &Brief) -> Option<(usize, bool)> {
        if one.version != self.version || self.source.is_some_and(|s| s != one.source) {
            return None;
        }
        let theirs: HashSet<String> = one.mods.iter().map(|file| mark(file)).collect();
        let lacks = self.marks.iter().filter(|m| !theirs.contains(*m)).count();
        // Con menos de la mitad, es la de otro servidor.
        if lacks * 2 > self.marks.len() {
            return None;
        }
        let sure = match self.source {
            Some(_) => lacks == 0 && !self.marks.is_empty(),
            // Con Forge, algunos mods no dejan entrar donde no están.
            None => lacks == 0 && matches!(one.source, Source::Mojang | Source::Fabric),
        };
        Some((lacks, sure))
    }
}

/// Lo que hay en este PC para jugar, lo mejor primero.
fn find(homes: &[PathBuf], programs: &[Program], game: &Profile, need: &Need, address: &str) -> Vec<Way> {
    let mut direct = vec![];
    for home in homes {
        let Some(program) = launchers::opener(home, programs) else { continue };
        for one in launchers::briefs(home) {
            let Some((lacks, sure)) = need.suits(&one) else { continue };
            let folder = one.dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let args = ["--launch", &folder, "--server", address].map(String::from).into();
            let Some(run) = program.with(args) else { continue };
            let loader = game.kinds.iter().find(|k| k.source == one.source && k.source.modded()).map(|k| k.name.clone());
            let order = (!sure, lacks, one.source.modded() && need.source.is_none(), Reverse(one.played));
            let way = Way {
                id: format!("{}/{folder}", program.name),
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
        let id = program.app.clone().unwrap_or_else(|| program.name.clone());
        let Some(run) = program.open().filter(|_| !out.iter().any(|w| w.id == id)) else { continue };
        let (name, launcher) = (program.name.clone(), program.name.clone());
        out.push(Way { id, name, launcher, icon: None, loader: None, mods: 0, direct: false, lacks: 0, sure: false, run });
    }
    out
}

/// Con cuál abrir sin preguntar: la última que se usó o, si solo hay una que
/// sirva de verdad, esa.
fn usual<'a>(ways: &'a [Way], last: Option<&Played>) -> Option<&'a Way> {
    let known = last.and_then(|last| ways.iter().find(|w| w.id == last.way && w.lacks <= last.lacks));
    // Quien solo abría el launcher preferirá entrar directo en cuanto se pueda.
    let known = known.filter(|k| k.direct || !ways.iter().any(|w| w.sure && w.launcher == k.launcher));
    let mut sure = ways.iter().filter(|w| w.sure);
    known.or_else(|| sure.next().filter(|_| sure.next().is_none()))
}

impl Engine {
    /// Qué hace falta para entrar, por dónde y con qué se jugó la última vez.
    fn entry(&self, whose: &Whose) -> Result<(Profile, Need, String, Option<Played>)> {
        match whose {
            Whose::Own(id) => {
                let server = self.server(id)?;
                let state = server.state();
                ensure!(state.phase == Phase::On, "Enciende el servidor primero.");
                let record = &state.record;
                let need = Need::own(self.kind(record)?.source, &state);
                Ok((self.game(&record.game)?.clone(), need, address(record.port), record.played.clone()))
            }
            Whose::Friend(id) => {
                let guest = self.guest(*id)?;
                let (_, _, port) = guest.open().context("El servidor de tu amigo todavía no está listo.")?;
                let (view, last) = (guest.view(), guest.played());
                let news = view.news.context("Espera a que se complete la conexión con tu amigo.")?;
                let game = self.game(&news.game)?.clone();
                let source = game.kind(&news.kind)?.source;
                let modded = source.modded() && (news.pack.is_some() || !news.mods.is_empty());
                let need = Need { version: news.version, source: modded.then_some(source), marks: news.marks };
                Ok((game, need, address(port), last))
            }
        }
    }

    /// Todo lo que hay en este PC para entrar en ese servidor.
    pub async fn ways(&self, whose: &Whose) -> Result<Vec<Way>> {
        let (game, need, address, _) = self.entry(whose)?;
        let (programs, homes) = (self.programs().await?, self.0.places.launchers.clone());
        Ok(tokio::task::spawn_blocking(move || find(&homes, &programs, &game, &need, &address)).await?)
    }

    /// Lo que hay instalado en este PC.
    pub(crate) async fn programs(&self) -> Result<Vec<Program>> {
        let list = self.0.places.programs;
        Ok(tokio::task::spawn_blocking(move || list.map(|list| list()).unwrap_or_default()).await?)
    }

    /// Abre el juego sin preguntar nada, si está claro con qué.
    pub async fn play(&self, whose: &Whose) -> Result<Option<Way>> {
        let ways = self.ways(whose).await?;
        let last = self.entry(whose)?.3;
        let Some(way) = usual(&ways, last.as_ref()).cloned() else { return Ok(None) };
        way.run.go()?;
        self.remember(whose, &way)?;
        Ok(Some(way))
    }

    /// Lo abre de esa forma, y la próxima vez también.
    pub async fn play_with(&self, whose: &Whose, id: &str) -> Result<Way> {
        // La dirección pudo cambiar mientras se elegía.
        let way = self.ways(whose).await?.into_iter().find(|w| w.id == id).context("Eso ya no está en este PC.")?;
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
        put(home, &format!("{folder}/instance.cfg"), format!("[General]\nname=La de {folder}\nlastLaunchTime={played}\n"));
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
        };
        vec![one("Bloc de notas"), one("Modrinth App"), one("Prism Launcher"), one("Desinstalar Prism Launcher")]
    }

    fn look(home: &Path, need: &Need) -> Vec<Way> {
        find(&[home.to_path_buf()], &programs(), &builtin().unwrap()[0], need, "127.0.0.1:25570")
    }

    const FORGE: Option<(&str, &str)> = Some(("net.minecraftforge", "47.4.0"));
    const FABRIC: Option<(&str, &str)> = Some(("net.fabricmc.fabric-loader", "0.16.10"));

    #[test]
    fn sin_mods_sirve_cualquiera_de_esa_version() {
        let home = temp("jugar-sin-mods");
        instance(&home, "vieja", "1.20.1", None, &[], 5);
        instance(&home, "nueva", "1.21.1", None, &[], 1);
        instance(&home, "bonita", "1.21.1", FABRIC, &["sodium.jar", "apagado.jar.disabled"], 9);
        instance(&home, "enorme", "1.21.1", Some(("net.neoforged", "21.1.77")), &["create.jar"], 20);
        let need = Need { version: "1.21.1".into(), source: None, marks: vec![] };
        let ways = look(&home, &need);
        let told: Vec<_> = ways.iter().map(|w| (w.name.as_str(), w.direct, w.sure, w.loader.as_deref(), w.mods)).collect();
        assert_eq!(
            told,
            [
                ("La de nueva", true, true, None, 0),
                ("La de bonita", true, true, Some("Fabric"), 1),
                ("La de enorme", true, false, Some("NeoForge"), 1),
                ("Prism Launcher", false, false, None, 0),
                ("Modrinth App", false, false, None, 0),
            ]
        );
        assert_eq!(ways[0].run.program, Path::new("C:/Prism Launcher.exe"));
        assert_eq!(ways[0].run.args, ["--launch", "nueva", "--server", "127.0.0.1:25570"]);
        assert_eq!(ways[4].run.args, ["shell:AppsFolder\\id-Modrinth App"]);
        // Con dos que sirven, se pregunta; después se recuerda.
        assert!(usual(&ways, None).is_none());
        let last = |at: usize| Played { way: ways[at].id.clone(), lacks: 0 };
        assert_eq!(usual(&ways, Some(&last(1))), Some(&ways[1]));
        // Prism ya puede entrar directo; la otra aplicación, no.
        assert_eq!(usual(&ways[1..], Some(&last(3))), Some(&ways[1]));
        assert_eq!(usual(&ways, Some(&last(4))), Some(&ways[4]));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn con_mods_tiene_que_llevar_los_mismos() {
        let home = temp("jugar-con-mods");
        let all = ["create.jar", "jei.jar", "tacz.jar", "zombis.jar"];
        instance(&home, "la buena", "1.20.1", FORGE, &[&all[..], &["luces.jar"]].concat(), 1);
        instance(&home, "a medias", "1.20.1", FORGE, &all[..3], 2);
        instance(&home, "otra", "1.20.1", FORGE, &["jei.jar"], 3);
        instance(&home, "fabric", "1.20.1", FABRIC, &all, 4);
        instance(&home, "sin mods", "1.20.1", None, &[], 5);
        let need = Need { version: "1.20.1".into(), source: Some(Source::Forge), marks: all.map(mark).into() };
        let ways = look(&home, &need);
        let told: Vec<_> = ways.iter().filter(|w| w.direct).map(|w| (w.name.as_str(), w.lacks, w.sure)).collect();
        assert_eq!(told, [("La de la buena", 0, true), ("La de a medias", 1, false)]);
        assert_eq!(usual(&ways, None), Some(&ways[0]));
        // La que se eligió aunque le faltaba uno sigue valiendo, hasta que le falta otro.
        let half = Played { way: ways[1].id.clone(), lacks: 1 };
        assert_eq!(usual(&ways, Some(&half)), Some(&ways[1]));
        let before = Played { way: ways[1].id.clone(), lacks: 0 };
        assert_eq!(usual(&ways[1..], Some(&before)), None);
        // Un anfitrión que no cuenta qué mods lleva: no se abre nada sin preguntar.
        let unknown = Need { marks: vec![], ..need };
        assert!(look(&home, &unknown).iter().all(|w| !w.sure));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn el_paquete_lo_instala_el_launcher() {
        let all = launchers::installers(&programs(), Path::new("C:/La isla.mrpack"));
        let told: Vec<_> = all.iter().map(|(name, run)| (name.as_str(), run.args.join("|"))).collect();
        assert_eq!(
            told,
            [("Prism Launcher", "--import|C:/La isla.mrpack".into()), ("Modrinth App", "C:/La isla.mrpack".to_string())]
        );
    }

    #[test]
    fn una_marca_no_dice_que_mod_es() {
        assert!(is_mark(&mark("create-1.20.1-0.5.1.jar")) && mark("a.jar") != mark("b.jar"));
        assert!(!is_mark("xyz") && !is_mark("12345\n") && !is_mark("1234567"));
    }
}
