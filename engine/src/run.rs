//! Arrancar, escuchar y apagar el programa del servidor.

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

/// Más caídas que estas en una hora y deja de encenderlo solo.
const FALLS: usize = 3;

/// Lo que cabe en una línea de la consola. Una más larga se corta.
const WIDEST: u64 = 64 << 10;
/// A cuántos se recuerda por no estar en la lista del juego.
const KNOCKS: usize = 50;

const SECOND: Duration = Duration::from_secs(1);

/// Lo que se espera a un programa que debería estar terminando, en segundos.
#[derive(Clone, Copy)]
struct Patience {
    /// Sin que haga nada.
    quiet: u64,
    /// En total, aunque siga.
    most: u64,
    /// Escribir en el disco también es hacer algo.
    disk: bool,
}

/// Ya no tiene nada que guardar: si se calla, está colgado.
const SAVED: Patience = Patience { quiet: 15, most: 90, disk: false };

/// Puede estar guardando. Un mundo grande tarda minutos, y no lo cuenta.
fn saving(quiet: u64) -> Patience {
    Patience { quiet, most: quiet.max(600), disk: true }
}

/// Mira si un programa sigue haciendo algo. Cuenta vueltas de un segundo y no el
/// reloj: si el PC se duerme, la hora salta y parecería que lleva horas quieto.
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

    /// Una vuelta más. `lines` son las que lleva escritas en la consola. Dice si ya
    /// no hay nada que esperar.
    fn tired(&mut self, lines: u64) -> bool {
        let now = (lines, self.written().unwrap_or_default());
        self.still = if now == self.last { self.still + 1 } else { 0 };
        (self.last, self.turns) = (now, self.turns + 1);
        self.still >= self.patience.quiet || self.turns >= self.patience.most
    }
}

/// Espera a que se cierre. Da `false` si parece que ya no lo va a hacer.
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

/// Cuándo empezó ese proceso. Windows reutiliza los números, así que con el
/// número solo no basta para saber si es el mismo.
pub(crate) fn started(pid: u32) -> Option<u64> {
    let mut system = System::new().ok()?;
    let pid = Pid::from_u32(pid);
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
    system.process(pid).map(|p| p.start_time())
}

