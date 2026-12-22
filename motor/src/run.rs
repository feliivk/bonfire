//! Arrancar, escuchar y apagar el programa del servidor.

use crate::command;
use crate::engine::Engine;
use crate::fall::{Fall, Sign};
use crate::log::{self, Level};
use crate::players::is_name;
use crate::server::{Phase, Player, Process, Record, Server, Side, Trouble, What, Who};
use anyhow::{Context, Result, bail};
use chrono::Local;
use regex_lite::Captures;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};
use tunel::{Host, Port, Store};

/// Más caídas que estas en una hora y deja de encenderlo solo.
const FALLS: usize = 3;

/// Con este silencio, uno que ya no tiene nada que guardar está colgado.
const SILENCE: Duration = Duration::from_secs(15);

/// Cuándo empezó ese proceso. Windows reutiliza los números, así que con el
/// número solo no basta para saber si es el mismo.
pub(crate) fn started(pid: u32) -> Option<u64> {
    let mut system = System::new().ok()?;
    let pid = Pid::from_u32(pid);
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
    system.process(pid).map(|p| p.start_time())
}

/// La dirección que enseña la consola: `127.0.0.1`, `[::1]`, `[fe80::1%5]`…
fn address(text: &str) -> Option<IpAddr> {
    let text = text.trim_matches(['[', ']']);
    let ip: IpAddr = text.split('%').next()?.parse().ok()?;
    Some(ip.to_canonical())
}

