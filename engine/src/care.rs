//! What bonfire does on its own: measure, follow the schedule and save backups.

use crate::addons;
use crate::backup::{self, Made, Plan, Print, Reason, Restored};
use crate::engine::Engine;
use crate::explain;
use crate::renew;
use crate::run::shut;
use crate::server::{Phase, Record, Same, Server, State, Usage, What};
use crate::version::Version;
use anyhow::{Context, Result, bail, ensure};
use chrono::{Local, NaiveDateTime, TimeDelta};
use i18n::t;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::time::{sleep, timeout};

const PULSE: Duration = Duration::from_secs(2);

/// Minutes to wait after turning on before making a backup: while people are joining, it would be
/// felt.
const CALM: i64 = 10;
/// And how long to wait before retrying one that failed.
const RETRY: i64 = 15;

/// The current state could not be saved, and going back to a backup would change it.
#[derive(Debug)]
pub struct NotSaved(pub String);

impl fmt::Display for NotSaved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", t!("What is there now couldn't be saved before changing it."), self.0)
    }
}

impl std::error::Error for NotSaved {}

/// Whether an automatic backup is due. Hours are counted from the last backup and not from turning
/// on: playing three hours every night it would never come.
fn backup_due(state: &State, now: NaiveDateTime) -> bool {
    let Some(hours) = state.record.backups.hours else { return false };
    // A time that has not arrived yet comes from when the PC clock was wrong.
    let apart = |at: Option<NaiveDateTime>, minutes: i64| {
        at.map(|at| (now - at).num_minutes()).is_none_or(|gone| gone < 0 || gone >= minutes)
    };
    let last = state.backups.iter().map(|b| b.at).filter(|at| *at <= now).max();
    let every = i64::from(hours) * 60;
    state.phase == Phase::On && state.played && apart(state.since, CALM) && apart(state.backup_tried, RETRY) && apart(last, every)
}

/// Handles `--apagar <pid>`: presses Ctrl+C in another program. It runs in a separate process
/// because on Windows the other one's console has to be entered. Returns whether that was asked,
/// and then the program must exit.
pub fn interrupt_if_asked() -> bool {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("--apagar") {
        return false;
    }
    if !args.next().and_then(|p| p.parse().ok()).is_some_and(interrupt) {
        // Whoever asked has to know that the other one did not get it.
        std::process::exit(1);
    }
    true
}

/// Programs inherit from whoever opens them whether they respond to Ctrl+C. Without this, a server
/// might not learn that it is being asked to turn off.
pub(crate) fn listen_to_interrupts() {
    #[cfg(windows)]
    // SAFETY: uses no pointers and only changes a permission of this process.
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0);
    }
}

#[cfg(windows)]
fn interrupt(pid: u32) -> bool {
    use windows_sys::Win32::System::Console::{
        AttachConsole, CTRL_C_EVENT, FreeConsole, GenerateConsoleCtrlEvent, SetConsoleCtrlHandler,
    };
    // SAFETY: they are calls without pointers. They only affect this process, which exists for
    // this, and the program that shares console `pid`.
    unsafe {
        FreeConsole();
        if AttachConsole(pid) == 0 {
            return false;
        }
        SetConsoleCtrlHandler(None, 1);
        let sent = GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0) != 0;
        // The signal reaches here too; it has to stay alive until then.
        std::thread::sleep(Duration::from_millis(500));
        sent
    }
}

#[cfg(not(windows))]
fn interrupt(pid: u32) -> bool {
    std::process::Command::new("kill").args(["-INT", &pid.to_string()]).status().is_ok_and(|done| done.success())
}

impl Engine {
    pub(crate) async fn tend(self) {
        // Without it, only seeing how much memory it uses is lost.
        let mut system = System::new().ok();
        let mut voice = None;
        loop {
            sleep(PULSE).await;
            self.announce(&mut voice);
            self.stay_awake();
            let now = Local::now().naive_local();
            for server in self.servers() {
                if let Some(system) = &mut system {
                    self.measure(system, &server);
                }
                self.follow_schedule(&server, now);
                self.follow_operators(&server);
                self.backup_if_due(&server, now);
                self.forget_old_pack(&server, now);
            }
        }
    }

