//! Starting, listening to and turning off the server program.

use crate::accounts::who;
use crate::care::NotSaved;
use crate::command;
use crate::engine::Engine;
use crate::explain;
use crate::fall::{Fall, Sign};
use crate::guests::REFUSALS;
use crate::java;
use crate::log::{self, Level};
use crate::profile::SidePort;
use crate::server::{Phase, Player, Process, Record, Server, Side, State, Trouble, What, Who};
use anyhow::{Context, Result, bail, ensure};
use chrono::Local;
use i18n::t;
use regex_lite::Captures;
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};
use tunnel::{Check, Host, Port, Proto, Store};

/// More crashes than this in an hour and it stops turning it on by itself.
const FALLS: usize = 3;

/// What fits in one console line. A longer one is cut.
pub(crate) const WIDEST: u64 = 64 << 10;
/// How many are remembered for not being on the game's list.
const KNOCKS: usize = 50;

const SECOND: Duration = Duration::from_secs(1);

/// How long to wait for a program that should be finishing, in seconds.
#[derive(Clone, Copy)]
struct Patience {
    /// Without it doing anything.
    quiet: u64,
    /// In total, even if it goes on.
    most: u64,
    /// Writing to disk is also doing something.
    disk: bool,
    /// What it writes without a word may be the world. This much does not count towards the total.
    world: u64,
}

/// It has nothing left to save: if it goes quiet, it is hung.
const SAVED: Patience = Patience { quiet: 15, most: 90, disk: false, world: 0 };

/// It may be saving. A large world takes minutes, and it does not report it.
fn saving(quiet: u64) -> Patience {
    Patience { quiet, most: quiet.max(600), disk: true, world: 0 }
}

/// How long its port may take to close after it says it is closing, in seconds. Paper turns off its
/// plugins first, and some have a lot to put away. Falling short would take a real crash for a line
/// of a player, and the server would not come back by itself: it is as long as Turn off waits.
const DOUBT: u64 = 600;

/// After saying that it broke, the game says goodbye as soon as it has written down why. In seconds.
const GOODBYE: u64 = 60;

/// How long to wait for another server to give up the ports of its mods, in seconds.
const HANDOVER: u64 = 30;

/// Checks whether a program is still doing something. It counts one-second turns and not the clock:
/// if the PC sleeps, the time jumps and it would look as if it had been still for hours.
struct Eye {
    patience: Patience,
    system: Option<System>,
    process: Option<Process>,
    last: (u64, u64),
    still: u64,
    turns: u64,
    saving: u64,
}

impl Eye {
    fn on(process: Option<Process>, patience: Patience) -> Eye {
        let system = System::new().ok().filter(|_| patience.disk);
        Eye { patience, system, process, last: (0, 0), still: 0, turns: 0, saving: 0 }
    }

    fn written(&mut self) -> Option<u64> {
        let pid = Pid::from_u32(self.process?.pid);
        let system = self.system.as_mut()?;
        let what = ProcessRefreshKind::nothing().with_disk_usage();
        system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, what);
        system.process(pid).map(|p| p.disk_usage().total_written_bytes)
    }

    /// One more turn. `lines` are the ones it has written to the console so far. Says whether there
    /// is nothing left to wait for.
    fn tired(&mut self, lines: u64) -> bool {
        let now = (lines, self.written().unwrap_or_default());
        self.still = if now == self.last { self.still + 1 } else { 0 };
        let silent = now.0 == self.last.0 && now.1 != self.last.1;
        if silent && self.saving < self.patience.world {
            self.saving += 1;
        } else {
            self.turns += 1;
        }
        self.last = now;
        self.still >= self.patience.quiet || self.turns >= self.patience.most
    }
}

/// Waits for it to close. Returns `false` if it looks like it is not going to.
async fn settles(server: &Server, patience: Patience) -> bool {
    let mut running = server.running.subscribe();
    let mut eye = Eye::on(server.record().process, patience);
    while timeout(SECOND, running.wait_for(|r| !r)).await.is_err() {
        if eye.tired(server.state().count) {
            return false;
        }
    }
    true
}

/// When that process started. Windows reuses the numbers, so the number alone is not enough to know
/// whether it is the same one.
pub(crate) fn started(pid: u32) -> Option<u64> {
    let mut system = System::new().ok()?;
    let pid = Pid::from_u32(pid);
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
    system.process(pid).map(|p| p.start_time())
}

pub(crate) fn quiet(command: &mut Command) {
    // CREATE_NO_WINDOW: without this a black window would open.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    #[cfg(not(windows))]
    let _ = command;
}

impl Engine {
    pub async fn start(&self, id: &str) -> Result<()> {
        self.start_server(&self.server(id)?).await
    }

    pub(crate) async fn start_server(&self, server: &Arc<Server>) -> Result<()> {
        let _busy = self.reserve(server)?;
        self.start_reserved(server).await
    }

