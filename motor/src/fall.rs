//! Entender cómo termina un servidor, con lo que va diciendo la consola.

use crate::addons::Addon;
use crate::log::{Heard, Level};
use crate::mend::{Clues, Fix};
use crate::profile::{Pattern, Problem, Profile};
use crate::server::Trouble;

/// Lo que una línea cuenta del final.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sign {
    /// Se rompió y no va a seguir.
    Breaks,
    /// Empieza a cerrarse.
    Closing,
    /// Ya guardó todo: solo le queda salir.
    Saved,
}

/// Un arranque con muchos mods lleva cientos de errores que no lo paran. Por eso
/// lo que se dice después de romperse vale más que lo de antes.
#[derive(Default)]
pub struct Fall {
    pub broken: bool,
    /// Se cerró bien, aunque luego haya que cerrar el programa a la fuerza.
    pub saved: bool,
    /// Se vio algo que cierra el servidor, aunque se despida como si nada.
    pub closes: bool,
    closing: bool,
    /// Un fallo de los que el perfil sabe explicar.
    known: Option<Problem>,
    /// Se vio después de romperse, así que es ese.
    sure: bool,
    /// El origen, con las palabras del juego.
    cause: Option<String>,
    /// El error sigue en las líneas siguientes.
    open: bool,
    /// Los mods de los que se habla.
    pub clues: Clues,
}

impl Fall {
    /// Con el servidor ya abierto (`open`) hay gente dentro, y la consola repite
    /// muchas cosas que escriben ellos.
    pub fn learn(&mut self, game: &Profile, kind: &str, heard: &Heard, open: bool) -> Option<Sign> {
        let sign = self.sign(game, kind, heard, open);
        if sign == Some(Sign::Breaks) {
            (self.broken, self.open) = (true, true);
        } else if self.open {
            // De una cadena de errores, el origen es el último que se nombra.
            match game.log.cause.0.captures(&heard.text) {
                Some(found) if heard.more => self.cause = Some(found["cause"].trim().to_string()),
                _ => self.open = heard.more || self.cause.is_none(),
            }
        }
        // Lo que escriben los jugadores empieza así y no es un fallo.
        if open && heard.told() || ["<", "[Not Secure]", "* "].iter().any(|start| heard.text.starts_with(start)) {
            return sign;
        }
        // Dar por cerrado un servidor que sigue lo dejaría sin copias.
        let fits = |p: &&Problem| p.pattern.0.is_match(&heard.text) && (!p.closes || heard.level == Level::Error);
        if !self.sure
            && let Some(p) = game.problems.iter().find(fits)
            && (self.known.is_none() || self.broken || p.closes)
        {
            self.known = Some(p.clone());
            self.sure = self.broken || p.closes;
            self.closes |= p.closes;
        }
        sign
    }

    /// Si ya va camino de cerrarse, aunque la consola siga abierta.
    pub fn ending(&self) -> bool {
        self.closing || self.broken || self.closes
    }

    fn sign(&mut self, game: &Profile, kind: &str, heard: &Heard, open: bool) -> Option<Sign> {
        let saved = game.kind(kind).ok().and_then(|k| k.saved.as_ref());
        let says = |rule: &Pattern| heard.told() && rule.0.is_match(&heard.text);
        let failed = !open || !heard.more && heard.level == Level::Error;
        if !self.broken && failed && game.log.broken.0.is_match(&heard.text) {
            Some(Sign::Breaks)
        } else if !self.closing && says(&game.log.closing) {
            self.closing = true;
            Some(Sign::Closing)
        } else if self.closing && !self.saved && saved.is_some_and(says) {
            // Al hacer una copia dice lo mismo, pero entonces no se está cerrando.
            self.saved = true;
            Some(Sign::Saved)
        } else {
            None
        }
    }

    /// Qué cambiar si no abrió por sus mods. Lo que se adivina solo vale si no
    /// se sabe ya que fue otra cosa.
    pub fn fix(&self, all: &[Addon], loaders: &[String]) -> Option<Fix> {
        let unsure = self.known.as_ref().is_none_or(|p| p.mods);
        self.clues.missing(all, loaders).or_else(|| self.clues.guess(all, loaders).filter(|_| unsure))
    }