/// Cada amigo llega por el túnel con su propia dirección.
fn who(server: &Server, ip: &str) -> Who {
    match address(ip) {
        Some(IpAddr::V4(Ipv4Addr::LOCALHOST) | IpAddr::V6(Ipv6Addr::LOCALHOST)) => Who::Owner,
        Some(ip) => server.friend_at(&ip.to_string()).map_or(Who::Unknown, Who::Friend),
        None => Who::Unknown,
    }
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
        {
            let mut state = server.state();
            match state.phase {
                Phase::Off | Phase::Crashed(_) => {}
                Phase::Installing | Phase::NotInstalled(_) => bail!("Todavía no está instalado."),
                Phase::Orphan => bail!("Quedó encendido de la última vez. Apágalo primero."),
                Phase::Starting(_) | Phase::On | Phase::Stopping => return Ok(()),
            }
            state.phase = Phase::Starting("Preparando".into());
            state.fall = Fall::default();
        }
        self.changed(server);
        let result = self.launch(server).await;
        if let Err(e) = &result {
            server.state().phase = Phase::Crashed(Trouble::new("No se pudo encender", format!("{e:#}")));
        }
        self.changed(server);
        result
    }

    async fn launch(&self, server: &Arc<Server>) -> Result<()> {
        self.finish_cut(server).await?;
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

        let line = command::build(&game.launch, &record, build, &java, self.temp())?;
        let (program, args) = line.split_first().context("El perfil del juego no dice cómo arrancarlo.")?;
        let mut command = Command::new(program);
        command.args(args).current_dir(server.files());
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        quiet(&mut command);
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
        let _ = server.edit(|r| r.process = process);
        server.running.send_replace(true);
        tokio::spawn(self.clone().watch(server.clone(), child, stdin, inbox));
        Ok(())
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
        let mut raw = vec![];
        while let Ok(1..) = pipe.read_until(b'\n', &mut raw).await {
            self.hear(&server, String::from_utf8_lossy(&raw).trim_end_matches(['\r', '\n']));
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
        let player = |found: Captures| Player {
            who: found.name("ip").map_or(Who::Unknown, |ip| who(server, ip.as_str())),
            name: found["player"].to_string(),
        };
        let joined = game.log.joined.0.captures(text).map(player);
        let refused = game.allowlist.as_ref().and_then(|l| l.refused.0.captures(text)).map(player);
        let left = game.log.left.0.captures(text).map(|found| found["player"].to_string());

        let mut ready = false;
        let mut gone = false;
        let mut knocked = false;
        let limit = Duration::from_secs(game.launch.stop_seconds);
        let mut quiet = None;
        {
            let mut state = server.state();
            state.push(heard.level, text);
            let sign = state.fall.learn(game, &record.kind, &heard);
            if starting {
                state.fall.clues.learn(&game.log, text);
            }
            let broken = state.fall.broken;
            match &mut state.phase {
                _ if sign == Some(Sign::Saved) => quiet = Some(SILENCE),
                Phase::Starting(step) if sign == Some(Sign::Breaks) => {
                    *step = "Algo falló. Cerrando".into();
                    quiet = Some(SILENCE);
                }
                // Con un mundo abierto puede pasar mucho rato guardando callado.
                Phase::On if sign == Some(Sign::Closing) && broken => quiet = Some(limit),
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
            }
            if let Some(name) = &left {
                let before = state.players.len();
                state.players.retain(|p| p.name != *name);
                gone = state.players.len() != before;
            }
        }
        if let Some(quiet) = quiet {
            close_if_stuck(server, quiet, limit);
        }
        if game.backup.saved.0.is_match(text) {
            server.saved.notify_waiters();
        }
        let notable = ready || joined.is_some() || gone || knocked;
        if ready {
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
        if let Some(player) = joined {
            let friend = player.friend();
            server.note(|diary| diary.came(&player.name, friend.clone(), now));
            let _ = server.edit(|r| {
                let access = match &player.who {
                    Who::Owner => Some(&mut r.owner),
                    Who::Friend(name) => r.friends.get_mut(name),
                    Who::Unknown => None,
                };
                // Con otra cuenta, el permiso se le da de nuevo.
                if let Some(access) = access.filter(|a| a.player.as_ref() != Some(&player.name)) {
                    let old = access.player.replace(player.name.clone());
                    if std::mem::take(&mut access.granted) {
                        r.demote.extend(old);
                    }
                }
            });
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
                let _ = server.edit(|r| r.applied.insert(key, value));
            }
        }
    }

    /// Da y quita el permiso de operador a quien corresponda. Apagado no hace
    /// nada: queda pendiente hasta que se encienda.
    pub(crate) fn sync_operators(&self, server: &Server) -> Result<()> {
        let record = server.record();
        let Some(rules) = &self.game(&record.game)?.operator else { return Ok(()) };
        if server.state().phase != Phase::On {
            return Ok(());
        }
        let mut orders: Vec<(String, &String)> = record.demote.iter().map(|p| (p.clone(), &rules.revoke)).collect();
        server.edit(|r| {
            r.demote.clear();
            for access in r.friends.values_mut().chain([&mut r.owner]).filter(|a| a.operator != a.granted) {
                if let Some(player) = &access.player {
                    orders.push((player.clone(), if access.operator { &rules.grant } else { &rules.revoke }));
                    access.granted = access.operator;
                }
            }
        })?;
        // Sin cuentas de pago alguien puede llamarse `@a`, y sería una orden para todos.
        for (player, order) in orders.iter().filter(|(player, _)| is_name(player)) {
            server.state().send(&order.replace("{player}", player));
        }
        Ok(())
    }

    /// `forced`: hubo que cerrarlo desde aquí, así que su código de salida no dice
    /// nada.
    fn finished(&self, server: &Arc<Server>, status: Option<ExitStatus>, forced: bool) {
        self.refresh_addons(server);
        let loaders = self.loaders_of(&server.record()).unwrap_or_default();
        let (crash, again) = {
            let mut state = server.state();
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
            (crash.then_some(trouble), again)
        };
        server.note(|diary| diary.went(None, Local::now().naive_local()));
        let _ = server.edit(|r| r.process = None);
        server.running.send_replace(false);
        server.event(match crash {
            Some(trouble) => What::Crashed(trouble.title),
            None => What::Off,
        });
        self.changed(server);
        if again {
            let (engine, server) = (self.clone(), server.clone());
            tokio::spawn(async move {
                sleep(Duration::from_secs(5)).await;
                if matches!(server.state().phase, Phase::Crashed(_)) {
                    let _ = engine.start_boxed(server).await;
                }
            });
        }
    }

    /// Encender lleva a vigilar, y vigilar a veces a encender otra vez. El
    /// compilador necesita que ese círculo pase por una caja.
    pub(crate) fn start_boxed(&self, server: Arc<Server>) -> std::pin::Pin<Box<dyn Future<Output = Result<()>> + Send>> {
        let engine = self.clone();
        Box::pin(async move { engine.start_server(&server).await })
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
        let launch = &self.game(&server.record().game)?.launch;
        let limit = Duration::from_secs(launch.stop_seconds);
        if orphan {
            self.stop_orphan(&server, limit).await;
            server.edit(|r| r.process = None)?;
            server.state().phase = Phase::Off;
            server.event(What::Off);
            self.changed(&server);
            return Ok(());
        }
        server.state().send(&launch.stop);
        let mut running = server.running.subscribe();
        if timeout(limit, running.wait_for(|r| !r)).await.is_err() {
            server.kill.notify_waiters();
            let _ = timeout(Duration::from_secs(10), running.wait_for(|r| !r)).await;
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
                        if !installing {
                            let _ = server.busy.lock().await;
                        }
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
                let _ = server.edit(|r| r.process = None);
            }
        }
    }

    async fn stop_orphan(&self, server: &Server, limit: Duration) {
        let Some(process) = server.record().process else { return };
        let alive = || started(process.pid) == Some(process.started);
        let mut helper = Command::new(&self.0.helper);
        helper.arg("--apagar").arg(process.pid.to_string());
        quiet(&mut helper);
        let asked = helper.status().await.is_ok();
        let until = Instant::now() + if asked { limit } else { Duration::ZERO };
        while alive() && Instant::now() < until {
            sleep(Duration::from_millis(300)).await;
        }
        if alive()
            && let Ok(mut system) = System::new()
        {
            let pid = Pid::from_u32(process.pid);
            system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
            system.process(pid).map(|p| p.kill());
        }
    }

    // ── La puerta para los amigos ─────────────────────────────

    /// Sin conexión, el servidor funciona igual para quien está en este PC.
    pub(crate) async fn host_or_warn(&self, server: &Arc<Server>) {
        if let Err(e) = self.host_ready(server).await {
            server.state().push(Level::Error, &format!("Tus amigos no pueden entrar: {e:#}"));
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
        for side in &game.side_ports {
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
            return "Tu amigo tiene otra versión de bonfire y no entiende ese pedido.".into();
        }
        if !allowed {
            return "Tu amigo no te dio permiso para encenderlo.".into();
        }
        if !server.state().phase.idle() {
            return "ok".into();
        }
        server.event(What::OnBy(friend.into()));
        tokio::spawn(self.start_boxed(server.clone()));
        "ok".into()
    }

    #[doc(hidden)]
    pub fn host_addr(&self, id: &str) -> Option<tunel::EndpointAddr> {
        self.server(id).ok()?.host.lock().unwrap().as_ref().map(|h| h.addr())
    }
}