    /// The caller already has the server reserved.
    async fn start_reserved(&self, server: &Arc<Server>) -> Result<()> {
        self.still_open()?;
        match server.state().phase {
            Phase::Off | Phase::Crashed(_) => {}
            Phase::Installing | Phase::NotInstalled(_) => bail!(t!("It's not installed yet.")),
            Phase::Orphan => bail!(t!("It was left on last time. Turn it off first.")),
            Phase::Starting(_) | Phase::On | Phase::Stopping => return Ok(()),
        }
        let result = async {
            // With the world still, which is when it can be saved.
            self.finish_cut(server).await?;
            self.keep_world(server).await?;
            {
                let mut state = server.state();
                state.phase = Phase::Starting(t!("Getting ready").into());
                state.fall = Fall::default();
                // The ones from last time are not its own yet. And from here on another one that is
                // starting can take its map away.
                state.sides.clear();
                state.taken.clear();
            }
            self.changed(server);
            self.launch(server).await
        };
        let result = result.await;
        match &result {
            Ok(true) => {}
            // They changed their mind before anything opened.
            Ok(false) => server.state().phase = Phase::Off,
            Err(e) => {
                let trouble = match e.downcast_ref::<NotSaved>() {
                    Some(NotSaved(why)) => Trouble {
                        unsaved: true,
                        ..Trouble::new(
                            t!("Couldn't save the world before opening it"),
                            t!(
                                "It's missing mods that it had last time, and if it opens like this it loses what was theirs. {why}"
                            ),
                        )
                    },
                    None => Trouble::new(t!("Couldn't turn it on"), explain(e)),
                };
                server.state().phase = Phase::Crashed(trouble);
            }
        }
        self.changed(server);
        result.map(drop)
    }

    /// Returns `false` if someone turned it off while it was getting ready.
    async fn launch(&self, server: &Arc<Server>) -> Result<bool> {
        let record = server.record();
        let game = self.game(&record.game)?;
        let build = record.build.as_ref().context(t!("It's not installed yet."))?;
        let java = {
            let _working = self.work(server, t!("Getting ready"));
            self.java_for(server, build).await?
        };
        let port = self.pick_port(Some(&server.id), game, record.port)?;
        if port != record.port {
            server.edit(|r| r.port = port)?;
        }
        self.wait_for_sides(server, &record).await?;
        if !matches!(server.state().phase, Phase::Starting(_)) {
            return Ok(false);
        }
        // Someone may have been invited, or the memory changed, while it got ready.
        let record = server.record();
        let build = record.build.as_ref().context(t!("It's not installed yet."))?;
        self.clear_sides(server, &record).await?;
        if !record.friends.is_empty() {
            self.host_or_warn(server).await;
        }
        let launched = self.write_files(server)?;
        self.reset_operators(server, game, &launched)?;

        let line = command::build(&game.launch, &record, build, &java, self.temp())?;
        let (program, args) = line.split_first().context(t!("The game's profile doesn't say how to start it."))?;
        let mut command = Command::new(program);
        command.args(args).current_dir(server.files());
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        quiet(&mut command);
        java::alone(&mut command);
        self.still_open()?;
        if !matches!(server.state().phase, Phase::Starting(_)) {
            return Ok(false);
        }
        let mut child = command.spawn().with_context(|| t!("Couldn't open {program}"))?;
        let pid = child.id().unwrap_or_default();
        let process = started(pid).map(|started| Process { pid, started });

        let (send, inbox) = mpsc::unbounded_channel();
        let stdin = child.stdin.take().context("no input")?;
        {
            let mut state = server.state();
            state.stdin = Some(send);
            state.launched = Some(launched);
            state.played = false;
            state.said = 0;
        }
        // It is already open: even if it cannot be noted down, it has to be watched. All that would
        // be lost is recognizing it if bonfire closed abruptly.
        server.mark(|r| r.process = process);
        server.running.send_replace(true);
        tokio::spawn(self.clone().watch(server.clone(), child, stdin, inbox));
        Ok(true)
    }

    /// Turning one off and another on right away is the most usual, and the first one may still have
    /// the ports of the second one's mods. Without them there would be no map, and with voice chat it
    /// would not even open.
    async fn wait_for_sides(&self, server: &Server, record: &Record) -> Result<()> {
        let (_, sides) = self.shared_ports(server, record)?;
        let shares = |state: &State| sides.iter().any(|(side, number)| state.shares(side, *number));
        for _ in 0..HANDOVER * 4 {
            // It may also be closing because someone typed it in the game.
            let leaving = self.rival(server, |state| (state.phase == Phase::Stopping || state.fall.ending()) && shares(state));
            if leaving.is_none() || !matches!(server.state().phase, Phase::Starting(_)) {
                break;
            }
            sleep(SECOND / 4).await;
        }
        Ok(())
    }

    /// The ports its mods open always use the same number: they are taken from whoever can give
    /// them up and, if another running server has them, it says which. The voice one shuts the
    /// whole server down when it cannot open its own. Without its page it works just the same.
    async fn clear_sides(&self, server: &Arc<Server>, record: &Record) -> Result<()> {
        let numbers: Vec<u16> = {
            let _one = self.0.maps.lock().unwrap();
            let (_, mut sides) = self.shared_ports(server, record)?;
            for (side, number) in sides.iter().filter(|(side, _)| !side.page) {
                if let Some(rival) = self.rival(server, |state| state.shares(side, *number)) {
                    bail!(clash(&rival, side, *number));
                }
            }
            sides.retain(|(side, number)| !side.page || !self.is_taken(server, side, *number));
            let numbers = sides.iter().map(|(_, number)| *number).collect();
            server.state().sides = sides;
            numbers
        };
        self.make_room(&numbers).await;
        Ok(())
    }

    /// Another of your servers that is on and has that port.
    fn rival(&self, server: &Server, has: impl Fn(&State) -> bool) -> Option<Arc<Server>> {
        self.servers().into_iter().filter(|s| s.id != server.id).find(|s| {
            let state = s.state();
            state.phase.alive() && has(&state)
        })
    }

