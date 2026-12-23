//! Cómo se cuenta cada cosa: estados, fechas, tamaños y listas de nombres.

use chrono::{Datelike, NaiveDateTime};
use engine::worlds::World;
use engine::{GuestPhase, GuestView, HostState, Phase, Player, Record, ServerView, Things, Trouble, What, Who, Why};
use std::path::Path;
use std::time::Duration;

/// El color del punto que acompaña a un estado.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tone {
    Off,
    Busy,
    On,
    Bad,
}

impl Tone {
    pub fn id(self) -> &'static str {
        match self {
            Tone::Off => "off",
            Tone::Busy => "busy",
            Tone::On => "on",
            Tone::Bad => "bad",
        }
    }
}

/// Por qué no está encendido: un título y una explicación. Lo que se adivina se
/// dice como tal.
pub fn broken(trouble: &Trouble) -> (String, String) {
    let Some(fix) = &trouble.fix else { return (trouble.title.clone(), trouble.help.clone()) };
    let (who, by, one) = (names(&fix.names, 3), names(&fix.needed, 3), fix.names.len() == 1);
    let ask = format!("{} {} {by}.", if one { "Lo" } else { "Los" }, if fix.needed.len() == 1 { "pide" } else { "piden" });
    let works = if fix.needed.len() == 1 { "funciona" } else { "funcionan" };
    let without = if one { "él" } else { "ellos" };
    let title = match (fix.why, one) {
        (Why::Off, true) => format!("{who} está apagado"),
        (Why::Off, false) => format!("{who} están apagados"),
        (Why::Missing, true) => format!("Falta {who}"),
        (Why::Missing, false) => format!("Faltan {who}"),
        _ => trouble.title.clone(),
    };
    let text = match (fix.why, one) {
        (Why::Off | Why::Missing, _) => ask,
        (Why::ForPlayers, true) => format!("Seguramente es por {who}, que solo sirve en el PC de quien juega."),
        (Why::ForPlayers, false) => format!("Seguramente es por {who}, que solo sirven en el PC de quien juega."),
        (Why::Failed, _) if fix.files.is_empty() => {
            format!("Parece que es por {who}. {by} no {works} sin {without}: prueba con otra versión en Mods.")
        }
        (Why::Failed, _) if by.is_empty() => format!("Parece que es por {who}."),
        (Why::Failed, _) => format!("Parece que es por {who}. {by} no {works} sin {without}."),
    };
    (title, text)
}

/// «Ana, Luis y 3 más».
pub fn names<S: AsRef<str>>(all: &[S], most: usize) -> String {
    let shown: Vec<&str> = all.iter().take(most).map(AsRef::as_ref).collect();
    let extra = all.len() - shown.len();
    let (last, rest) = match (extra, shown.split_last()) {
        (_, None) => return String::new(),
        (0, Some((last, rest))) => (last.to_string(), rest.to_vec()),
        (n, _) => (format!("{n} más"), shown.clone()),
    };
    if rest.is_empty() {
        return last;
    }
    let sound = last.to_lowercase();
    let and = if (sound.starts_with('i') || sound.starts_with("hi")) && !sound.starts_with("hie") { "e" } else { "y" };
    format!("{} {and} {last}", rest.join(", "))
}

/// El nombre con el que el dueño conoce a quien juega.
pub fn who(player: &Player) -> &str {
    match &player.who {
        Who::Friend(friend) => friend,
        _ => &player.name,
    }
}

fn playing<S: AsRef<str>>(players: &[S]) -> String {
    match players.len() {
        0 => "Encendido, sin nadie jugando".into(),
        1 => format!("{} está jugando", players[0].as_ref()),
        _ => format!("{} están jugando", names(players, 3)),
    }
}

/// Los nombres largos usan letra más pequeña: `algo` si la ventana es estrecha
/// y `mucho` siempre.
pub fn length(name: &str) -> Option<&'static str> {
    match name.chars().count() {
        0..=18 => None,
        19..=24 => Some("algo"),
        _ => Some("mucho"),
    }
}

/// El resumen de la portada: «2 encendidos, 3 jugando».
pub fn overview(on: usize, players: usize) -> String {
    let servers = match on {
        0 => return "Todo apagado".into(),
        1 => "Uno encendido".into(),
        n => format!("{n} encendidos"),
    };
    if players == 0 { format!("{servers}, sin nadie jugando") } else { format!("{servers}, {players} jugando") }
}

fn how_many(players: usize) -> String {
    if players == 0 { "Nadie jugando".into() } else { format!("{players} jugando") }
}