    fn measure(&self, system: &mut System, server: &Server) {
        let Some(process) = server.record().process else { return };
        let pid = Pid::from_u32(process.pid);
        let what = ProcessRefreshKind::nothing().with_memory().with_cpu();
        system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, what);
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f32;
        let found = system.process(pid).filter(|p| p.start_time() == process.started);
        let usage = found.map(|p| Usage { memory: p.memory(), cpu: p.cpu_usage() / cores });
        let gone = {
            let mut state = server.state();
            state.usage = usage;
            usage.is_none() && state.phase == Phase::Orphan
        };
        if gone {
            // It closed on its own, or someone closed it from elsewhere.
            self.orphan_gone(server);
        }
        self.touch();
    }

    pub(crate) fn follow_schedule(&self, server: &Arc<Server>, now: NaiveDateTime) {
        let record = server.record();
        let Some(schedule) = record.schedule else { return };
        // When the clock is set back, a stretch that already passed repeats. One very far off comes
        // from when the PC clock was wrong.
        let done = |at| record.schedule_done.is_some_and(|done| done >= at && done <= now + TimeDelta::hours(2));
        if let Some(last) = schedule.last(now).filter(|last| !done(last.at)) {
            server.mark(|r| r.schedule_done = Some(last.at));
            // With the PC asleep at that time, it turns off on waking. Someone who turned it on
            // later is not affected.
            let before = server.state().since.is_some_and(|since| since < last.at);
            if last.on {
                tokio::spawn(self.start_boxed(server.clone(), |phase| phase.idle()));
            } else if before || (now - last.at).num_minutes() < 10 {
                let (engine, id) = (self.clone(), server.id.clone());
                tokio::spawn(async move { engine.stop(&id).await });
            }
        }
        if let Some(next) = schedule.next(now).filter(|e| !e.on)
            && let Ok(game) = self.game(&record.game)
            && let Some(say) = &game.launch.say
        {
            let left = (next.at - now).num_seconds();
            // The most urgent warning due goes first.
            let Some(minutes) = [1, 5].into_iter().find(|m| left <= m * 60) else { return };
            let mut state = server.state();
            if state.phase == Phase::On && !state.players.is_empty() && state.warned != Some((next.at, minutes)) {
                state.warned = Some((next.at, minutes));
                let text = match minutes {
                    1 => t!("The server turns off in 1 minute.").into(),
                    n => t!("The server turns off in {n} minutes."),
                };
                state.send(&say.replace("{}", &text));
            }
        }
    }

    fn backup_if_due(&self, server: &Arc<Server>, now: NaiveDateTime) {
        {
            let mut state = server.state();
            if !backup_due(&state, now) {
                return;
            }
            state.backup_tried = Some(now);
        }
        let (engine, server) = (self.clone(), server.clone());
        tokio::spawn(async move {
            let _busy = server.busy.lock().await;
            // While waiting its turn it may have been turned off.
            if server.state().phase != Phase::On {
                return;
            }
            if let Err(e) = engine.make_backup(&server, Reason::Automatic, None).await {
                let why = explain(&e);
                let again = server.state().backup_trouble.replace(why.clone()).is_some_and(|before| before == why);
                // It is tried every so often: saying it once is enough.
                if !again {
                    server.event(What::BackupFailed(why));
                }
                engine.changed(&server);
            }
        });
    }

    // ── Backups ─────────────────────────────────────────────────────

    pub async fn backup(&self, id: &str) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        self.finish_cut(&server).await?;
        self.make_backup(&server, Reason::Manual, None).await.map(drop)
    }

    /// The backup that already holds what there is now, or a new one. Goes before any change that
    /// could lose it. `None` if there is nothing to lose.
    pub(crate) async fn safeguard(&self, server: &Arc<Server>, spare: Option<&str>) -> Result<Option<Made>> {
        let Some(now) = self.print(server).await? else { return Ok(None) };
        match self.kept(server, |then| then.all == now.all).await? {
            Some(file) => Ok(Some(Made { file, missed: vec![] })),
            None => self.make_backup(server, Reason::Safety, spare).await.map(Some),
        }
    }

    /// The latest backup, if it holds what is needed and can be counted on.
    async fn kept(&self, server: &Server, fits: impl Fn(&Print) -> bool) -> Result<Option<String>> {
        self.relist(server);
        let copy = {
            let state = server.state();
            // Automatic ones get deleted on their own, and this one has to last.
            let lasts = |file: &str| state.backups.iter().any(|b| b.file == file && b.reason != Reason::Automatic);
            let same = state.record.same.as_ref().filter(|same| fits(&same.print) && lasts(&same.copy));
            same.map(|same| same.copy.clone())
        };
        let Some(copy) = copy else { return Ok(None) };
        // Someone may have changed it from Explorer.
        let archive = self.0.dirs.backups(&server.id).join(&copy);
        Ok(tokio::task::spawn_blocking(move || backup::opens(&archive)).await?.then_some(copy))
    }

    async fn print(&self, server: &Server) -> Result<Option<Print>> {
        let record = server.record();
        let (root, exclude) = (server.files(), self.game(&record.game)?.uncopied());
        tokio::task::spawn_blocking(move || backup::print(&root, &exclude, &record.world)).await?
    }

    /// Looks again at which backups there are.
    fn relist(&self, server: &Server) {
        let all = backup::list(&self.0.dirs.backups(&server.id));
        server.state().backups = all;
    }

    /// A world opened without one of its mods loses what belonged to that mod, and it does not come
    /// back on adding it again. So it is saved first. If that cannot be done, the error is
    /// [`NotSaved`].
    pub(crate) async fn keep_world(&self, server: &Arc<Server>) -> Result<()> {
        // Someone may have renamed its folder by hand.
        renew::follow_world(server, self.game(&server.record().game)?)?;
        self.refresh_addons(server);
        let gone = {
            let state = server.state();
            !state.record.opened.is_subset(&addons::keys(&state.addons))
        };
        let world = server.record().world.clone();
        if !gone || !server.files().join(world).is_dir() {
            return Ok(());
        }
        let save = async {
            // With another modpack version its configuration changes too, and the world is already
            // in the earlier backup. Twice would be hundreds of extra megabytes.
            let now = self.print(server).await?.unwrap_or_default();
            if self.kept(server, |then| then.worlds == now.worlds).await?.is_none() {
                self.make_backup(server, Reason::Safety, None).await?;
            }
            anyhow::Ok(())
        };
        Ok(save.await.map_err(|e| NotSaved(explain(&e)))?)
    }

    /// Opens the world without saving it first, even if mods are missing.
    pub async fn start_unsaved(&self, id: &str) -> Result<()> {
        self.server(id)?.edit(|r| r.opened.clear())?;
        self.start(id).await
    }

    /// Makes the backup and deletes the ones to spare, except `spare`. The caller already has the
    /// server reserved.
    pub(crate) async fn make_backup(&self, server: &Arc<Server>, reason: Reason, spare: Option<&str>) -> Result<Made> {
        let game = self.game(&server.record().game)?;
        renew::follow_world(server, game)?;
        let (record, rules, exclude) = (server.record(), game.backup.clone(), game.uncopied());
        let _working = self.work(server, t!("Making a backup"));
        let say = |lines: &[String]| {
            let mut state = server.state();
            lines.iter().for_each(|l| _ = state.send(l));
        };
        let phase = server.state().phase.clone();
        let on = phase == Phase::On;
        // Halfway through turning on or off, it is writing the world, and cannot be asked to wait.
        ensure!(on || !phase.alive(), t!("To make a backup, the server has to be either off or fully on."));
        let proto = game.ports[0].proto;
        let open = on && !shut(server, proto);
        if on {
            let saved = server.saved.notified();
            tokio::pin!(saved);
            saved.as_mut().enable();
            let mut running = server.running.subscribe();
            say(&rules.before);
            let answer = tokio::select! {
                answer = timeout(Duration::from_secs(120), saved) => Some(answer.is_ok()),
                // It is not going to say it any more, and until this ends it cannot be turned on.
                _ = running.wait_for(|running| !running) => None,
            };
            if answer == Some(false) {
                say(&rules.after);
                bail!(t!("The server didn't finish saving the world in time. Try again with fewer people playing."));
            }
            ensure!(
                answer.is_some(),
                t!("The server turned off while the backup was being made, so it would be no good. Make another one now.")
            );
        }
        // With the server on they keep changing, and the fingerprint would say nothing.
        let print = if on { None } else { self.print(server).await? };
        let progress = self.progress(server, t!("Making a backup"));
        let (root, dir, now) = (server.files(), self.0.dirs.backups(&server.id), Local::now().naive_local());
        let (target, version, world, engine) = (dir.clone(), record.version.clone(), record.world.clone(), self.clone());
        let result = tokio::task::spawn_blocking(move || {
            let plan = Plan { world: &world, exclude: &exclude, vital: &rules.vital };
            let on = |done, total| {
                progress(done, Some(total));
                engine.still_open()
            };
            backup::create(&root, &target, &plan, now, reason, &version, &on)
        })
        .await;
        if on {
            say(&game.backup.after);
        }
        let Made { file: made, missed } = result??;
        // Someone may have typed "stop" in the game: on closing it saves the world, and the backup
        // would hold one part from before and another from after. The console says so, but a player can
        // also write it there: if its port was open, what counts is whether it still is.
        let (idle, ending) = {
            let state = server.state();
            (state.phase.idle(), state.fall.ending())
        };
        if on && (idle || if open { shut(server, proto) } else { ending }) {
            let _ = std::fs::remove_file(dir.join(&made));
            bail!(t!("The server turned off while the backup was being made, so it would be no good. Make another one now."));
        }

        let all = backup::list(&dir);
        // The one from the previous modpack is needed while it can be gone back to. And the current
        // one is not the newest if the PC clock was ahead.
        let needed = [spare, record.before.as_ref().map(|b| b.copy.as_str()), Some(&made)];
        let extra = backup::surplus(&all, record.backups.keep, now);
        for old in extra.into_iter().filter(|b| !needed.contains(&Some(b.file.as_str()))) {
            let _ = std::fs::remove_file(dir.join(&old.file));
        }
        {
            let mut state = server.state();
            state.backups = backup::list(&dir);
            state.played = !state.players.is_empty();
            state.backup_trouble = None;
        }
        // The same ones each time are counted only once.
        let news = !missed.is_empty() && server.state().missed != missed;
        if let Some(print) = print.filter(|_| missed.is_empty()) {
            server.mark(|r| r.same = Some(Same { copy: made.clone(), print }));
        }
        server.state().missed.clone_from(&missed);
        server.event(if news { What::BackupWithout(missed.clone()) } else { What::Backup });
        Ok(Made { file: made, missed })
    }

    /// Goes back to a backup. First it saves what there is now, just in case; if that cannot be
    /// done, the error is [`NotSaved`]. With `anyway` it carries on. What did not fit in that
    /// backup is not deleted: the current content stays whole in a separate folder, and it says
    /// which. Nor is what the chosen one could not read, which stays where it is.
    pub async fn restore(&self, id: &str, file: &str, anyway: bool) -> Result<Option<PathBuf>> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(server.state().phase.idle(), t!("Turn off the server before restoring a backup."));
        self.finish_cut(&server).await?;
        self.bring_back(&server, file, anyway, |_| ()).await
    }

    /// The caller already has the server reserved, and it is off. `also` is recorded at the same
    /// time the world is put in place, or not recorded.
    pub(crate) async fn bring_back(
        &self,
        server: &Arc<Server>,
        file: &str,
        anyway: bool,
        also: fn(&mut Record),
    ) -> Result<Option<PathBuf>> {
        self.relist(server);
        let record = server.record();
        let archive = backup::path(&self.0.dirs.backups(&server.id), file)?;
        let chosen =
            server.state().backups.iter().find(|b| b.file == file).cloned().context(t!("That backup is no longer there."))?;
        ensure!(
            Version::parse(&chosen.version) <= Version::parse(&record.version),
            t!(
                "That backup is from {version} and the server is on {own}. Update it first.",
                version = chosen.version,
                own = record.version
            )
        );
        let saved = self.safeguard(server, Some(file)).await;
        if let (Err(e), false) = (&saved, anyway) {
            return Err(NotSaved(explain(e)).into());
        }
        let _working = self.work(server, t!("Restoring the backup"));
        let (one, game) = (server.clone(), self.game(&record.game)?.clone());
        // Who can join and who is in charge stays as it is: in the backup someone may still be an
        // operator after it was taken from them.
        let whole = saved.is_ok_and(|made| made.is_none_or(|made| made.missed.is_empty()));
        let (root, stays) = (server.files(), game.uncopied());
        let settle = move || renew::accept_world(&one, &game, also);
        let done = tokio::task::spawn_blocking(move || backup::restore(&archive, &root, &stays, !whole, &settle));
        let Restored { aside, odd, lacking } = done.await??;
        // It is already done: failing to record it only costs another backup later on.
        if let Ok(Some(print)) = self.print(server).await
            && odd.is_empty()
            && !lacking
        {
            server.mark(|r| r.same = Some(Same { copy: file.into(), print }));
        }
        server.left_out(&odd);
        server.event(What::Restored);
        self.refresh_addons(server);
        Ok(aside)
    }

    /// Sends it to the system recycle bin.
    pub async fn delete_backup(&self, id: &str, file: &str) -> Result<()> {
        let server = self.server(id)?;
        let archive = backup::path(&self.0.dirs.backups(id), file)?;
        // It may already have been deleted from Explorer.
        if archive.exists() {
            self.discard(&archive).await?;
        }
        self.relist(&server);
        self.touch();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::Backup;
    use crate::files::Dirs;
    use crate::tree::tests::temp;
    use chrono::TimeDelta;

    #[test]
    fn playing_a_while_every_night_also_makes_backups() {
        let dir = temp("backup-due");
        Server::save_new(&dir, &Record::new("Island".into(), "minecraft", "paper", "26.3")).unwrap();
        let server = Server::load("island".into(), dir.clone(), &Dirs { root: dir.clone() }).unwrap();
        let now = Local::now().naive_local();
        let ago = |minutes: i64| now - TimeDelta::minutes(minutes);
        let copies = |minutes| {
            vec![Backup { file: "x".into(), at: ago(minutes), reason: Reason::Automatic, version: "26.3".into(), size: 1 }]
        };
        let mut state = server.state();
        (state.phase, state.played, state.since) = (Phase::On, true, Some(ago(60)));
        assert!(backup_due(&state, now), "there are none yet");
        state.backups = copies(5 * 60);
        assert!(!backup_due(&state, now), "they are every six hours");
        state.backups = copies(7 * 60);
        assert!(backup_due(&state, now), "even if it has only been on for one");
        state.since = Some(ago(3));
        assert!(!backup_due(&state, now), "it has just opened");
        (state.since, state.backup_tried) = (Some(ago(60)), Some(ago(5)));
        assert!(!backup_due(&state, now), "the last one failed a moment ago");
        state.backup_tried = Some(ago(20));
        assert!(backup_due(&state, now), "it is tried again, without waiting another six hours");
        (state.backups, state.backup_tried) = (copies(-24 * 60), None);
        assert!(backup_due(&state, now), "that one is from when the clock was ahead");
        state.backups.extend(copies(60));
        assert!(!backup_due(&state, now), "there is another from an hour ago");
        state.backups = copies(7 * 60);
        state.played = false;
        assert!(!backup_due(&state, now), "nobody has played since the last one");
        drop(state);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