    /// Whether the port of a page is someone else's. A friend would see there the map of a server
    /// they were not invited to, or another program of this PC. If so, the page is left out until
    /// the next start, even if whoever has the port leaves: the server will not have opened it.
    fn is_taken(&self, server: &Server, side: &Side, number: u16) -> bool {
        // Once it is on, whoever has it may be itself. And looking could get in its way right when
        // it is about to open it.
        let (opened, known) = {
            let state = server.state();
            (state.running(), state.shares(side, number))
        };
        let free = !opened && tunnel::port_is_free(Port { proto: Proto::Tcp, number });
        let rival = self.rival(server, |state| {
            // One whose page was left out opens it all the same if it gets there first. And if this
            // one has just chosen the number, nobody looked before it opened.
            let may_have = if opened { !known } else { matches!(state.phase, Phase::Starting(_)) };
            state.shares(side, number) || may_have && state.taken.contains(&number)
        });
        let why = match &rival {
            Some(rival) => clash(rival, side, number),
            None if opened || free => return false,
            None => t!(
                "Another program uses the same port, {number} ({what}). Close it first, or change that number in the mod's configuration.",
                what = side.name
            ),
        };
        leave_out(server, number, &why);
        // If the two are starting, whichever opens it first keeps it, and there is no knowing
        // which: it is not the other one's either.
        if let Some(rival) = rival.filter(|r| matches!(r.state().phase, Phase::Starting(_)) && (opened || free)) {
            leave_out(&rival, number, &clash(server, side, number));
            if !rival.record().friends.is_empty() {
                let engine = self.clone();
                tokio::spawn(async move { engine.host_or_warn(&rival).await });
            }
        }
        true
    }

    async fn watch(self, server: Arc<Server>, mut child: Child, stdin: ChildStdin, inbox: mpsc::UnboundedReceiver<String>) {
        let writer = tokio::spawn(write(stdin, inbox));
        let out = child.stdout.take().map(|pipe| tokio::spawn(self.clone().listen(server.clone(), pipe)));
        let err = child.stderr.take().map(|pipe| tokio::spawn(self.clone().listen(server.clone(), pipe)));
        let mut forced = false;
        let status = tokio::select! {
            status = child.wait() => status,
            _ = server.kill.notified() => {
                forced = true;
                let _ = child.start_kill();
                child.wait().await
            }
        };
        // A child process of the game could leave the output open.
        for reader in [out, err].into_iter().flatten() {
            let _ = timeout(Duration::from_secs(5), reader).await;
        }
        writer.abort();
        self.finished(&server, status.ok(), forced);
    }

    async fn listen(self, server: Arc<Server>, pipe: impl AsyncRead + Unpin) {
        let mut pipe = BufReader::new(pipe);
        let (mut raw, mut rest) = (vec![], false);
        while let Ok(1..) = (&mut pipe).take(WIDEST).read_until(b'\n', &mut raw).await {
            // What is left over from a very long one is not another line.
            if !rest {
                self.hear(&server, String::from_utf8_lossy(&raw).trim_end_matches(['\r', '\n']));
            }
            rest = !raw.ends_with(b"\n");
            raw.clear();
        }
    }

    /// Understands each console line: whether it has opened, who joined, what failed.
    fn hear(&self, server: &Arc<Server>, raw: &str) {
        let record = server.record();
        let Ok(game) = self.game(&record.game) else { return };
        // With people inside nothing is split apart: what they type could fake another line.
        let starting = matches!(server.state().phase, Phase::Starting(_));
        if let Some(at) = log::seam(&game.log.line, raw).filter(|_| starting) {
            self.hear(server, &raw[..at]);
            return self.hear(server, &raw[at..]);
        }
        let heard = log::parse(&game.log.line, raw);
        let text = &heard.text;
        if text.trim().is_empty() {
            return;
        }
        let player = |found: Captures| {
            let port = found.name("port").map(|port| port.as_str());
            Player {
                who: found.name("ip").map_or(Who::Unknown, |ip| who(server, ip.as_str(), port)),
                name: found["player"].to_string(),
            }
        };
        let told = heard.told();
        let joined = game.log.joined.0.captures(text).filter(|_| told).map(player);
        let refused = game.allowlist.as_ref().and_then(|l| l.refused.0.captures(text)).filter(|_| told).map(player);
        let left = game.log.left.0.captures(text).filter(|_| told).map(|found| found["player"].to_string());

        let mut ready = false;
        let mut gone = false;
        let mut knocked = false;
        let mut patience = None;
        let mut closing = false;
        {
            let mut state = server.state();
            state.push(heard.level, text);
            if heard.level == Level::Error && log::gist(text).is_some() {
                state.said = state.count;
            }
            let already = state.fall.ending();
            let sign = state.fall.learn(game, &record.kind, &heard, !starting);
            let ends = !already && state.fall.ending();
            if starting {
                state.fall.clues.learn(&game.log, text);
            }
            let broken = state.fall.broken;
            match &mut state.phase {
                _ if sign == Some(Sign::Saved) => patience = Some(SAVED),
                Phase::Starting(step) if sign == Some(Sign::Breaks) => {
                    *step = t!("Something failed. Closing").into();
                    patience = Some(SAVED);
                }
                Phase::On if ends => closing = true,
                Phase::Starting(_) if game.log.ready.0.is_match(text) => {
                    ready = true;
                    state.phase = Phase::On;
                    state.since = Some(Local::now().naive_local());
                    // If it got this far, what it complained about was not stopping it.
                    state.fall = Fall::default();
                }
                Phase::Starting(step) if !broken => {
                    if let Some(found) = game.log.steps.iter().find(|s| s.pattern.0.is_match(text)) {
                        *step = found.text.to_string();
                    }
                }
                _ => {}
            }
            if let Some(player) = &joined {
                state.players.retain(|p| p.name != player.name);
                state.players.push(player.clone());
                state.refused.retain(|p| p.name != player.name);
                state.played = true;
            }
            if let Some(player) = &refused {
                knocked = !state.refused.contains(player);
                state.refused.retain(|p| p.name != player.name);
                state.refused.push(player.clone());
                let extra = state.refused.len().saturating_sub(KNOCKS);
                state.refused.drain(..extra);
            }
            if let Some(name) = &left {
                let before = state.players.len();
                state.players.retain(|p| p.name != *name);
                gone = state.players.len() != before;
            }
        }
        let proto = game.ports[0].proto;
        // By the time it has saved everything, its port has been closed for a while. If not, a player
        // wrote it.
        if let Some(patience) = patience.filter(|_| starting || shut(server, proto)) {
            tokio::spawn(close_if_stuck(server.clone(), patience, proto));
        }
        if closing {
            // Nobody is waiting for it, and with an open world it can spend a long while saving in
            // silence.
            let patience = Patience { world: 3600, ..saving(game.launch.stop_seconds) };
            tokio::spawn(see_out(server.clone(), patience, proto));
        }
        if told && game.backup.saved.0.is_match(text) {
            server.saved.notify_waiters();
        }
        let notable = ready || joined.is_some() || gone || knocked;
        if ready {
            let on = server.state().launched.as_ref().map(|l| l.keys.clone()).unwrap_or_default();
            server.mark(|r| (r.opened, r.same) = (on, None));
            self.recall_operators(server, game);
            self.apply_settings(server);
            server.event(What::On);
            // Mods that open a port write the number when they start.
            let record = server.record();
            let _ = self.share(server, &record);
            if !record.friends.is_empty() {
                let (engine, server) = (self.clone(), server.clone());
                tokio::spawn(async move { engine.host_or_warn(&server).await });
            }
        }
        if let Some(player) = refused.filter(|_| knocked) {
            server.event(What::Refused { friend: player.friend(), player: player.name });
        }
        let now = Local::now().naive_local();
        if let Some(player) = joined
            && !self.meet(server, game, &player)
        {
            let friend = player.friend();
            server.note(|diary| diary.came(&player.name, friend.clone(), now));
            server.event(What::Joined { player: player.name, friend });
        }
        if let Some(player) = left.filter(|_| gone) {
            server.note(|diary| diary.went(Some(&player), now));
            server.event(What::Left { player });
        }
        if notable {
            let _ = self.sync_operators(server);
            self.changed(server);
        } else {
            self.touch();
        }
    }