/// Un nombre que quepa: sin la coletilla o, si no tiene, hasta la última palabra
/// entera.
pub fn shorten(name: &str, most: usize) -> String {
    let name = name.trim();
    if name.chars().count() <= most {
        return name.into();
    }
    let fits = |text: &&str| !text.is_empty() && text.chars().count() <= most;
    let head = [" - ", " – ", ": ", " ("].iter().filter_map(|mark| name.split_once(mark)).map(|(head, _)| head.trim());
    if let Some(head) = head.filter(fits).max_by_key(|h| h.len()) {
        return head.into();
    }
    let cut: String = name.chars().take(most).collect();
    let whole =
        if name.chars().nth(most) == Some(' ') { cut.as_str() } else { cut.rsplit_once(' ').map_or(cut.as_str(), |(h, _)| h) };
    whole.trim_end_matches([' ', ',', '-', ':']).into()
}

/// El final de una ruta larga, que es lo que la distingue.
pub fn tail(path: &str, most: usize) -> String {
    let long = path.chars().count();
    if long <= most {
        return path.into();
    }
    let end: String = path.chars().skip(long - most).collect();
    let folder = end.find(['/', '\\']).unwrap_or(0);
    format!("…{}", &end[folder..])
}

/// Un modpack con su versión, que a veces ya lleva el nombre dentro.
pub fn pack(title: &str, version: &str) -> String {
    let version = version.trim_end_matches(".zip");
    if version.is_empty() {
        return title.into();
    }
    if version.to_lowercase().contains(&title.to_lowercase()) { version.into() } else { format!("{title} {version}") }
}

/// Qué servidor es: «Forge 1.20.1».
pub fn flavour(record: &Record) -> String {
    let engine = crate::engine();
    let name = engine.game(&record.game).and_then(|g| g.kind(&record.kind)).map(|k| k.name.clone()).unwrap_or_default();
    format!("{name} {}", record.version)
}

/// El estado en la página del servidor.
pub fn server(view: &ServerView) -> (Tone, String) {
    match &view.phase {
        Phase::Installing => (Tone::Busy, "Instalando".into()),
        Phase::NotInstalled(_) => (Tone::Bad, "Sin instalar".into()),
        Phase::Off => (Tone::Off, "Apagado".into()),
        Phase::Starting(step) => (Tone::Busy, format!("Encendiendo: {}", lower(step))),
        Phase::On => (Tone::On, playing(&view.players.iter().map(who).collect::<Vec<_>>())),
        Phase::Stopping => (Tone::Busy, "Guardando el mundo y apagando".into()),
        Phase::Crashed(_) => (Tone::Bad, "Se cerró".into()),
        Phase::Orphan => (Tone::Busy, "Quedó encendido de la última vez".into()),
    }
}

/// El mismo estado, para la lista de la izquierda.
pub fn server_short(view: &ServerView) -> (Tone, String) {
    match &view.phase {
        Phase::Starting(_) => (Tone::Busy, "Encendiendo".into()),
        Phase::On => (Tone::On, how_many(view.players.len())),
        Phase::Stopping => (Tone::Busy, "Apagando".into()),
        Phase::Orphan => (Tone::Busy, "Quedó encendido".into()),
        _ => server(view),
    }
}

pub fn guest(view: &GuestView, short: bool) -> (Tone, String) {
    let tell = |tone, text: &str| (tone, text.to_string());
    match (&view.phase, &view.news) {
        (GuestPhase::Connecting, _) => tell(Tone::Busy, if short { "Conectando" } else { "Buscando el PC de tu amigo" }),
        (GuestPhase::Reconnecting, _) => {
            tell(Tone::Busy, if short { "Reconectando" } else { "Se cortó la conexión. Volviendo a conectar" })
        }
        (GuestPhase::Away(_), _) => tell(Tone::Off, if short { "Sin conexión" } else { "Tu amigo no está conectado" }),
        (GuestPhase::Ended(_), _) => tell(Tone::Bad, "Sin acceso"),
        (GuestPhase::Online, None) => tell(Tone::On, "Conectado"),
        (GuestPhase::Online, Some(news)) => match news.state {
            HostState::On if short => (Tone::On, how_many(news.players.len())),
            HostState::On => (Tone::On, playing(&news.players)),
            HostState::Off => tell(Tone::Off, "Apagado"),
            HostState::Starting => tell(Tone::Busy, "Encendiendo"),
            HostState::Stopping => tell(Tone::Busy, "Apagando"),
        },
    }
}

