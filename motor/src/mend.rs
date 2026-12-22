//! Cuando sus mods no dejan encender un servidor: cuáles son y qué cambiar para
//! que abra.

use crate::addons::{self, Addon};
use crate::engine::Engine;
use crate::profile::LogRules;
use crate::server::{Phase, Record, Trouble};
use anyhow::{Result, bail};

/// Los mods de los que habla un arranque que no salió bien.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Clues {
    /// Los que fallaron: su nombre interno o el que enseñan.
    failed: Vec<String>,
    /// Lo que falta y quién lo pide, con sus nombres internos.
    lacks: Vec<(String, String)>,
}

/// Lo que se puede hacer para que abra.
#[derive(Clone, PartialEq, Debug)]
pub struct Fix {
    pub why: Why,
    /// Los archivos que cambian. Vacío si desde aquí no se puede arreglar.
    pub files: Vec<String>,
    /// De quién se habla.
    pub names: Vec<String>,
    /// Los que lo necesitan.
    pub needed: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Why {
    /// Otros lo piden, y está apagado.
    Off,
    /// Otros lo piden, y no está.
    Missing,
    /// Es solo para el PC de quien juega.
    ForPlayers,
    /// Se rompió al arrancar.
    Failed,
}

/// Si al apagar uno caen más que estos, es una pieza de casi todo y apagarla no
/// arregla nada.
const MOST: usize = 8;

impl Clues {
    pub fn learn(&mut self, rules: &LogRules, text: &str) {
        if let Some(found) = rules.lacks.iter().find_map(|p| p.0.captures(text)) {
            let pair = (found["needs"].to_string(), found["mod"].to_string());
            if !self.lacks.contains(&pair) {
                self.lacks.push(pair);
            }
        } else if let Some(found) = rules.fails.iter().find_map(|p| p.0.captures(text))
            && let Some(name) = found.name("mod").or(found.name("name"))
        {
            let name = name.as_str().trim().to_string();
            if !self.failed.contains(&name) {
                self.failed.push(name);
            }
        }
    }

    /// Lo que falta es seguro: lo dice el propio cargador de mods.
    pub fn missing(&self, all: &[Addon], loaders: &[String]) -> Option<Fix> {
        let has = |on: bool, id: &str| all.iter().find(|a| a.enabled == on && a.info.has(id));
        // Está puesto y el cargador lo deja fuera, porque es solo para jugar.
        // Entonces quien lo pide también lo es.
        let skipped = |id: &str| has(true, id).is_some_and(|a| a.info.client_only);
        let useless = |file: &str| self.lacks.iter().any(|(id, by)| skipped(id) && has(true, by).is_some_and(|a| a.file == file));
        let files = addons::only_for_players(&able(all), loaders, &useless);
        if !files.is_empty() {
            return Some(Fix { why: Why::ForPlayers, names: titles(all, &files), files, needed: vec![] });
        }
        let wanted = once(self.lacks.iter().map(|(id, _)| id.clone()));
        let called = |id: &String| all.iter().find(|a| a.info.has(id)).map_or(id.clone(), |a| a.title().to_string());
        let needed = once(self.lacks.iter().map(|(_, by)| called(by)));
        let absent: Vec<String> = wanted.iter().filter(|id| has(false, id).is_none()).cloned().collect();
        if wanted.is_empty() || !absent.is_empty() {
            return (!wanted.is_empty()).then_some(Fix { why: Why::Missing, files: vec![], names: absent, needed });
        }
        // Los que se encienden pueden pedir otros que también están apagados.
        let mut on: Vec<&Addon> = wanted.iter().filter_map(|id| has(false, id)).collect();
        let mut at = 0;
        while at < on.len() {
            for id in on[at].info.needs_on(loaders) {
                let there = has(true, id).is_some() || on.iter().any(|a| a.info.has(id));
                on.extend(has(false, id).filter(|_| !there));
            }
            at += 1;
        }
        let files = once(on.iter().map(|a| a.file.clone()));
        Some(Fix { why: Why::Off, files, names: once(wanted.iter().map(called)), needed })
    }

