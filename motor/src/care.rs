//! Lo que bonfire hace solo: medir, seguir el horario y guardar copias.

use crate::backup::{self, Reason};
use crate::engine::Engine;
use crate::renew;
use crate::server::{Phase, Server, State, Usage, What};
use crate::version::Version;
use anyhow::{Context, Result, bail, ensure};
use chrono::{Local, NaiveDateTime};
use std::sync::Arc;
use std::time::Duration;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::time::{sleep, timeout};

const PULSE: Duration = Duration::from_secs(2);

/// Minutos que se espera desde que se enciende hasta hacer una copia: mientras
/// entra la gente, se notaría.
const CALM: i64 = 10;

/// Si toca una copia automática. Las horas se cuentan desde la última copia y no
/// desde que se encendió: jugando tres horas cada noche no llegaría nunca.
fn backup_due(state: &State, now: NaiveDateTime) -> bool {
    let Some(hours) = state.record.backups.hours else { return false };
    // Una hora que todavía no llega es de cuando el reloj del PC estaba mal.
    let apart = |at: Option<NaiveDateTime>, minutes: i64| {
        at.map(|at| (now - at).num_minutes()).is_none_or(|gone| gone < 0 || gone >= minutes)
    };
    let every = i64::from(hours) * 60;
    state.phase == Phase::On
        && state.played
        && apart(state.since, CALM)
        && apart(state.backup_tried, every)
        && apart(state.backups.first().map(|b| b.at), every)
}

/// Atiende `--apagar <pid>`: pulsa Ctrl+C en otro programa. Va en un proceso
/// aparte porque en Windows hay que entrar en la consola del otro. Devuelve
/// si se pidió eso, y entonces el programa debe terminar.
pub fn interrupt_if_asked() -> bool {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("--apagar") {
        return false;
    }
    if let Some(pid) = args.next().and_then(|p| p.parse().ok()) {
        interrupt(pid);
    }
    true
}

/// Los programas heredan de quien los abre si atienden Ctrl+C. Sin esto, un
/// servidor podría no enterarse de que se le pide que se apague.
pub(crate) fn listen_to_interrupts() {
    #[cfg(windows)]
    // SAFETY: no usa punteros y solo cambia un permiso de este proceso.
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0);
    }
}