    /// Sends through the console the settings that do not go in a file.
    fn apply_settings(&self, server: &Server) {
        let record = server.record();
        let Ok(game) = self.game(&record.game) else { return };
        for (key, value, command) in game.commands(&record.version, &record.settings, &record.applied) {
            if server.state().send(&command) {
                server.mark(|r| _ = r.applied.insert(key, value));
            }
        }
    }

    /// `forced`: it had to be closed from here, so its exit code says nothing.
    fn finished(&self, server: &Arc<Server>, status: Option<ExitStatus>, forced: bool) {
        self.refresh_addons(server);
        let loaders = self.loaders_of(&server.record()).unwrap_or_default();
        let (crash, again, lost) = {
            let mut state = server.state();
            let lost = forced && !state.fall.saved;
            let clean = status.is_some_and(|s| s.success())
                || state.fall.saved && (forced || !state.fall.closes)
                || forced && state.fall.asked();
            let was_on = state.phase == Phase::On;
            let fall = std::mem::take(&mut state.fall);
            // On and with a clean exit: someone typed "stop" in the game. Minecraft exits just as
            // cleanly when it breaks, but it says so first.
            let crash = state.phase != Phase::Stopping && (fall.broken || !(was_on && clean));
            // If it got to open, its mods were fine.
            let fix = if was_on { None } else { fall.fix(&state.addons, &loaders) };
            let last = state.lines.iter().rev().find(|l| l.number == state.said).and_then(|l| log::gist(&l.text));
            let trouble = Trouble { fix, ..fall.explain(last) };
            state.falls.retain(|t| t.elapsed() < Duration::from_secs(3600));
            let again = crash && was_on && state.record.restart && state.falls.len() < FALLS;
            if again {
                state.falls.push(Instant::now());
            }
            state.stdin = None;
            state.launched = None;
            state.usage = None;
            state.since = None;
            state.players.clear();
            state.refused.clear();
            state.phase = if crash { Phase::Crashed(trouble.clone()) } else { Phase::Off };
            (crash.then_some(trouble), again, lost)
        };
        server.note(|diary| diary.went(None, Local::now().naive_local()));
        server.mark(|r| r.process = None);
        server.running.send_replace(false);
        server.event(match crash {
            Some(trouble) => What::Crashed(trouble.title),
            None if lost => What::Forced,
            None => What::Off,
        });
        self.changed(server);
        if again {
            let (engine, server) = (self.clone(), server.clone());
            tokio::spawn(async move {
                sleep(Duration::from_secs(5)).await;
                let _ = engine.start_boxed(server, |phase| matches!(phase, Phase::Crashed(_))).await;
            });
        }
    }