    /// Cuando no lo dice, casi siempre es un mod que en un servidor sobra, aunque
    /// el que se queje sea otro.
    pub fn guess(&self, all: &[Addon], loaders: &[String]) -> Option<Fix> {
        let all = &able(all);
        let told = |file: &str| all.iter().any(|a| a.file == file && a.record.as_ref().is_some_and(|r| r.for_players));
        let files = addons::only_for_players(all, loaders, &told);
        if !files.is_empty() {
            return Some(Fix { why: Why::ForPlayers, names: titles(all, &files), files, needed: vec![] });
        }
        let named = |a: &Addon, name: &String| a.info.has(name) || a.title() == name || a.info.name.as_ref() == Some(name);
        let failed = |a: &&Addon| a.enabled && self.failed.iter().any(|name| named(a, name));
        let failed: Vec<String> = all.iter().filter(failed).map(|a| a.file.clone()).collect();
        let files = addons::only_for_players(all, loaders, &|file| failed.iter().any(|f| f == file));
        let needed: Vec<String> = files.iter().filter(|f| !failed.contains(f)).cloned().collect();
        (!failed.is_empty()).then(|| Fix {
            why: Why::Failed,
            names: titles(all, &failed),
            needed: titles(all, &needed),
            files: if files.len() > MOST { vec![] } else { files },
        })
    }
}

/// Los que un servidor carga. Los que dicen por dentro que son solo para jugar
/// se los salta: ni fallan ni le sirven a nadie.
fn able(all: &[Addon]) -> Vec<Addon> {
    all.iter().filter(|a| !a.info.client_only).cloned().collect()
}

fn titles(all: &[Addon], files: &[String]) -> Vec<String> {
    files.iter().filter_map(|f| all.iter().find(|a| a.file == *f)).map(|a| a.title().to_string()).collect()
}

fn once(all: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    all.filter(|one| seen.insert(one.clone())).collect()
}

impl Engine {
    /// Hace lo que propone el aviso de la última caída y vuelve a encender.
    pub async fn mend(&self, id: &str) -> Result<()> {
        let server = self.server(id)?;
        let fix = match &server.state().phase {
            Phase::Crashed(Trouble { fix: Some(fix), .. }) if !fix.files.is_empty() => fix.clone(),
            _ => bail!("Ya no hay nada que cambiar. Prueba a encenderlo."),
        };
        let (on, files) = (fix.why == Why::Off, &fix.files);
        let note = |r: &mut Record| r.addons.iter_mut().filter(|a| files.contains(&a.file)).for_each(|a| a.waiting = false);
        self.change_addon(id, |dir| files.iter().try_for_each(|file| addons::enable(dir, file, on)), note)?;
        self.start_server(&server).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::addons::Installed;
    use crate::fall::Fall;
    use crate::jar::JarInfo;
    use crate::log;
    use crate::profile::builtin;
    use std::sync::Arc;

    fn addon(id: &str, name: &str, needs: &[&str], enabled: bool) -> Addon {
        let info = JarInfo {
            name: Some(name.into()),
            loaders: vec!["forge"],
            ids: vec![id.into()],
            needs: needs.iter().map(|id| ("forge", id.to_string())).collect(),
            ..JarInfo::default()
        };
        Addon { file: format!("{id}.jar"), enabled, size: 1, changed: None, record: None, info: Arc::new(info) }
    }

    fn fix(all: &[Addon], lines: &str) -> Option<Fix> {
        let game = builtin().unwrap().remove(0);
        let mut fall = Fall::default();
        for heard in lines.lines().map(|line| log::parse(&game.log.line, line)) {
            fall.learn(&game, "forge", &heard, false);
            fall.clues.learn(&game.log, &heard.text);
        }
        fall.fix(all, &["forge".into()])
    }

    #[test]
    fn dice_que_mod_falta_y_lo_enciende_si_esta_apagado() {
        // Así fue de verdad, en Forge 1.20.1.
        let lines = "[22Dec2026 05:24:37.874] [main/ERROR] [net.minecraftforge.fml.loading.ModSorter/LOADING]: Missing or unsupported mandatory dependencies:
\tMod ID: 'architectury', Requested by: 'kubejs', Expected range: '[9.1.12,)', Actual version: '[MISSING]'
\tMod ID: 'architectury', Requested by: 'ftblibrary', Expected range: '[9.0.8,)', Actual version: '[MISSING]'";
        let mut all = vec![
            addon("kubejs", "KubeJS", &["architectury"], true),
            addon("ftblibrary", "FTB Library", &["architectury"], true),
            addon("architectury", "Architectury", &["base"], false),
            addon("base", "Base", &[], false),
        ];
        let found = fix(&all, lines).unwrap();
        assert_eq!(
            (found.why, found.names, found.needed),
            (Why::Off, vec!["Architectury".into()], vec!["KubeJS".into(), "FTB Library".into()])
        );
        assert_eq!(found.files, ["architectury.jar", "base.jar"], "y lo que ese necesita");
        all.remove(2);
        let found = fix(&all, lines).unwrap();
        assert_eq!((found.why, found.names, found.files.len()), (Why::Missing, vec!["architectury".into()], 0));

        // Con una versión que no sirve no falta: se deja lo que diga la consola.
        assert_eq!(fix(&all, &lines.replace("[MISSING]", "9.0.1")), None);
    }

    #[test]
    fn entiende_lo_que_falta_en_fabric() {
        let found = |line: &str| fix(&[addon("lithium", "Lithium", &[], true)], line).map(|f| (f.why, f.names, f.needed));
        let told = |needs: &str| Some((Why::Missing, vec![needs.to_string()], vec!["Lithium".to_string()]));
        assert_eq!(
            found("\t - Mod 'Lithium' (lithium) 0.11.2 requires version 0.90.0 or later of fabric-api, which is missing!"),
            told("fabric-api")
        );
        assert_eq!(
            found(
                "\t - Mod 'Lithium' (lithium) 0.11.2 requires any version of mod 'Fabric API' (fabric-api), which is disabled for this environment (client/server only)!"
            ),
            told("fabric-api")
        );
        assert_eq!(found("\t - Mod 'Lithium' (lithium) 0.11.2 recommends any version of modmenu, which is missing!"), None);
    }

    #[test]
    fn primero_culpa_a_los_que_en_un_servidor_sobran() {
        // Así fue de verdad: se quejaba Create, y el culpable era otro.
        let lines = "[05:28:52] [main/ERROR] [minecraft/Main]: Failed to start the minecraft server
net.minecraftforge.fml.LoadingFailedException: Loading errors encountered: [
\tCreate (create) has failed to load correctly
§7java.lang.ExceptionInInitializerError: null";
        let mut all = vec![
            addon("create", "Create", &[], true),
            addon("steam", "Steam & Rails", &["create"], true),
            addon("oculus", "Oculus", &[], true),
        ];
        all[2].record = Some(Installed { for_players: true, file: "oculus.jar".into(), ..Default::default() });
        let found = fix(&all, lines).unwrap();
        assert_eq!((found.why, found.files, found.names), (Why::ForPlayers, vec!["oculus.jar".into()], vec!["Oculus".into()]));
        all.remove(2);
        let found = fix(&all, lines).unwrap();
        assert_eq!((found.why, found.names, found.needed), (Why::Failed, vec!["Create".into()], vec!["Steam & Rails".into()]));
        assert_eq!(found.files, ["create.jar", "steam.jar"]);

        let found =
            fix(&all, "Caused by: net.minecraftforge.fml.ModLoadingException: Steam & Rails has class loading errors").unwrap();
        assert_eq!((found.names, found.files), (vec!["Steam & Rails".into()], vec!["steam.jar".into()]));
        assert_eq!(fix(&all, "[05:28:52] [main/ERROR] [mixin/]: algo sin importancia"), None);
    }

    #[test]
    fn no_culpa_a_un_mod_si_se_sabe_que_fue_otra_cosa() {
        let mut luces = addon("luces", "Luces", &[], true);
        luces.record = Some(Installed { for_players: true, file: "luces.jar".into(), ..Default::default() });
        let blames = |all: &[Addon], line: &str| fix(all, line).map(|f| f.files);
        let all = [luces.clone()];
        assert_eq!(blames(&all, "[21:46:05] [main/WARN] [minecraft/Main]: **** FAILED TO BIND TO PORT!"), None);
        // Java lo escribió por su cuenta, y Forge le puso algo delante a cada línea.
        let real = "[22Dec2026 05:27:17.785] [main/INFO] [STDERR/]: [java.lang.Throwable:printStackTrace:-1]: Caused by: \
                    java.lang.RuntimeException: Attempted to load class net/minecraft/client/gui/screens/Screen for invalid dist DEDICATED_SERVER";
        assert_eq!(blames(&all, real), Some(vec!["luces.jar".into()]));

        // El cargador se salta los que dicen por dentro que son solo para jugar.
        luces.info = Arc::new(JarInfo { client_only: true, ..(*luces.info).clone() });
        assert_eq!(blames(&[luces.clone()], real), None);
        let lines = "\t - Mod 'Menú' (menu) 1.0 requires any version of luces, which is disabled for this environment (client/server only)!";
        let found = fix(&[luces, addon("menu", "Menú", &["luces"], true)], lines).unwrap();
        assert_eq!((found.why, found.files), (Why::ForPlayers, vec!["menu.jar".into()]));
    }
}
