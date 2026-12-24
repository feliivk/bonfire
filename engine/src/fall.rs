//! Understanding how a server ends, from what the console keeps saying.

use crate::addons::Addon;
use crate::log::{Heard, Level};
use crate::mend::{Clues, Fix};
use crate::profile::{Pattern, Problem, Profile};
use crate::server::Trouble;
use i18n::t;

/// What a line says about the end.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sign {
    /// It broke and is not going to carry on.
    Breaks,
    /// It starts closing.
    Closing,
    /// Everything is saved: all that is left is to exit.
    Saved,
}

/// A startup with many mods has hundreds of errors that do not stop it. So what is said after it
/// breaks counts for more than what came before.
#[derive(Default)]
pub struct Fall {
    pub broken: bool,
    /// It closed properly, even if the program then has to be force closed.
    pub saved: bool,
    /// Something was seen that closes the server, even if it says goodbye as if nothing happened.
    pub closes: bool,
    /// It said that it is closing.
    pub closing: bool,
    /// A failure of the kind the profile knows how to explain.
    known: Option<Problem>,
    /// Seen after it broke, so it is that one.
    sure: bool,
    /// The origin, in the game's words.
    cause: Option<String>,
    /// The error continues on the following lines.
    open: bool,
    /// The mods being talked about.
    pub clues: Clues,
}

impl Fall {
    /// With the server already open (`open`) there are people inside, and the console repeats many
    /// things they type.
    pub fn learn(&mut self, game: &Profile, kind: &str, heard: &Heard, open: bool) -> Option<Sign> {
        let sign = self.sign(game, kind, heard, open);
        if sign == Some(Sign::Breaks) {
            (self.broken, self.open) = (true, true);
        } else if self.open {
            // In a chain of errors, the origin is the last one named.
            match game.log.cause.0.captures(&heard.text) {
                Some(found) if heard.more => self.cause = Some(found["cause"].trim().to_string()),
                _ => self.open = heard.more || self.cause.is_none(),
            }
        }
        // What players type starts like this and is not a failure.
        if open && heard.told() || ["<", "[Not Secure]", "* "].iter().any(|start| heard.text.starts_with(start)) {
            return sign;
        }
        // Taking a server that is still running as closed would leave it without backups.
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

    /// Whether it is already on its way to closing, even if the console is still open.
    pub fn ending(&self) -> bool {
        self.closing || self.broken || self.closes
    }

    /// Whether it is closing with nothing having failed: someone asked for it.
    pub fn asked(&self) -> bool {
        self.closing && !self.broken && !self.closes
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
            // It says the same when making a backup, but then it is not closing.
            self.saved = true;
            Some(Sign::Saved)
        } else {
            None
        }
    }

    /// What to change if it did not open because of its mods. What is guessed only counts if it is
    /// not already known that it was something else.
    pub fn fix(&self, all: &[Addon], loaders: &[String]) -> Option<Fix> {
        let unsure = self.known.as_ref().is_none_or(|p| p.mods);
        self.clues.missing(all, loaders).or_else(|| self.clues.guess(all, loaders).filter(|_| unsure))
    }

    /// `last` is the last error it left in the console.
    pub fn explain(self, last: Option<&str>) -> Trouble {
        let help = match (self.known, self.cause, last) {
            (Some(known), ..) => return Trouble::new(&known.title, known.help.to_string()),
            (_, Some(cause), _) => t!("It gave this error: {cause}"),
            (_, _, Some(last)) => t!("The last thing it said was: {last}"),
            _ => t!("It didn't explain why. Look in Console.").into(),
        };
        Trouble::new(t!("It closed by itself"), help)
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
        (fall.broken, fall.explain(Some("the last thing")))
    }