    /// Turns it on when it finishes what it is doing, if it is still called for then: nobody is
    /// going to press the button again.
    ///
    /// Turning on leads to watching, and watching sometimes to turning on again. The compiler needs
    /// that circle to go through a box.
    pub(crate) fn start_boxed(
        &self,
        server: Arc<Server>,
        still: fn(&Phase) -> bool,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<()>> + Send>> {
        let engine = self.clone();
        Box::pin(async move {
            let _busy = server.busy.lock().await;
            // While it waited, it may have been deleted.
            engine.server(&server.id)?;
            if still(&server.state().phase) { engine.start_reserved(&server).await } else { Ok(()) }
        })
    }

    /// Turns it off properly, saving the world. If it does not respond, it force closes it.
    pub async fn stop(&self, id: &str) -> Result<()> {
        let server = self.server(id)?;
        let orphan = {
            let mut state = server.state();
            let orphan = state.phase == Phase::Orphan;
            if !matches!(state.phase, Phase::Orphan | Phase::On | Phase::Starting(_)) {
                return Ok(());
            }
            state.phase = Phase::Stopping;
            orphan
        };
        self.changed(&server);
        // If a backup is running, it waits for it to finish.
        let _busy = server.busy.lock().await;
        // It was halfway through turning on, and never got to open.
        if server.state().phase != Phase::Stopping {
            return Ok(());
        }
        let launch = &self.game(&server.record().game)?.launch;
        let patience = saving(launch.stop_seconds);
        if orphan {
            let result = self.stop_orphan(&server, patience).await;
            match &result {
                Ok(()) => self.orphan_gone(&server),
                Err(_) => server.state().phase = Phase::Orphan,
            }
            self.changed(&server);
            return result;
        }
        server.state().send(&launch.stop);
        if !settles(&server, patience).await {
            server.kill.notify_waiters();
            let _ = timeout(Duration::from_secs(10), server.running.subscribe().wait_for(|r| !r)).await;
        }
        Ok(())
    }

    pub async fn restart(&self, id: &str) -> Result<()> {
        self.stop(id).await?;
        self.start(id).await
    }

    /// Types a command into the server console.
    pub fn command(&self, id: &str, text: &str) -> Result<()> {
        let server = self.server(id)?;
        let strip = &self.game(&server.record().game)?.launch.strip;
        let text = text.trim();
        let command = text.strip_prefix(strip.as_str()).unwrap_or(text);
        if command.is_empty() {
            return Ok(());
        }
        let mut state = server.state();
        state.push(Level::Typed, command);
        let sent = state.send(command);
        drop(state);
        self.touch();
        if sent { Ok(()) } else { bail!(t!("The server is off and can't take commands.")) }
    }

    /// Turns everything off before closing the window.
    pub async fn shutdown(&self) {
        // From here on nothing else is turned on, and a half-done backup is abandoned.
        self.0.closing.send_replace(true);
        let ids: Vec<String> = self.servers().iter().map(|s| s.id.clone()).collect();
        let stops: Vec<_> = ids
            .into_iter()
            .map(|id| {
                let engine = self.clone();
                tokio::spawn(async move {
                    let _ = engine.stop(&id).await;
                    // It may already have been turning off from somewhere else.
                    if let Ok(server) = engine.server(&id) {
                        let _ = server.running.subscribe().wait_for(|r| !r).await;
                        let host = server.host.lock().unwrap().take();
                        if let Some(host) = host {
                            host.shutdown().await;
                        }
                        // A half-done backup or modpack change would have to be undone on return.
                        // An installation picks up where it was.
                        let installing = server.state().phase == Phase::Installing;
                        let limit = Duration::from_secs(if installing { 5 } else { 3600 });
                        let _ = timeout(limit, server.busy.lock()).await;
                    }
                })
            })
            .collect();
        for stop in stops {
            let _ = stop.await;
        }
        self.leave_all().await;
    }

    // ── The one left running ────────────────────────────────────────

    pub(crate) fn find_orphans(&self) {
        for server in self.servers() {
            let Some(process) = server.record().process else { continue };
            if started(process.pid) == Some(process.started) {
                server.state().phase = Phase::Orphan;
            } else {
                server.mark(|r| r.process = None);
            }
        }
    }

    async fn stop_orphan(&self, server: &Server, patience: Patience) -> Result<()> {
        let Some(process) = server.record().process else { return Ok(()) };
        let alive = || started(process.pid) == Some(process.started);
        if !alive() {
            return Ok(());
        }
        let mut helper = Command::new(&self.0.helper);
        helper.arg("--apagar").arg(process.pid.to_string());
        quiet(&mut helper);
        let asked = helper.status().await.is_ok_and(|status| status.success());
        // Without finding out it would save nothing: it is not force closed.
        ensure!(
            asked || !alive(),
            t!(
                "Couldn't ask it to turn off. Join the game with your player and type /stop, so it saves the world before closing."
            )
        );
        let mut eye = Eye::on(Some(process), patience);
        while alive() {
            sleep(SECOND).await;
            if eye.tired(0)
                && let Ok(mut system) = System::new()
            {
                let pid = Pid::from_u32(process.pid);
                system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
                system.process(pid).map(|p| p.kill());
                break;
            }
        }
        Ok(())
    }

    /// The one left running is gone.
    pub(crate) fn orphan_gone(&self, server: &Server) {
        server.mark(|r| r.process = None);
        server.state().phase = Phase::Off;
        server.event(What::Off);
        self.changed(server);
    }

    // ── The door for friends ────────────────────────────────────────

    /// Without a connection, the server works just the same for whoever is on this PC.
    pub(crate) async fn host_or_warn(&self, server: &Arc<Server>) {
        if let Err(e) = self.host_ready(server).await {
            server.state().push(Level::Error, &t!("Your friends can't join: {explain}", explain = explain(&e)));
            self.touch();
        }
    }

    /// Opens this server's tunnel or puts it on the current port.
    pub(crate) async fn host_ready(&self, server: &Arc<Server>) -> Result<()> {
        let _one = server.hosting.lock().await;
        let record = server.record();
        let ports = self.share(server, &record)?;
        if let Some(open) = &*server.host.lock().unwrap() {
            return open.set_ports(ports);
        }
        let store = Store::open(&server.dir.join("amigos.json"))?;
        let own = Arc::downgrade(server);
        let check: Check = Arc::new(move |port| own.upgrade().is_some_and(|server| is_its_own(&server, port)));
        let mut host = Host::start_checking(&record.name, ports, store, self.0.network, Some(check)).await?;
        host.set_open(server.state().running());
        if let Some(mut requests) = host.take_requests() {
            let (engine, server) = (self.clone(), server.clone());
            tokio::spawn(async move {
                while let Some(request) = requests.recv().await {
                    let answer = engine.answer(&server, &request.friend, &request.text);
                    let _ = request.answer.send(answer);
                }
            });
        }
        *server.host.lock().unwrap() = Some(host);
        self.changed(server);
        Ok(())
    }

    /// Notes down what it shares now, and returns its ports.
    fn share(&self, server: &Server, record: &Record) -> Result<Vec<Port>> {
        let _one = self.0.maps.lock().unwrap();
        let (ports, sides) = self.shared_ports(server, record)?;
        server.state().sides = sides;
        Ok(ports)
    }

    /// The game's port and the ones its mods open, with what goes over each of the latter.
    fn shared_ports(&self, server: &Server, record: &Record) -> Result<(Vec<Port>, Vec<(Side, u16)>)> {
        let game = self.game(&record.game)?;
        let mut ports = vec![Port { proto: game.ports[0].proto, number: record.port }];
        let mut sides = vec![];
        let addons = server.state().addons.clone();
        let here = |side: &SidePort| side.mods.iter().any(|id| addons.iter().any(|a| a.enabled && a.info.has(id)));
        for side in game.side_ports.iter().filter(|side| here(side)) {
            let files = side.files.iter().filter_map(|f| std::fs::read_to_string(server.files().join(f)).ok());
            let told = files.flat_map(|t| t.lines().map(str::to_string).collect::<Vec<_>>()).find_map(|line| {
                let found = side.line.0.captures(&line)?;
                found["port"].parse::<i32>().ok()
            });
            let Some(number) = told.and_then(|n| if n <= 0 { Some(record.port) } else { u16::try_from(n).ok() }) else {
                continue;
            };
            let port = Port { proto: side.proto, number };
            let side = Side { name: side.name.clone(), page: side.page };
            let (running, left_out) = {
                let state = server.state();
                (state.running(), state.taken.contains(&number))
            };
            // Before it opens, `clear_sides` is the one that looks.
            if ports.contains(&port) || side.page && (left_out || running && self.is_taken(server, &side, number)) {
                continue;
            }
            ports.push(port);
            sides.push((side, number));
        }
        Ok((ports, sides))
    }

    /// A friend can only ask for one thing, and only with permission.
    fn answer(&self, server: &Arc<Server>, friend: &str, text: &str) -> String {
        let allowed = server.record().friends.get(friend).is_some_and(|a| a.can_start);
        if text != "encender" {
            return REFUSALS[0].0.into();
        }
        if !allowed {
            return REFUSALS[1].0.into();
        }
        {
            // If it is in the middle of something else, it turns on when that ends: asking once is
            // enough.
            let mut state = server.state();
            if !state.phase.idle() || std::mem::replace(&mut state.called, true) {
                return "ok".into();
            }
        }
        server.event(What::OnBy(friend.into()));
        let (start, server) = (self.start_boxed(server.clone(), |phase| phase.idle()), server.clone());
        tokio::spawn(async move {
            let _ = start.await;
            server.state().called = false;
        });
        "ok".into()
    }

    #[doc(hidden)]
    pub fn host_addr(&self, id: &str) -> Option<tunnel::EndpointAddr> {
        self.server(id).ok()?.host.lock().unwrap().as_ref().map(|h| h.addr())
    }
}

/// What to say when another of your servers already has that port.
fn clash(rival: &Server, side: &Side, number: u16) -> String {
    let rival = &rival.record().name;
    t!(
        "“{rival}” is on and uses the same port, {number} ({what}). Turn it off first, or change that number in the mod's configuration.",
        what = side.name
    )
}

/// Whether what answers on that port is this server. The ones its mods open always use the same
/// number, and whatever is noted down about them can be wrong: another server may have got there
/// first, or this one may never have opened it.
fn is_its_own(server: &Server, port: Port) -> bool {
    let record = server.record();
    let game = server.state().launched.as_ref().map(|launched| launched.port);
    if port.number == record.port || Some(port.number) == game {
        return true;
    }
    let Some(process) = record.process else { return false };
    // Where it can be known, not knowing it is a no.
    let unknown = cfg!(not(any(windows, target_os = "linux")));
    let answers = |programs: &[u32]| tunnel::is_answered_by(port.number, programs).unwrap_or(unknown);
    // Whoever chose their own Java may have chosen something that opens it.
    answers(&[process.pid]) || answers(&descendants(process.pid))
}

/// The programs that one opened, and the ones those opened.
fn descendants(pid: u32) -> Vec<u32> {
    let Ok(mut system) = System::new() else { return vec![] };
    // Linux would also list each thread, and Java has hundreds.
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().without_tasks());
    let mut all = vec![Pid::from_u32(pid)];
    let mut at = 0;
    while let Some(parent) = all.get(at).copied() {
        let born = system.process(parent).map(|p| p.start_time());
        // Windows reuses the numbers: whoever is older than its parent is not its child.
        let of = |p: &&sysinfo::Process| p.parent() == Some(parent) && Some(p.start_time()) >= born;
        let more: Vec<Pid> = system.processes().values().filter(of).map(|p| p.pid()).filter(|p| !all.contains(p)).collect();
        all.extend(more);
        at += 1;
    }
    all.into_iter().skip(1).map(Pid::as_u32).collect()
}