    /// `last` es el último error que dejó en la consola.
    pub fn explain(self, last: Option<&str>) -> Trouble {
        let help = match (self.known, self.cause, last) {
            (Some(known), ..) => return Trouble::new(&known.title, known.help),
            (_, Some(cause), _) => format!("Dio este error: {cause}"),
            (_, _, Some(last)) => format!("Lo último que dijo fue: {last}"),
            _ => "No explicó por qué. Mira la Consola.".into(),
        };
        Trouble::new("Se cerró solo", help)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log;
    use crate::profile::builtin;

    fn after(lines: &str) -> (bool, Trouble) {
        let game = builtin().unwrap().remove(0);
        let mut fall = Fall::default();
        for line in lines.lines() {
            fall.learn(&game, "forge", &log::parse(&game.log.line, line), false);
        }
        (fall.broken, fall.explain(Some("lo último")))
    }

    /// Con gente dentro, lo que dice un aviso o el chat puede ser cosa de ellos.
    #[test]
    fn un_jugador_no_puede_fingir_el_final() {
        let game = builtin().unwrap().remove(0);
        let after = |lines: &[&str]| {
            let mut fall = Fall::default();
            let signs = lines.iter().map(|line| fall.learn(&game, "forge", &log::parse(&game.log.line, line), true));
            (signs.flatten().collect::<Vec<_>>(), fall.ending(), fall.known.map(|p| p.title))
        };
        for line in [
            "[21:46:05] [Server thread/WARN]: Stopping server (vehicle of Ana) moved wrongly! 0.31",
            "[21:46:05] [Server thread/WARN]: Minecraft has crashed! (vehicle of Ana) moved too quickly! 9.0,0.0,0.0",
            "[21:46:05] [Server thread/INFO]: Ana issued server command: /msg Ana Failed to run voice chat at UDP port 24454",
            "[21:46:05] [Server thread/INFO]: Named entity Pig['Failed to run voice chat at UDP port 1'/7, l='world'] died: se cayó",
            "[21:46:05] [Server thread/INFO]: Named entity Pig['OutOfMemoryError'/7, l='world'] died: se cayó",
            "[21:46:05] [Server thread/WARN]: [voicechat] Failed to run voice chat at UDP port 1 (vehicle of Ana) moved wrongly! 1.0",
            "Stopping server",
        ] {
            assert_eq!(after(&[line]), (vec![], false, None), "{line}");
        }
        let real = "[21:46:05] [VoiceChatServerThread/ERROR]: [voicechat] Failed to run voice chat at UDP port 24454, make sure";
        assert_eq!(after(&[real]), (vec![], true, Some("El chat de voz no pudo abrir su puerto".into())));
        let ends = [
            "[21:46:05] [Server thread/ERROR]: Encountered an unexpected exception",
            "[21:46:06] [Server thread/INFO]: Stopping server",
        ];
        assert_eq!(after(&ends), (vec![Sign::Breaks, Sign::Closing], true, None));
    }

    #[test]
    fn no_culpa_a_lo_que_no_lo_paro() {
        // Así fue de verdad: 219 mods, con avisos que no importaban.
        let (broken, trouble) = after(
            "[22Dec2026 01:57:12.490] [main/ERROR] [net.minecraftforge.fml.loading.RuntimeDistCleaner/DISTXFORM]: Attempted to load class a/B for invalid dist DEDICATED_SERVER
[22Dec2026 01:57:12.491] [main/WARN] [mixin/]: Error loading class: a/B (java.lang.RuntimeException: Attempted to load class a/B for invalid dist DEDICATED_SERVER)
[22Dec2026 01:57:12.900] [main/ERROR] [algo/]: java.lang.UnsupportedClassVersionError: x/Y has been compiled by a more recent version
[22Dec2026 01:57:32.909] [Server thread/ERROR] [net.minecraft.server.MinecraftServer/]: Encountered an unexpected exception
java.lang.IllegalStateException: failed to create a child event loop
\tat io.netty.util.X.<init>(X.java:88) ~[netty.jar:4.1]
Caused by: java.io.IOException: Unable to establish loopback connection
\t... 14 more
[22Dec2026 01:57:33.091] [Server thread/INFO] [net.minecraft.server.MinecraftServer/]: Stopping server",
        );
        assert!(broken);
        assert_eq!(trouble.title, "Java no pudo abrir su conexión interna");
    }

    #[test]
    fn sabe_si_ya_se_esta_cerrando() {
        let game = builtin().unwrap().remove(0);
        let mut fall = Fall::default();
        let mut hear = |text: &str| {
            fall.learn(&game, "paper", &log::parse(&game.log.line, &format!("[21:46:05 INFO]: {text}")), true);
            fall.ending()
        };
        assert!(!hear("Saved the game") && !hear("<Ana> Stopping server"));
        assert!(hear("Stopping server"));
    }

    #[test]
    fn sabe_cuando_ya_guardo_todo() {
        let game = builtin().unwrap().remove(0);
        let signs = |kind| {
            let mut fall = Fall::default();
            let texts = ["ThreadedAnvilChunkStorage: All dimensions are saved", "Stopping server", "Saving worlds"];
            let heard = |text: &str| log::parse(&game.log.line, &format!("[21:46:05] [Server thread/INFO]: {text}"));
            texts.iter().chain([&texts[0]]).map(|text| fall.learn(&game, kind, &heard(text), true)).collect::<Vec<_>>()
        };
        // La primera es de una copia de seguridad, con el servidor en marcha.
        assert_eq!(signs("forge"), [None, Some(Sign::Closing), None, Some(Sign::Saved)]);
        assert_eq!(signs("paper"), [None, Some(Sign::Closing), None, None]);
    }

    #[test]
    fn el_chat_de_voz_sin_puerto_cierra_el_servidor() {
        // Así fue de verdad: lo guarda todo y se despide como si nada.
        let line = |who, text| format!("[22Dec2026 04:24:33.221] [{who}] [voicechat/]: {text}");
        let (broken, trouble) = after(&[
            line("Server thread/ERROR", "java.lang.UnsupportedClassVersionError: algo que no importaba"),
            line(
                "VoiceChatServerThread/ERROR",
                "[voicechat] Failed to run voice chat at UDP port 24454, make sure no other application is running at that port",
            ),
            line("VoiceChatServerThread/ERROR", "[voicechat] Voice chat server error"),
            "java.net.BindException: Address already in use: bind".into(),
            line("Server thread/INFO", "Stopping server"),
        ]
        .join("\n"));
        assert!(!broken);
        assert_eq!(trouble.title, "El chat de voz no pudo abrir su puerto");
    }

    #[test]
    fn cuenta_el_origen_con_sus_palabras() {
        let (_, trouble) = after(
            "[21:46:05] [Server thread/ERROR]: Encountered an unexpected exception
net.minecraft.ReportedException: Ticking entity
\tat net.minecraft.server.MinecraftServer.run(MinecraftServer.java:1)
Caused by: java.lang.NullPointerException: Cannot invoke \"Oveja.pastar()\"
\t... 5 more
[21:46:05] [Server thread/ERROR]: This crash report has been saved to: x.txt
[21:46:06] [Server thread/ERROR]: Exception stopping the server
java.lang.IllegalStateException: esto ya da igual",
        );
        assert_eq!(trouble.help, "Dio este error: java.lang.NullPointerException: Cannot invoke \"Oveja.pastar()\"");
    }

    #[test]
    fn lo_de_antes_vale_si_despues_no_hay_nada_mejor() {
        // Minecraft dice primero lo del puerto y luego se rompe por eso.
        let (_, trouble) = after(
            "[21:46:05 WARN]: **** FAILED TO BIND TO PORT!
[21:46:05 ERROR]: Encountered an unexpected exception
java.lang.IllegalStateException: Failed to initialize server
\tat net.minecraft.server.MinecraftServer.run(MinecraftServer.java:1)",
        );
        assert_eq!(trouble.title, "Otro programa usa el puerto");
        let (broken, trouble) = after("[21:46:05 INFO]: <Ana> FAILED TO BIND TO PORT\n[21:46:06 ERROR]: algo raro");
        assert!(!broken);
        assert_eq!(trouble.help, "Lo último que dijo fue: lo último");
    }
}