/// Con algunos mods, el programa sigue abierto aunque el juego haya terminado.
/// Se cierra cuando lleva `quiet` sin decir nada o, como mucho, en `limit`.
fn close_if_stuck(server: &Arc<Server>, quiet: Duration, limit: Duration) {
    let server = server.clone();
    tokio::spawn(async move {
        let (since, mut running) = (Instant::now(), server.running.subscribe());
        let mut last = (server.state().count, since);
        while timeout(Duration::from_secs(1), running.wait_for(|r| !r)).await.is_err() {
            let lines = server.state().count;
            if lines != last.0 {
                last = (lines, Instant::now());
            }
            if last.1.elapsed() >= quiet || since.elapsed() >= limit {
                return server.kill.notify_waiters();
            }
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
    fn entiende_las_direcciones_de_la_consola() {
        let read = |text| address(text).map(|ip| ip.to_string());
        assert_eq!(read("127.77.0.3").as_deref(), Some("127.77.0.3"));
        for own in ["127.0.0.1", "[::ffff:127.0.0.1]"] {
            assert_eq!(read(own).as_deref(), Some("127.0.0.1"));
        }
        for own in ["[::1]", "[0:0:0:0:0:0:0:1%0]"] {
            assert_eq!(read(own).as_deref(), Some("::1"));
        }
        assert_eq!(read("raro"), None);
    }
}