fn leave_out(server: &Server, number: u16, why: &str) {
    let mut state = server.state();
    if !state.taken.contains(&number) {
        state.taken.push(number);
        state.push(Level::Warn, why);
    }
}

/// Whether the server no longer has its port open. The first thing it does on closing is close it,
/// before saving, and unlike what the console says, no player can fake it.
pub(crate) fn shut(server: &Server, proto: Proto) -> bool {
    // The one it was opened with: in the settings it may already be another.
    let number = server.state().launched.as_ref().map(|launched| launched.port);
    number.is_none_or(|number| tunnel::port_is_free(Port { proto, number }))
}

/// It has said that it is closing, with people inside. If it is true, it is waited for until it
/// ends; if not, one of them wrote it and it is forgotten.
async fn see_out(server: Arc<Server>, patience: Patience, proto: Proto) {
    let mut running = server.running.subscribe();
    for turn in 0..DOUBT {
        if shut(&server, proto) {
            return close_if_stuck(server, patience, proto).await;
        }
        if turn >= GOODBYE && !server.state().fall.closing {
            break;
        }
        if timeout(SECOND, running.wait_for(|r| !r)).await.is_ok() {
            return;
        }
    }
    server.state().fall = Fall::default();
}

/// With some mods, the program stays open even though the game has ended. It is closed when
/// patience runs out.
async fn close_if_stuck(server: Arc<Server>, patience: Patience, proto: Proto) {
    if settles(&server, patience).await {
        return;
    }
    let on = server.state().phase == Phase::On;
    // If it can still be joined, it did get to open, or that line was not from the game.
    if on && !shut(&server, proto) {
        server.state().fall = Fall::default();
    } else {
        server.kill.notify_waiters();
    }
}