    /// With people inside, what a warning or the chat says may be their doing.
    #[test]
    fn a_player_cannot_fake_the_end() {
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
            "[21:46:05] [Server thread/INFO]: Named entity Pig['Failed to run voice chat at UDP port 1'/7, l='world'] died: it fell",
            "[21:46:05] [Server thread/INFO]: Named entity Pig['OutOfMemoryError'/7, l='world'] died: it fell",
            "[21:46:05] [Server thread/WARN]: [voicechat] Failed to run voice chat at UDP port 1 (vehicle of Ana) moved wrongly! 1.0",
            "Stopping server",
        ] {
            assert_eq!(after(&[line]), (vec![], false, None), "{line}");
        }
        let real = "[21:46:05] [VoiceChatServerThread/ERROR]: [voicechat] Failed to run voice chat at UDP port 24454, make sure";
        assert_eq!(after(&[real]), (vec![], true, Some("The voice chat couldn't open its port".into())));
        let ends = [
            "[21:46:05] [Server thread/ERROR]: Encountered an unexpected exception",
            "[21:46:06] [Server thread/INFO]: Stopping server",
        ];
        assert_eq!(after(&ends), (vec![Sign::Breaks, Sign::Closing], true, None));
    }

    #[test]
    fn does_not_blame_what_did_not_stop_it() {
        // This is how it really went: 219 mods, with warnings that did not matter.
        let (broken, trouble) = after(
            "[22Dec2026 01:57:12.490] [main/ERROR] [net.minecraftforge.fml.loading.RuntimeDistCleaner/DISTXFORM]: Attempted to load class a/B for invalid dist DEDICATED_SERVER
[22Dec2026 01:57:12.491] [main/WARN] [mixin/]: Error loading class: a/B (java.lang.RuntimeException: Attempted to load class a/B for invalid dist DEDICATED_SERVER)
[22Dec2026 01:57:12.900] [main/ERROR] [something/]: java.lang.UnsupportedClassVersionError: x/Y has been compiled by a more recent version
[22Dec2026 01:57:32.909] [Server thread/ERROR] [net.minecraft.server.MinecraftServer/]: Encountered an unexpected exception
java.lang.IllegalStateException: failed to create a child event loop
\tat io.netty.util.X.<init>(X.java:88) ~[netty.jar:4.1]
Caused by: java.io.IOException: Unable to establish loopback connection
\t... 14 more
[22Dec2026 01:57:33.091] [Server thread/INFO] [net.minecraft.server.MinecraftServer/]: Stopping server",
        );
        assert!(broken);
        assert_eq!(trouble.title, "Java couldn't open its internal connection");
    }

    #[test]
    fn knows_whether_it_is_already_closing() {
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
    fn knows_when_everything_is_saved() {
        let game = builtin().unwrap().remove(0);
        let signs = |kind| {
            let mut fall = Fall::default();
            let texts = ["ThreadedAnvilChunkStorage: All dimensions are saved", "Stopping server", "Saving worlds"];
            let heard = |text: &str| log::parse(&game.log.line, &format!("[21:46:05] [Server thread/INFO]: {text}"));
            texts.iter().chain([&texts[0]]).map(|text| fall.learn(&game, kind, &heard(text), true)).collect::<Vec<_>>()
        };
        // The first one is from a backup, with the server running.
        assert_eq!(signs("forge"), [None, Some(Sign::Closing), None, Some(Sign::Saved)]);
        assert_eq!(signs("paper"), [None, Some(Sign::Closing), None, None]);
    }

    #[test]
    fn voice_chat_without_a_port_closes_the_server() {
        // This is how it really went: it saves everything and says goodbye as if nothing happened.
        let line = |who, text| format!("[22Dec2026 04:24:33.221] [{who}] [voicechat/]: {text}");
        let (broken, trouble) = after(&[
            line("Server thread/ERROR", "java.lang.UnsupportedClassVersionError: something that did not matter"),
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
        assert_eq!(trouble.title, "The voice chat couldn't open its port");
    }

    #[test]
    fn reports_the_origin_in_its_own_words() {
        let (_, trouble) = after(
            "[21:46:05] [Server thread/ERROR]: Encountered an unexpected exception
net.minecraft.ReportedException: Ticking entity
\tat net.minecraft.server.MinecraftServer.run(MinecraftServer.java:1)
Caused by: java.lang.NullPointerException: Cannot invoke \"Sheep.graze()\"
\t... 5 more
[21:46:05] [Server thread/ERROR]: This crash report has been saved to: x.txt
[21:46:06] [Server thread/ERROR]: Exception stopping the server
java.lang.IllegalStateException: this no longer matters",
        );
        assert_eq!(trouble.help, "It gave this error: java.lang.NullPointerException: Cannot invoke \"Sheep.graze()\"");
    }

    #[test]
    fn what_came_before_counts_if_nothing_better_follows() {
        // Minecraft first reports the port problem and then breaks because of it.
        let (_, trouble) = after(
            "[21:46:05 WARN]: **** FAILED TO BIND TO PORT!
[21:46:05 ERROR]: Encountered an unexpected exception
java.lang.IllegalStateException: Failed to initialize server
\tat net.minecraft.server.MinecraftServer.run(MinecraftServer.java:1)",
        );
        assert_eq!(trouble.title, "Another program uses the port");
        let (broken, trouble) = after("[21:46:05 INFO]: <Ana> FAILED TO BIND TO PORT\n[21:46:06 ERROR]: something odd");
        assert!(!broken);
        assert_eq!(trouble.help, "The last thing it said was: the last thing");
    }
}