pub fn event(what: &What) -> String {
    match what {
        What::Created => "Servidor creado".into(),
        What::Imported => "Servidor importado".into(),
        What::CopiedFrom(other) => format!("Copiado de {other}"),
        What::On => "Encendido".into(),
        What::OnBy(friend) => format!("Lo encendió {friend}"),
        What::Off => "Apagado".into(),
        What::Forced => "No terminaba de apagarse y hubo que cerrarlo".into(),
        What::Crashed(why) => format!("Se cerró: {}", lower(why)),
        What::Joined { player, friend: Some(friend) } if friend != player => format!("Entró {player} ({friend})"),
        What::Joined { player, .. } => format!("Entró {player}"),
        What::Left { player } => format!("Salió {player}"),
        What::Refused { player, friend } => format!("La lista blanca no dejó entrar a {}", friend.as_ref().unwrap_or(player)),
        What::Backup => "Copia guardada".into(),
        What::BackupWithout(files) if files.len() == 1 => "Copia guardada, sin un archivo que no se dejó leer".into(),
        What::BackupWithout(files) => format!("Copia guardada, sin {} archivos que no se dejaron leer", files.len()),
        What::BackupFailed(_) => "No se pudo hacer la copia".into(),
        What::Restored => "Copia restaurada".into(),
        What::Posed { player, friend } => {
            format!("{} quiso entrar con el nombre de {player}", friend.as_deref().unwrap_or("Alguien"))
        }
        What::Kicked(player) => format!("Echaste a {player}"),
        What::Banned(player) => format!("Vetaste a {player}"),
        What::Pardoned(player) => format!("{player} puede volver a entrar"),
        What::GaveBack(player) => format!("{player} tiene otra vez sus cosas"),
        What::Updated(version) => format!("Actualizado a la {version}"),
        What::PackChanged { title, version } if version.is_empty() => format!("Otra versión de {title}"),
        What::PackChanged { title, version } => format!("Modpack cambiado: {}", pack(title, version)),
    }
}

/// Para seguir una frase: «Falta memoria» → «falta memoria».
pub fn lower(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|c| c.to_lowercase().chain(letters).collect()).unwrap_or_default()
}

/// «hoy», «ayer», «12 dic» o «12 dic 2025».
pub fn day(at: NaiveDateTime, now: NaiveDateTime) -> String {
    const MONTHS: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];
    let month = MONTHS[at.month0() as usize];
    match (now.date() - at.date()).num_days() {
        0 => "hoy".into(),
        1 => "ayer".into(),
        _ if at.year() == now.year() => format!("{} {month}", at.day()),
        _ => format!("{} {month} {}", at.day(), at.year()),
    }
}

/// Un día, contado desde hoy.
pub fn date(at: NaiveDateTime) -> String {
    day(at, chrono::Local::now().naive_local())
}

/// Un día, para seguir una frase: «hoy», «ayer» o «el 12 dic».
pub fn on_day(at: NaiveDateTime) -> String {
    match date(at) {
        near if near == "hoy" || near == "ayer" => near,
        far => format!("el {far}"),
    }
}

/// Lo mismo con la hora.
pub fn when(at: NaiveDateTime, now: NaiveDateTime) -> String {
    format!("{}, {}", day(at, now), at.format("%H:%M"))
}

/// Lo mismo, para empezar una línea: «Hoy, 18:20».
pub fn moment(at: NaiveDateTime, now: NaiveDateTime) -> String {
    let text = when(at, now);
    let mut letters = text.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// De dónde y de cuándo es un mundo: «Versión 1.20.1, jugado ayer», o «En
/// Cursed Walking. Versión 1.20.1, jugado ayer».
pub fn world(world: &World) -> String {
    let place = if world.place.is_empty() { String::new() } else { format!("En {}. ", world.place) };
    let made = world.version.as_ref().map_or("Versión desconocida".into(), |v| format!("Versión {v}"));
    let played = chrono::DateTime::from_timestamp_millis(world.last_played).filter(|_| world.last_played > 0);
    let played = played.map(|at| format!(", jugado {}", date(at.with_timezone(&chrono::Local).naive_local())));
    format!("{place}{made}{}", played.unwrap_or_default())
}

/// Cómo se llama un archivo, sin decir dónde está.
pub fn file(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Algo que está por pasar: «hoy a las 18:00», «el viernes a las 18:00».
pub fn coming(at: NaiveDateTime, now: NaiveDateTime) -> String {
    const DAYS: [&str; 7] = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"];
    let day = match (at.date() - now.date()).num_days() {
        0 => "hoy".into(),
        1 => "mañana".into(),
        _ => format!("el {}", DAYS[at.weekday().num_days_from_monday() as usize]),
    };
    format!("{day} a las {}", at.format("%H:%M"))
}

pub fn lasting(since: NaiveDateTime, now: NaiveDateTime) -> String {
    let minutes = (now - since).num_minutes().max(0);
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, 0) => "menos de un minuto".into(),
        (0, 0, m) => format!("{m} min"),
        (0, h, 0) => format!("{h} h"),
        (0, h, m) => format!("{h} h {m} min"),
        (1, h, _) => format!("1 día y {h} h"),
        (d, h, _) => format!("{d} días y {h} h"),
    }
}