async fn write(mut stdin: ChildStdin, mut inbox: mpsc::UnboundedReceiver<String>) {
    while let Some(line) = inbox.recv().await {
        let sent = async {
            stdin.write_all(line.as_bytes()).await?;
            stdin.write_all(b"\n").await?;
            stdin.flush().await
        };
        if sent.await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Config, Places};
    use crate::server::Launched;
    use crate::sources::Endpoints;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn waits_while_it_is_doing_something() {
        let patience = Patience { quiet: 3, most: 8, disk: false, world: 0 };
        let mut eye = Eye::on(None, patience);
        // The lines written so far at each turn.
        let turns = [1, 1, 1, 2, 2, 2].map(|lines| eye.tired(lines));
        assert_eq!(turns, [false; 6], "it spoke in time");
        assert!(eye.tired(2), "it has been silent for three rounds");
        let mut eye = Eye::on(None, patience);
        assert_eq!((1..=8).find(|turn| eye.tired(*turn)), Some(8), "it does not wait forever either");
    }

    #[test]
    fn saving_in_silence_is_also_doing_something() {
        let pid = std::process::id();
        let own = started(pid).map(|started| Process { pid, started });
        let mut eye = Eye::on(own, Patience { quiet: 2, most: 50, disk: true, world: 0 });
        let file = std::env::temp_dir().join(format!("bonfire-guard-{pid}"));
        for turn in 0..5 {
            std::fs::write(&file, vec![turn; 1 << 20]).unwrap();
            assert!(!eye.tired(7), "round {turn}");
        }
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn knows_which_programs_another_one_opened() {
        let me = Pid::from_u32(std::process::id());
        let mut system = System::new().unwrap();
        system.refresh_processes_specifics(ProcessesToUpdate::Some(&[me]), true, ProcessRefreshKind::nothing());
        let parent = system.process(me).unwrap().parent().unwrap().as_u32();
        let found = descendants(parent);
        assert!(found.contains(&me.as_u32()) && !found.contains(&parent), "{found:?}");
        assert!(!descendants(me.as_u32()).contains(&parent));
    }

    #[test]
    fn a_world_that_takes_long_to_save_is_waited_for() {
        let pid = std::process::id();
        let own = started(pid).map(|started| Process { pid, started });
        let patience = Patience { quiet: 2, most: 3, disk: true, world: 8 };
        let mut eye = Eye::on(own, patience);
        let file = std::env::temp_dir().join(format!("bonfire-world-{pid}"));
        let writes = |eye: &mut Eye| {
            std::fs::write(&file, vec![7; 1 << 20]).unwrap();
            eye.tired(7)
        };
        for round in 0..9 {
            assert!(!writes(&mut eye), "round {round}");
        }
        // Saying things without end is not saving.
        assert_eq!((8..20).find(|lines| eye.tired(*lines)), Some(9));
        // Nor is writing without end.
        let mut eye = Eye::on(own, patience);
        assert_eq!((0..20).find(|_| writes(&mut eye)), Some(10));
        std::fs::remove_file(&file).unwrap();
    }

    /// A server that is on as far as bonfire knows, with no program behind: its port is `door`, and
    /// it says what each test wants.
    struct Stage {
        engine: Engine,
        server: Arc<Server>,
        door: Option<std::net::TcpListener>,
    }

    /// The clock is made up: it jumps ahead when there is nothing left to do, so minutes take no
    /// time.
    fn on_stage(kind: &str, test: impl AsyncFnOnce(Stage)) {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("bonfire-stage-{}-{made}", std::process::id()));
        let clock = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();
        clock.block_on(async {
            let engine = Engine::open(Config {
                dir: root.clone(),
                endpoints: Endpoints::default(),
                network: tunnel::Network::Local,
                helper: Default::default(),
                system_java: false,
                places: Places::default(),
            });
            let engine = engine.await.unwrap();
            let dir = root.join("servidores").join("stage");
            Server::save_new(&dir, &Record::new("Stage".into(), "minecraft", kind, "26.3")).unwrap();
            let server = Arc::new(Server::load("stage".into(), dir, &engine.0.dirs).unwrap());
            let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            {
                let mut state = server.state();
                state.phase = Phase::On;
                state.launched = Some(Launched { port: door.local_addr().unwrap().port(), ..engine.launch_facts(&state) });
            }
            server.running.send_replace(true);
            test(Stage { engine, server, door: Some(door) }).await;
        });
        drop(clock);
        std::fs::remove_dir_all(&root).unwrap();
    }

    impl Stage {
        fn says(&self, level: &str, text: &str) {
            self.engine.hear(&self.server, &format!("[21:46:05] [Server thread/{level}]: {text}"));
        }

        /// In how many seconds it is closed by force, if that happens before `limit`.
        async fn killed(&self, limit: u64) -> Option<u64> {
            let from = tokio::time::Instant::now();
            timeout(Duration::from_secs(limit), self.server.kill.notified()).await.ok()?;
            Some(from.elapsed().as_secs())
        }

        fn ending(&self) -> bool {
            self.server.state().fall.ending()
        }
    }

    #[test]
    fn what_a_player_writes_is_forgotten() {
        for (level, line) in [
            ("INFO", "Stopping server"),
            ("ERROR", "Encountered an unexpected exception"),
            ("ERROR", "[voicechat] Failed to run voice chat at UDP port 1"),
        ] {
            on_stage("paper", async |mut stage| {
                stage.says(level, line);
                assert!(stage.ending(), "{line}");
                // Only the goodbye can take long.
                let limit = if line == "Stopping server" { DOUBT } else { GOODBYE };
                assert_eq!(stage.killed(limit - 5).await, None, "{line}");
                assert!(stage.ending(), "too soon: {line}");
                assert_eq!(stage.killed(7).await, None, "{line}");
                assert!(!stage.ending(), "its port is still open: {line}");
                assert_eq!(stage.killed(3600).await, None, "{line}");
                // On the day it is true, it is noticed.
                stage.door = None;
                stage.says("INFO", "Stopping server");
                assert!(stage.killed(3600).await.is_some(), "{line}");
            });
        }
    }

    #[test]
    fn a_server_that_is_closing_is_given_time_to_save() {
        on_stage("fabric", async |mut stage| {
            // Paper turns off its plugins before closing its port, and they may take a while.
            stage.says("INFO", "Stopping server");
            assert_eq!(stage.killed(DOUBT - 5).await, None);
            stage.door = None;
            // As long as it does something, it is not touched.
            for _ in 0..4 {
                assert_eq!(stage.killed(80).await, None);
                stage.says("INFO", "Saving chunks for level 'ServerLevel[world]'/minecraft:overworld");
            }
            let quiet = stage.killed(3600).await.expect("it is left open forever");
            assert!((89..=92).contains(&quiet), "{quiet}");
            assert!(stage.server.state().fall.asked(), "it is not a crash");
        });
    }

    #[test]
    fn a_crash_that_hangs_is_still_a_crash() {
        on_stage("fabric", async |mut stage| {
            stage.says("ERROR", "Encountered an unexpected exception");
            // It writes down everything about the PC before closing.
            assert_eq!(stage.killed(10).await, None);
            stage.says("INFO", "Stopping server");
            stage.door = None;
            assert!(stage.killed(3600).await.is_some(), "it is left open forever");
            let state = stage.server.state();
            assert!(state.fall.broken && !state.fall.asked());
        });
    }

    #[test]
    fn a_crash_with_slow_plugins_is_still_a_crash() {
        on_stage("paper", async |mut stage| {
            stage.says("ERROR", "Encountered an unexpected exception");
            assert_eq!(stage.killed(10).await, None);
            stage.says("INFO", "Stopping server");
            assert_eq!(stage.killed(120).await, None, "its plugins are still putting things away");
            stage.door = None;
            assert_eq!(stage.killed(5).await, None);
            assert!(stage.server.state().fall.broken, "it would not be turned on again");
        });
    }

    #[test]
    fn if_it_ends_on_its_own_it_is_left_alone() {
        on_stage("fabric", async |mut stage| {
            stage.says("INFO", "Stopping server");
            stage.door = None;
            assert_eq!(stage.killed(5).await, None);
            stage.server.running.send_replace(false);
            assert_eq!(stage.killed(3600).await, None, "it could be the next one");
        });
    }

    #[test]
    fn saying_that_it_saved_only_counts_with_the_port_closed() {
        let saved = "ThreadedAnvilChunkStorage: All dimensions are saved";
        on_stage("forge", async |mut stage| {
            stage.door = None;
            stage.says("INFO", "Stopping server");
            stage.says("INFO", saved);
            let quiet = stage.killed(3600).await.expect("it is left open forever");
            assert!((14..=17).contains(&quiet), "it has nothing left to do: {quiet}");
        });
        // A player writes both, and right then the owner turns it off. Saving takes a while.
        on_stage("forge", async |mut stage| {
            stage.says("INFO", "Stopping server");
            stage.says("INFO", saved);
            stage.server.state().phase = Phase::Stopping;
            stage.door = None;
            assert_eq!(stage.killed(80).await, None, "it was saving the world");
        });
    }
}