#[cfg(windows)]
fn interrupt(pid: u32) {
    use windows_sys::Win32::System::Console::{
        AttachConsole, CTRL_C_EVENT, FreeConsole, GenerateConsoleCtrlEvent, SetConsoleCtrlHandler,
    };
    // SAFETY: son llamadas sin punteros. Solo afectan a este proceso, que
    // existe para esto, y al programa que comparte la consola `pid`.
    unsafe {
        FreeConsole();
        if AttachConsole(pid) != 0 {
            SetConsoleCtrlHandler(None, 1);
            GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0);
            // La señal también llega aquí; hay que seguir vivo hasta entonces.
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

#[cfg(not(windows))]
fn interrupt(pid: u32) {
    let _ = std::process::Command::new("kill").args(["-INT", &pid.to_string()]).status();
}

impl Engine {
    pub(crate) async fn tend(self) {
        // Sin él solo se deja de ver cuánta memoria gasta.
        let mut system = System::new().ok();
        let mut voice = None;
        loop {
            sleep(PULSE).await;
            self.announce(&mut voice);
            let now = Local::now().naive_local();
            for server in self.servers() {
                if let Some(system) = &mut system {
                    self.measure(system, &server);
                }
                self.follow_schedule(&server, now);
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
        let usage = system.process(pid).map(|p| Usage { memory: p.memory(), cpu: p.cpu_usage() / cores });
        server.state().usage = usage;
        self.touch();
    }

    pub(crate) fn follow_schedule(&self, server: &Arc<Server>, now: NaiveDateTime) {
        let record = server.record();
        let Some(schedule) = record.schedule else { return };
        if let Some(last) = schedule.last(now)
            && record.schedule_done != Some(last.at)
        {
            let _ = server.edit(|r| r.schedule_done = Some(last.at));
            let engine = self.clone();
            if last.on {
                tokio::spawn(engine.start_boxed(server.clone()));
            } else if (now - last.at).num_minutes() < 10 {
                let id = server.id.clone();
                tokio::spawn(async move { engine.stop(&id).await });
            }
        }
        if let Some(next) = schedule.next(now).filter(|e| !e.on)
            && let Ok(game) = self.game(&record.game)
            && let Some(say) = &game.launch.say
        {
            let left = (next.at - now).num_seconds();
            // Primero el aviso más urgente que toque.
            let Some(minutes) = [1, 5].into_iter().find(|m| left <= m * 60) else { return };
            let mut state = server.state();
            if state.phase == Phase::On && !state.players.is_empty() && state.warned != Some((next.at, minutes)) {
                state.warned = Some((next.at, minutes));
                let text = if minutes == 1 { "1 minuto".into() } else { format!("{minutes} minutos") };
                state.send(&say.replace("{}", &format!("El servidor se apaga en {text}.")));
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
            // Mientras esperaba su turno se pudo apagar.
            if server.state().phase != Phase::On {
                return;
            }
            if let Err(e) = engine.make_backup(&server, Reason::Automatic, None).await {
                server.event(What::BackupFailed(format!("{e:#}")));
                engine.changed(&server);
            }
        });
    }

    // ── Copias ────────────────────────────────────────────────

    pub async fn backup(&self, id: &str) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        self.finish_cut(&server).await?;
        self.make_backup(&server, Reason::Manual, None).await.map(drop)
    }

    /// Hace la copia y borra las que sobren, menos `spare`. Quien llama ya
    /// tiene reservado el servidor. Devuelve el nombre del archivo.
    pub(crate) async fn make_backup(&self, server: &Arc<Server>, reason: Reason, spare: Option<&str>) -> Result<String> {
        let record = server.record();
        let rules = self.game(&record.game)?.backup.clone();
        let _working = self.work(server, "Haciendo una copia");
        let say = |lines: &[String]| {
            let mut state = server.state();
            lines.iter().for_each(|l| _ = state.send(l));
        };
        let phase = server.state().phase.clone();
        let on = phase == Phase::On;
        // A medio abrir o cerrar está escribiendo el mundo, y no se le puede pedir
        // que espere.
        ensure!(on || !phase.alive(), "Para hacer una copia, el servidor tiene que estar apagado o encendido del todo.");
        if on {
            let saved = server.saved.notified();
            tokio::pin!(saved);
            saved.as_mut().enable();
            say(&rules.before);
            if timeout(Duration::from_secs(120), saved).await.is_err() {
                say(&rules.after);
                bail!("El servidor no terminó de guardar el mundo a tiempo. Prueba otra vez con menos gente jugando.");
            }
        }
        let progress = self.progress(server, "Haciendo una copia");
        let (root, dir, now) = (server.files(), self.0.dirs.backups(&server.id), Local::now().naive_local());
        let (target, version) = (dir.clone(), record.version.clone());
        let result = tokio::task::spawn_blocking(move || {
            backup::create(&root, &target, &rules.exclude, now, reason, &version, &|done, total| progress(done, Some(total)))
        })
        .await;
        if on {
            say(&self.game(&server.record().game)?.backup.after);
        }
        let made = result??;
        // Alguien pudo escribir «stop» en el juego: al cerrarse guarda el mundo, y
        // la copia llevaría una parte de antes y otra de después.
        let cut = on && {
            let state = server.state();
            state.phase.idle() || state.fall.ending()
        };
        if cut {
            let _ = std::fs::remove_file(dir.join(&made));
            bail!("El servidor se apagó mientras se hacía la copia, y así no serviría. Haz otra ahora.");
        }

        let all = backup::list(&dir);
        // La del modpack de antes hace falta mientras se pueda volver a él. Y la de
        // ahora no es la más nueva si el reloj del PC iba adelantado.
        let needed = [spare, record.before.as_ref().map(|b| b.copy.as_str()), Some(&made)];
        for old in backup::surplus(&all, record.backups.keep).into_iter().filter(|b| !needed.contains(&Some(b.file.as_str()))) {
            let _ = std::fs::remove_file(dir.join(&old.file));
        }
        {
            let mut state = server.state();
            state.backups = backup::list(&dir);
            state.played = !state.players.is_empty();
        }
        server.event(What::Backup);
        Ok(made)
    }

    /// Vuelve a una copia. Antes guarda el estado actual, por si acaso.
    pub async fn restore(&self, id: &str, file: &str) -> Result<()> {
        let server = self.server(id)?;
        let _busy = self.reserve(&server)?;
        ensure!(server.state().phase.idle(), "Apaga el servidor antes de restaurar una copia.");
        self.finish_cut(&server).await?;
        self.bring_back(&server, file).await
    }

    /// Quien llama ya tiene reservado el servidor, y está apagado.
    pub(crate) async fn bring_back(&self, server: &Arc<Server>, file: &str) -> Result<()> {
        let record = server.record();
        let archive = backup::path(&self.0.dirs.backups(&server.id), file)?;
        let chosen = server.state().backups.iter().find(|b| b.file == file).cloned().context("Esa copia ya no existe.")?;
        ensure!(
            Version::parse(&chosen.version) <= Version::parse(&record.version),
            "Esa copia es de la versión {} y el servidor está en la {}. Actualízalo antes.",
            chosen.version,
            record.version
        );
        self.make_backup(server, Reason::Safety, Some(file)).await?;
        let _working = self.work(server, "Restaurando la copia");
        let game = self.game(&record.game)?;
        let (root, exclude) = (server.files(), game.backup.exclude.clone());
        tokio::task::spawn_blocking(move || backup::restore(&archive, &root, &exclude)).await??;
        renew::accept_world(server, game)?;
        server.event(What::Restored);
        self.refresh_addons(server);
        Ok(())
    }

    /// La manda a la papelera del sistema.
    pub async fn delete_backup(&self, id: &str, file: &str) -> Result<()> {
        let server = self.server(id)?;
        let dir = self.0.dirs.backups(id);
        let path = backup::path(&dir, file)?;
        tokio::task::spawn_blocking(move || trash::delete(path)).await?.context("No se pudo mover a la papelera")?;
        server.state().backups = backup::list(&dir);
        self.touch();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::Backup;
    use crate::files::Dirs;
    use crate::server::Record;
    use crate::tree::tests::temp;
    use chrono::TimeDelta;

    #[test]
    fn jugar_un_rato_cada_noche_tambien_hace_copias() {
        let dir = temp("toca-copia");
        Server::save_new(&dir, &Record::new("Isla".into(), "minecraft", "paper", "26.3")).unwrap();
        let server = Server::load("isla".into(), dir.clone(), &Dirs { root: dir.clone() }).unwrap();
        let now = Local::now().naive_local();
        let ago = |minutes: i64| now - TimeDelta::minutes(minutes);
        let copies = |minutes| {
            vec![Backup { file: "x".into(), at: ago(minutes), reason: Reason::Automatic, version: "26.3".into(), size: 1 }]
        };
        let mut state = server.state();
        (state.phase, state.played, state.since) = (Phase::On, true, Some(ago(60)));
        assert!(backup_due(&state, now), "todavía no hay ninguna");
        state.backups = copies(5 * 60);
        assert!(!backup_due(&state, now), "son cada seis horas");
        state.backups = copies(7 * 60);
        assert!(backup_due(&state, now), "aunque solo lleve una encendido");
        state.since = Some(ago(3));
        assert!(!backup_due(&state, now), "acaba de abrir");
        (state.since, state.backup_tried) = (Some(ago(60)), Some(ago(30)));
        assert!(!backup_due(&state, now), "la última falló hace poco");
        (state.backups, state.backup_tried) = (copies(-24 * 60), None);
        assert!(backup_due(&state, now), "esa es de cuando el reloj iba adelantado");
        state.played = false;
        assert!(!backup_due(&state, now), "nadie jugó desde la última");
        drop(state);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
