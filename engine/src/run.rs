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
use crate::server::{Phase, Player, Process, Record, Server, Side, Trouble, What, Who};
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
use tunnel::{Host, Port, Proto, Store};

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
}

/// It has nothing left to save: if it goes quiet, it is hung.
const SAVED: Patience = Patience { quiet: 15, most: 90, disk: false };

/// It may be saving. A large world takes minutes, and it does not report it.
fn saving(quiet: u64) -> Patience {
    Patience { quiet, most: quiet.max(600), disk: true }
}

/// Checks whether a program is still doing something. It counts one-second turns and not the clock:
/// if the PC sleeps, the time jumps and it would look as if it had been still for hours.
struct Eye {
    patience: Patience,
    system: Option<System>,
    process: Option<Process>,
    last: (u64, u64),
    still: u64,
    turns: u64,
}

impl Eye {
    fn on(process: Option<Process>, patience: Patience) -> Eye {
        let system = System::new().ok().filter(|_| patience.disk);
        Eye { patience, system, process, last: (0, 0), still: 0, turns: 0 }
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
        (self.last, self.turns) = (now, self.turns + 1);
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

    /// The ports its mods open always use the same number: they are taken from whoever can give
    /// them up and, if another running server has them, it says which. The voice one shuts the
    /// whole server down when it cannot open its own.
    async fn clear_sides(&self, server: &Arc<Server>, record: &Record) -> Result<()> {
        let (_, sides) = self.shared_ports(server, record)?;
        for (side, number) in sides.iter().filter(|(side, _)| !side.page) {
            let rival = self.servers().into_iter().filter(|s| s.id != server.id).find_map(|s| {
                let state = s.state();
                let same = state.phase.alive() && state.sides.iter().any(|(_, n)| n == number);
                same.then(|| state.record.name.clone())
            });
            if let Some(rival) = rival {
                bail!(t!(
                    "“{rival}” is on and uses the same port, {number} ({what}). Turn it off first, or change that number in the mod's configuration.",
                    what = side.name
                ));
            }
        }
        let numbers: Vec<u16> = sides.iter().map(|(_, number)| *number).collect();
        server.state().sides = sides;
        self.make_room(&numbers).await;
        Ok(())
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
        {
            let mut state = server.state();
            state.push(heard.level, text);
            if heard.level == Level::Error && log::gist(text).is_some() {
                state.said = state.count;
            }
            let sign = state.fall.learn(game, &record.kind, &heard, !starting);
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
                // With an open world it can spend a long while saving in silence.
                Phase::On if sign == Some(Sign::Closing) && broken => patience = Some(saving(game.launch.stop_seconds)),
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
        if let Some(patience) = patience {
            close_if_stuck(server, patience, game.ports[0].proto);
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
            if let Ok((_, sides)) = self.shared_ports(server, &record) {
                server.state().sides = sides;
            }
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
            let clean = status.is_some_and(|s| s.success()) || state.fall.saved && (forced || !state.fall.closes);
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
        let (ports, sides) = self.shared_ports(server, &record)?;
        server.state().sides = sides;
        if let Some(open) = &*server.host.lock().unwrap() {
            return open.set_ports(ports);
        }
        let store = Store::open(&server.dir.join("amigos.json"))?;
        let mut host = Host::start(&record.name, ports, store, self.0.network).await?;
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
            if !ports.contains(&port) {
                ports.push(port);
                sides.push((Side { name: side.name.clone(), page: side.page }, number));
            }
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

/// With some mods, the program stays open even though the game has ended. It is closed when
/// patience runs out.
fn close_if_stuck(server: &Arc<Server>, patience: Patience, proto: Proto) {
    let server = server.clone();
    tokio::spawn(async move {
        if settles(&server, patience).await {
            return;
        }
        let (on, number) = {
            let state = server.state();
            (state.phase == Phase::On, state.record.port)
        };
        // The first thing it does on finishing is close its port. If it can still be joined, that
        // line was not from the game.
        if on && !tunnel::port_is_free(Port { proto, number }) {
            server.state().fall = Fall::default();
        } else {
            server.kill.notify_waiters();
        }
    });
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

    #[test]
    fn waits_while_it_is_doing_something() {
        let mut eye = Eye::on(None, Patience { quiet: 3, most: 8, disk: false });
        // The lines written so far at each turn.
        let turns = [1, 1, 1, 2, 2, 2].map(|lines| eye.tired(lines));
        assert_eq!(turns, [false; 6], "it spoke in time");
        assert!(eye.tired(2), "it has been silent for three rounds");
        let mut eye = Eye::on(None, Patience { quiet: 3, most: 8, disk: false });
        assert_eq!((1..=8).find(|turn| eye.tired(*turn)), Some(8), "it does not wait forever either");
    }

    #[test]
    fn saving_in_silence_is_also_doing_something() {
        let pid = std::process::id();
        let own = started(pid).map(|started| Process { pid, started });
        let mut eye = Eye::on(own, Patience { quiet: 2, most: 50, disk: true });
        let file = std::env::temp_dir().join(format!("bonfire-guard-{pid}"));
        for turn in 0..5 {
            std::fs::write(&file, vec![turn; 1 << 20]).unwrap();
            assert!(!eye.tired(7), "round {turn}");
        }
        std::fs::remove_file(&file).unwrap();
    }
}