pub(crate) fn quiet(command: &mut Command) {
    // CREATE_NO_WINDOW: sin esto se abriría una ventana negra.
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

    /// Quien llama ya tiene reservado el servidor.
    async fn start_reserved(&self, server: &Arc<Server>) -> Result<()> {
        self.still_open()?;
        match server.state().phase {
            Phase::Off | Phase::Crashed(_) => {}
            Phase::Installing | Phase::NotInstalled(_) => bail!("Todavía no está instalado."),
            Phase::Orphan => bail!("Quedó encendido de la última vez. Apágalo primero."),
            Phase::Starting(_) | Phase::On | Phase::Stopping => return Ok(()),
        }
        let result = async {
            // Con el mundo quieto, que es cuando se puede guardar.
            self.finish_cut(server).await?;
            self.keep_world(server).await?;
            {
                let mut state = server.state();
                state.phase = Phase::Starting("Preparando".into());
                state.fall = Fall::default();
            }
            self.changed(server);
            self.launch(server).await
        };
        let result = result.await;
        match &result {
            Ok(true) => {}
            // Se arrepintió antes de que se abriera nada.
            Ok(false) => server.state().phase = Phase::Off,
            Err(e) => {
                let trouble = match e.downcast_ref::<NotSaved>() {
                    Some(NotSaved(why)) => Trouble {
                        unsaved: true,
                        ..Trouble::new(
                            "No se pudo guardar el mundo antes de abrirlo",
                            format!("Le faltan mods que tenía la última vez, y al abrirlo así pierde lo que era de ellos. {why}"),
                        )
                    },
                    None => Trouble::new("No se pudo encender", explain(e)),
                };
                server.state().phase = Phase::Crashed(trouble);
            }
        }
        self.changed(server);
        result.map(drop)
    }

    /// Da `false` si mientras se preparaba alguien lo apagó.
    async fn launch(&self, server: &Arc<Server>) -> Result<bool> {
        let record = server.record();
        let game = self.game(&record.game)?;
        let build = record.build.as_ref().context("Todavía no está instalado.")?;
        let java = {
            let _working = self.work(server, "Preparando");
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
        let (program, args) = line.split_first().context("El perfil del juego no dice cómo arrancarlo.")?;
        let mut command = Command::new(program);
        command.args(args).current_dir(server.files());
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        quiet(&mut command);
        java::alone(&mut command);
        self.still_open()?;
        if !matches!(server.state().phase, Phase::Starting(_)) {
            return Ok(false);
        }
        let mut child = command.spawn().with_context(|| format!("No se pudo abrir {program}"))?;
        let pid = child.id().unwrap_or_default();
        let process = started(pid).map(|started| Process { pid, started });

        let (send, inbox) = mpsc::unbounded_channel();
        let stdin = child.stdin.take().context("sin entrada")?;
        {
            let mut state = server.state();
            state.stdin = Some(send);
            state.launched = Some(launched);
            state.played = false;
        }
        // Ya está abierto: aunque no se pueda apuntar, hay que vigilarlo. Solo se
        // perdería reconocerlo si bonfire se cerrara de golpe.
        server.mark(|r| r.process = process);
        server.running.send_replace(true);
        tokio::spawn(self.clone().watch(server.clone(), child, stdin, inbox));
        Ok(true)
    }

    /// Los puertos que abren sus mods van siempre con el mismo número: se le quitan
    /// a quien se pueda y, si los tiene otro servidor encendido, se dice cuál. El
    /// de voz cierra el servidor entero cuando no puede abrir el suyo.
    async fn clear_sides(&self, server: &Arc<Server>, record: &Record) -> Result<()> {
        let (_, sides) = self.shared_ports(server, record)?;
        for (side, number) in sides.iter().filter(|(side, _)| !side.page) {
            let rival = self.servers().into_iter().filter(|s| s.id != server.id).find_map(|s| {
                let state = s.state();
                let same = state.phase.alive() && state.sides.iter().any(|(_, n)| n == number);
                same.then(|| state.record.name.clone())
            });
            if let Some(rival) = rival {
                let what = side.name.to_lowercase();
                bail!(
                    "«{rival}» está encendido y usa el mismo puerto para su {what}, el {number}. Apágalo primero, o cambia ese número en la configuración del mod."
                );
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
        // Un proceso hijo del juego podría dejar la salida abierta.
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
            // Lo que sobra de una muy larga no es otra línea.
            if !rest {
                self.hear(&server, String::from_utf8_lossy(&raw).trim_end_matches(['\r', '\n']));
            }
            rest = !raw.ends_with(b"\n");
            raw.clear();
        }
    }

    /// Entiende cada línea de la consola: si ya abrió, quién entró, qué falló.
    fn hear(&self, server: &Arc<Server>, raw: &str) {
        let record = server.record();
        let Ok(game) = self.game(&record.game) else { return };
        // Con gente dentro no se separa nada: lo que escriben podría fingir otra línea.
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
            let sign = state.fall.learn(game, &record.kind, &heard, !starting);
            if starting {
                state.fall.clues.learn(&game.log, text);
            }
            let broken = state.fall.broken;
            match &mut state.phase {
                _ if sign == Some(Sign::Saved) => patience = Some(SAVED),
                Phase::Starting(step) if sign == Some(Sign::Breaks) => {
                    *step = "Algo falló. Cerrando".into();
                    patience = Some(SAVED);
                }
                // Con un mundo abierto puede pasar mucho rato guardando callado.
                Phase::On if sign == Some(Sign::Closing) && broken => patience = Some(saving(game.launch.stop_seconds)),
                Phase::Starting(_) if game.log.ready.0.is_match(text) => {
                    ready = true;
                    state.phase = Phase::On;
                    state.since = Some(Local::now().naive_local());
                    // Si llegó hasta aquí, lo que se quejó no lo paraba.
                    state.fall = Fall::default();
                }
                Phase::Starting(step) if !broken => {
                    if let Some(found) = game.log.steps.iter().find(|s| s.pattern.0.is_match(text)) {
                        *step = found.text.clone();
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
            // Los mods que abren un puerto escriben el número al arrancar.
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

    /// Manda por la consola los ajustes que no van en un archivo.
    fn apply_settings(&self, server: &Server) {
        let record = server.record();
        let Ok(game) = self.game(&record.game) else { return };
        for (key, value, command) in game.commands(&record.version, &record.settings, &record.applied) {
            if server.state().send(&command) {
                server.mark(|r| _ = r.applied.insert(key, value));
            }
        }
    }

    /// `forced`: hubo que cerrarlo desde aquí, así que su código de salida no dice
    /// nada.
    fn finished(&self, server: &Arc<Server>, status: Option<ExitStatus>, forced: bool) {
        self.refresh_addons(server);
        let loaders = self.loaders_of(&server.record()).unwrap_or_default();
        let (crash, again, lost) = {
            let mut state = server.state();
            let lost = forced && !state.fall.saved;
            let clean = status.is_some_and(|s| s.success()) || state.fall.saved && (forced || !state.fall.closes);
            let was_on = state.phase == Phase::On;
            let fall = std::mem::take(&mut state.fall);
            // Encendido y con salida limpia: alguien escribió «stop» en el juego.
            // Minecraft sale igual de limpio cuando se rompe, pero antes lo dice.
            let crash = state.phase != Phase::Stopping && (fall.broken || !(was_on && clean));
            // Si llegó a abrir, sus mods estaban bien.
            let fix = if was_on { None } else { fall.fix(&state.addons, &loaders) };
            let last = state.lines.iter().rev().filter(|l| l.level == Level::Error).find_map(|l| log::gist(&l.text));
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

    /// Lo enciende cuando termine lo que esté haciendo, si entonces todavía toca:
    /// nadie va a volver a pulsar el botón.
    ///
    /// Encender lleva a vigilar, y vigilar a veces a encender otra vez. El
    /// compilador necesita que ese círculo pase por una caja.
    pub(crate) fn start_boxed(
        &self,
        server: Arc<Server>,
        still: fn(&Phase) -> bool,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<()>> + Send>> {
        let engine = self.clone();
        Box::pin(async move {
            let _busy = server.busy.lock().await;
            // Mientras esperaba lo pudieron borrar.
            engine.server(&server.id)?;
            if still(&server.state().phase) { engine.start_reserved(&server).await } else { Ok(()) }
        })
    }

    /// Lo apaga bien, guardando el mundo. Si no responde, lo cierra a la fuerza.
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
        // Si hay una copia en marcha, se espera a que termine.
        let _busy = server.busy.lock().await;
        // Estaba a medio encender, y no llegó a abrirse.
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

    /// Escribe una orden en la consola del servidor.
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
        if sent { Ok(()) } else { bail!("El servidor está apagado y no puede recibir órdenes.") }
    }

    /// Apaga todo antes de cerrar la ventana.
    pub async fn shutdown(&self) {
        // Desde aquí no se enciende nada más, y una copia a medias se deja.
        self.0.closing.send_replace(true);
        let ids: Vec<String> = self.servers().iter().map(|s| s.id.clone()).collect();
        let stops: Vec<_> = ids
            .into_iter()
            .map(|id| {
                let engine = self.clone();
                tokio::spawn(async move {
                    let _ = engine.stop(&id).await;
                    // Puede que ya se estuviera apagando por otro lado.
                    if let Ok(server) = engine.server(&id) {
                        let _ = server.running.subscribe().wait_for(|r| !r).await;
                        let host = server.host.lock().unwrap().take();
                        if let Some(host) = host {
                            host.shutdown().await;
                        }
                        // Una copia o un cambio de modpack a medias se tendría que
                        // deshacer al volver. Una instalación sigue por donde iba.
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

    // ── El que quedó encendido ────────────────────────────────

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
        // Sin enterarse no guardaría nada: a la fuerza no se cierra.
        ensure!(
            asked || !alive(),
            "No se le pudo pedir que se apague. Entra al juego con tu jugador y escribe /stop, y así guarda el mundo antes de cerrarse."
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

    /// El que quedó encendido ya no está.
    pub(crate) fn orphan_gone(&self, server: &Server) {
        server.mark(|r| r.process = None);
        server.state().phase = Phase::Off;
        server.event(What::Off);
        self.changed(server);
    }

    // ── La puerta para los amigos ─────────────────────────────

    /// Sin conexión, el servidor funciona igual para quien está en este PC.
    pub(crate) async fn host_or_warn(&self, server: &Arc<Server>) {
        if let Err(e) = self.host_ready(server).await {
            server.state().push(Level::Error, &format!("Tus amigos no pueden entrar: {}", explain(&e)));
            self.touch();
        }
    }

    /// Abre el túnel de este servidor o lo pone en el puerto actual.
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

    /// El puerto del juego y los que abren sus mods, con lo que va por cada uno
    /// de estos.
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

    /// Un amigo solo puede pedir una cosa, y solo si tiene permiso.
    fn answer(&self, server: &Arc<Server>, friend: &str, text: &str) -> String {
        let allowed = server.record().friends.get(friend).is_some_and(|a| a.can_start);
        if text != "encender" {
            return REFUSALS[0].into();
        }
        if !allowed {
            return REFUSALS[1].into();
        }
        {
            // Si está a medias de otra cosa, se enciende al terminar: con pedirlo una
            // vez basta.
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

/// Con algunos mods, el programa sigue abierto aunque el juego haya terminado.
/// Se cierra cuando se acaba la paciencia.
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
        // Lo primero que hace al terminar es cerrar su puerta. Si se puede seguir
        // entrando, esa línea no era del juego.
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
    fn se_espera_mientras_haga_algo() {
        let mut eye = Eye::on(None, Patience { quiet: 3, most: 8, disk: false });
        // Las líneas que lleva escritas en cada vuelta.
        let turns = [1, 1, 1, 2, 2, 2].map(|lines| eye.tired(lines));
        assert_eq!(turns, [false; 6], "habló a tiempo");
        assert!(eye.tired(2), "lleva tres vueltas callado");
        let mut eye = Eye::on(None, Patience { quiet: 3, most: 8, disk: false });
        assert_eq!((1..=8).find(|turn| eye.tired(*turn)), Some(8), "tampoco se espera para siempre");
    }

    #[test]
    fn guardar_callado_tambien_es_hacer_algo() {
        let pid = std::process::id();
        let own = started(pid).map(|started| Process { pid, started });
        let mut eye = Eye::on(own, Patience { quiet: 2, most: 50, disk: true });
        let file = std::env::temp_dir().join(format!("bonfire-guarda-{pid}"));
        for turn in 0..5 {
            std::fs::write(&file, vec![turn; 1 << 20]).unwrap();
            assert!(!eye.tired(7), "vuelta {turn}");
        }
        std::fs::remove_file(&file).unwrap();
    }
}