/// Cuánto ha jugado alguien. Pasadas unas horas, los minutos ya no dicen nada.
pub fn played(time: Duration) -> String {
    let minutes = time.as_secs() / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => String::new(),
        (0, m) => format!("{m} min en total"),
        (h @ 1..10, m @ 1..) => format!("{h} h {m} min en total"),
        (h, _) => format!("{h} h en total"),
    }
}

/// Cuándo se vio a alguien por última vez: «hoy a las 18:20», «el 12 dic».
pub fn seen(at: NaiveDateTime, now: NaiveDateTime) -> String {
    match day(at, now) {
        near if near == "hoy" || near == "ayer" => format!("{near} a las {}", at.format("%H:%M")),
        far => format!("el {far}"),
    }
}

/// Lo que llevaba alguien, para reconocerlo de un vistazo: «Nivel 31, con Diamond
/// Sword, Torch y 3 más».
pub fn things(things: &Things) -> String {
    const SHOWN: usize = 3;
    let names: Vec<&str> = things.items.iter().take(SHOWN).map(|(name, _)| name.as_str()).collect();
    let carried = match (names.join(", "), things.items.len().saturating_sub(SHOWN)) {
        (none, _) if none.is_empty() => "sin nada encima".into(),
        (some, 0) => format!("con {some}"),
        (some, extra) => format!("con {some} y {extra} más"),
    };
    format!("Nivel {}, {carried}", things.level)
}

/// Un número con coma y un decimal como mucho.
fn decimal(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").unwrap_or(&text).replace('.', ",")
}

pub fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    if mb < 1.0 {
        "menos de 1 MB".into()
    } else if mb < 1000.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{} GB", decimal(mb / 1024.0))
    }
}

/// Memoria, que en el motor va en megas.
pub fn memory(mb: u32) -> String {
    format!("{} GB", decimal(f64::from(mb) / 1024.0))
}

pub fn downloads(n: u64) -> String {
    match n {
        1 => "1 descarga".into(),
        0..1000 => format!("{n} descargas"),
        1000..1_000_000 => format!("{} mil descargas", n / 1000),
        _ => {
            let millions = decimal(n as f64 / 1e6);
            format!("{millions} {} de descargas", if millions == "1" { "millón" } else { "millones" })
        }
    }
}

/// «35 ms, directo».
pub fn link(link: &engine::Link) -> String {
    let way = if link.direct { "directo" } else { "con intermediario" };
    format!("{} ms, {way}", link.rtt.as_millis())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use engine::Fix;

    fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    #[test]
    fn listas_de_nombres() {
        assert_eq!(names::<&str>(&[], 3), "");
        assert_eq!(names(&["Ana"], 3), "Ana");
        assert_eq!(names(&["Ana", "Luis"], 3), "Ana y Luis");
        assert_eq!(names(&["Ana", "Inés"], 3), "Ana e Inés");
        assert_eq!(names(&["Ana", "Hierro"], 3), "Ana y Hierro");
        assert_eq!(names(&["Ana", "Luis", "Marta", "Nico", "Eva"], 3), "Ana, Luis, Marta y 2 más");
    }

    #[test]
    fn dice_que_mod_no_lo_deja_encender() {
        let told = |why, names: &[&str], needed: &[&str], files: usize| {
            let own = |all: &[&str]| all.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            let fix = Fix { why, names: own(names), needed: own(needed), files: vec![String::new(); files] };
            broken(&Trouble { fix: Some(fix), ..Trouble::new("Se cerró solo", "un error") })
        };
        assert_eq!(broken(&Trouble::new("Se cerró solo", "un error")), ("Se cerró solo".into(), "un error".into()));
        assert_eq!(
            told(Why::Off, &["JEI"], &["KubeJS", "Create"], 1),
            ("JEI está apagado".into(), "Lo piden KubeJS y Create.".into())
        );
        assert_eq!(told(Why::Missing, &["a", "b"], &["Create"], 0), ("Faltan a y b".into(), "Los pide Create.".into()));
        let (title, text) = told(Why::ForPlayers, &["Oculus"], &[], 1);
        assert_eq!(
            (title.as_str(), text.as_str()),
            ("Se cerró solo", "Seguramente es por Oculus, que solo sirve en el PC de quien juega.")
        );
        assert_eq!(told(Why::Failed, &["Create"], &["Trenes"], 2).1, "Parece que es por Create. Trenes no funciona sin él.");
        assert_eq!(
            told(Why::Failed, &["Create"], &["Trenes", "Barcos"], 0).1,
            "Parece que es por Create. Trenes y Barcos no funcionan sin él: prueba con otra versión en Mods."
        );
    }

    #[test]
    fn lo_que_juega_y_lo_que_lleva() {
        let time = |minutes: u64| played(Duration::from_secs(minutes * 60 + 59));
        assert_eq!(
            [0, 35, 120, 200, 1625].map(time),
            ["", "35 min en total", "2 h en total", "3 h 20 min en total", "27 h en total"]
        );
        let bag =
            |names: &[&str]| super::things(&Things { items: names.iter().map(|n| (n.to_string(), 1)).collect(), level: 31 });
        assert_eq!(bag(&[]), "Nivel 31, sin nada encima");
        assert_eq!(bag(&["Torch", "Dirt"]), "Nivel 31, con Torch, Dirt");
        assert_eq!(bag(&["Torch", "Dirt", "Bread", "Elytra", "Map"]), "Nivel 31, con Torch, Dirt, Bread y 2 más");
    }

    #[test]
    fn nombres_que_no_caben() {
        assert_eq!(shorten(" La isla ", 32), "La isla");
        assert_eq!(shorten("Cursed Walking - A Modern Zombie Apocalypse", 32), "Cursed Walking");
        assert_eq!(shorten("El servidor de los viernes por la noche", 32), "El servidor de los viernes por");
        assert_eq!(shorten("Unapalabrademasiadolargaparacaberentera", 32).chars().count(), 32);
        assert_eq!(tail(r"D:\juegos\aldea", 20), r"D:\juegos\aldea");
        assert_eq!(tail(r"C:\Users\Ana\Documentos\servidores\aldea", 20), r"…\servidores\aldea");
        assert_eq!(tail("unacarpetaconunnombrelarguísimo", 10), "…larguísimo");
    }

    #[test]
    fn fechas() {
        let now = at(21, 21, 46);
        assert_eq!(when(at(21, 9, 5), now), "hoy, 09:05");
        assert_eq!(when(at(20, 23, 59), now), "ayer, 23:59");
        assert_eq!(when(at(12, 8, 0), now), "12 dic, 08:00");
        assert_eq!(day(at(12, 8, 0).with_year(2025).unwrap(), now), "12 dic 2025");
        assert_eq!(coming(at(21, 22, 0), now), "hoy a las 22:00");
        assert_eq!(coming(at(22, 0, 0), now), "mañana a las 00:00");
        assert_eq!(coming(at(25, 19, 0), now), "el viernes a las 19:00");
        assert_eq!((moment(at(20, 23, 59), now), moment(at(12, 8, 0), now)), ("Ayer, 23:59".into(), "12 dic, 08:00".into()));
        assert_eq!((seen(at(20, 23, 59), now), seen(at(12, 8, 0), now)), ("ayer a las 23:59".into(), "el 12 dic".into()));
        assert_eq!(lasting(at(21, 21, 46), now), "menos de un minuto");
        assert_eq!(lasting(at(21, 19, 31), now), "2 h 15 min");
        assert_eq!(lasting(at(19, 19, 46), now), "2 días y 2 h");
    }

    #[test]
    fn cantidades() {
        assert_eq!(size(55_327_850), "53 MB");
        assert_eq!(size(1_300_000_000), "1,2 GB");
        assert_eq!(size(300), "menos de 1 MB");
        assert_eq!(memory(1536), "1,5 GB");
        assert_eq!(memory(4096), "4 GB");
        assert_eq!(downloads(950), "950 descargas");
        assert_eq!(downloads(12_300), "12 mil descargas");
        assert_eq!(downloads(1_000_000), "1 millón de descargas");
        assert_eq!(downloads(4_200_000), "4,2 millones de descargas");
    }
}
