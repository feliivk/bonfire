//! How each thing is worded: states, dates, sizes and lists of names.

use chrono::{Datelike, NaiveDateTime};
use engine::profile::Addons as Rules;
use engine::worlds::World;
use engine::{GuestPhase, GuestView, HostState, Phase, Player, Record, ServerView, Things, Trouble, What, Who, Why};
use i18n::{Language, mark, t, tr};
use std::path::Path;
use std::time::Duration;

/// The color of the dot that goes with a state.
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

/// Why it is not on: a title and an explanation. What is guessed is said as such.
pub fn broken(trouble: &Trouble) -> (String, String) {
    let Some(fix) = &trouble.fix else { return (trouble.title.clone(), trouble.help.clone()) };
    let (who, by) = (names(&fix.names, 3), names(&fix.needed, 3));
    let (one, alone) = (fix.names.len() == 1, fix.needed.len() == 1);
    let title = match (fix.why, one) {
        (Why::Off, true) => t!("{who} is off"),
        (Why::Off, false) => t!("{who} are off"),
        (Why::Missing, true) => t!("{who} is missing"),
        (Why::Missing, false) => t!("{who} are missing"),
        _ => trouble.title.clone(),
    };
    let text = match (fix.why, one) {
        (Why::Off | Why::Missing, _) => match (one, alone) {
            (true, true) => t!("{by} needs it."),
            (true, false) => t!("{by} need it."),
            (false, true) => t!("{by} needs them."),
            (false, false) => t!("{by} need them."),
        },
        (Why::ForPlayers, true) => t!("It's most likely because of {who}, which only works on the PC of whoever plays."),
        (Why::ForPlayers, false) => t!("It's most likely because of {who}, which only work on the PC of whoever plays."),
        (Why::Failed, _) => {
            let guess = t!("It seems to be because of {who}.");
            let tied = match (one, alone) {
                _ if by.is_empty() => String::new(),
                (true, true) => t!("{by} doesn't work without it."),
                (true, false) => t!("{by} don't work without it."),
                (false, true) => t!("{by} doesn't work without them."),
                (false, false) => t!("{by} don't work without them."),
            };
            phrases(&[&guess, &tied, if fix.files.is_empty() { t!("Try another version in Mods.") } else { "" }])
        }
    };
    (title, text)
}

/// What goes in a sentence instead of something that is not text, such as a link. Each
/// language puts it where it belongs, and the sentence is then split there.
pub const HOLE: char = '\u{fffc}';

/// Several sentences in a row. The ones that do not apply come in empty.
pub fn phrases(all: &[&str]) -> String {
    all.iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ")
}

/// "1.21.5 (testing)".
pub fn testing(name: &str) -> String {
    t!("{name} (testing)")
}

/// "Ana, Luis and 3 more".
pub fn names<S: AsRef<str>>(all: &[S], most: usize) -> String {
    let shown: Vec<&str> = all.iter().take(most).map(AsRef::as_ref).collect();
    let extra = all.len() - shown.len();
    let (last, rest) = match (extra, shown.split_last()) {
        (_, None) => return String::new(),
        (0, Some((last, rest))) => (last.to_string(), rest.to_vec()),
        (n, _) => (t!("{n} more"), shown.clone()),
    };
    if rest.is_empty() {
        return last;
    }
    let rest = rest.join(", ");
    if softens(&last, Language::current()) { format!("{rest} e {last}") } else { t!("{rest} and {last}") }
}

/// In Spanish, "y" becomes "e" before that same sound: "Ana e Inés", but "Ana y Hierro".
fn softens(next: &str, language: Language) -> bool {
    let sound = next.to_lowercase();
    matches!(language, Language::LatinSpanish | Language::Spanish)
        && (sound.starts_with('i') || sound.starts_with("hi"))
        && !sound.starts_with("hie")
}

/// "1 mod", "3 plugins".
pub fn addons(n: usize, rules: &Rules) -> String {
    match (n, rules.mods()) {
        (1, true) => t!("1 mod").into(),
        (n, true) => t!("{n} mods"),
        (1, false) => t!("1 plugin").into(),
        (n, false) => t!("{n} plugins"),
    }
}

/// The name the owner knows a player by.
pub fn who(player: &Player) -> &str {
    match &player.who {
        Who::Friend(friend) => friend,
        _ => &player.name,
    }
}

fn playing<S: AsRef<str>>(players: &[S]) -> String {
    match players.len() {
        0 => t!("On, nobody playing").into(),
        1 => t!("{name} is playing", name = players[0].as_ref()),
        _ => t!("{names} are playing", names = names(players, 3)),
    }
}

/// Long names use smaller type: `some` if the window is narrow and `very` always.
pub fn length(name: &str) -> Option<&'static str> {
    match name.chars().count() {
        0..=18 => None,
        19..=24 => Some("some"),
        _ => Some("very"),
    }
}

/// The home page summary: "2 on, 3 playing".
pub fn overview(on: usize, players: usize) -> String {
    let servers = match on {
        0 => return t!("Everything is off").into(),
        1 => t!("One on").into(),
        n => t!("{n} on"),
    };
    if players == 0 { t!("{servers}, nobody playing") } else { t!("{servers}, {players} playing") }
}

fn how_many(players: usize) -> String {
    if players == 0 { t!("Nobody playing").into() } else { t!("{players} playing") }
}

/// A name that fits: without the tail or, if it has none, up to the last whole word.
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

/// The end of a long path, which is what sets it apart.
pub fn tail(path: &str, most: usize) -> String {
    let long = path.chars().count();
    if long <= most {
        return path.into();
    }
    let end: String = path.chars().skip(long - most).collect();
    let folder = end.find(['/', '\\']).unwrap_or(0);
    format!("…{}", &end[folder..])
}

/// A modpack with its version, which sometimes already has the name in it.
pub fn pack(title: &str, version: &str) -> String {
    let version = version.trim_end_matches(".zip");
    if version.is_empty() {
        return title.into();
    }
    if version.to_lowercase().contains(&title.to_lowercase()) { version.into() } else { format!("{title} {version}") }
}

/// Which server it is: "Forge 1.20.1".
pub fn flavour(record: &Record) -> String {
    let engine = crate::engine();
    let name = engine.game(&record.game).and_then(|g| g.kind(&record.kind)).map(|k| k.name.clone()).unwrap_or_default();
    format!("{name} {}", record.version)
}

/// The state on the server page.
pub fn server(view: &ServerView) -> (Tone, String) {
    match &view.phase {
        Phase::Installing => (Tone::Busy, t!("Installing").into()),
        Phase::NotInstalled(_) => (Tone::Bad, t!("Not installed").into()),
        Phase::Off => (Tone::Off, t!("Off").into()),
        Phase::Starting(step) => (Tone::Busy, t!("Turning on: {what}", what = lower(step))),
        Phase::On => (Tone::On, playing(&view.players.iter().map(who).collect::<Vec<_>>())),
        Phase::Stopping => (Tone::Busy, t!("Saving the world and turning off").into()),
        Phase::Crashed(_) => (Tone::Bad, t!("Crashed").into()),
        Phase::Orphan => (Tone::Busy, t!("It was left on last time").into()),
    }
}

/// The same state, for the list on the left.
pub fn server_short(view: &ServerView) -> (Tone, String) {
    match &view.phase {
        Phase::Starting(_) => (Tone::Busy, t!("Turning on").into()),
        Phase::On => (Tone::On, how_many(view.players.len())),
        Phase::Stopping => (Tone::Busy, t!("Turning off").into()),
        Phase::Orphan => (Tone::Busy, t!("Left on").into()),
        _ => server(view),
    }
}

pub fn guest(view: &GuestView, short: bool) -> (Tone, String) {
    let tell = |tone, text: &str| (tone, text.to_string());
    match (&view.phase, &view.news) {
        (GuestPhase::Connecting, _) => {
            tell(Tone::Busy, if short { t!("Connecting") } else { t!("Looking for your friend's PC") })
        }
        (GuestPhase::Reconnecting, _) => {
            tell(Tone::Busy, if short { t!("Reconnecting") } else { t!("The connection was cut off. Connecting again") })
        }
        // With a reason it is not that they are missing: the page says what happens.
        (GuestPhase::Away(why), _) => {
            tell(Tone::Off, if short || why.is_some() { t!("Offline") } else { t!("Your friend is offline") })
        }
        (GuestPhase::Ended(_), _) => tell(Tone::Bad, t!("No access")),
        (GuestPhase::Online, None) => tell(Tone::On, t!("Connected")),
        (GuestPhase::Online, Some(news)) => match news.state {
            HostState::On if short => (Tone::On, how_many(news.players.len())),
            HostState::On => (Tone::On, playing(&news.players)),
            HostState::Off => tell(Tone::Off, t!("Off")),
            HostState::Starting => tell(Tone::Busy, t!("Turning on")),
            HostState::Stopping => tell(Tone::Busy, t!("Turning off")),
        },
    }
}

pub fn event(what: &What) -> String {
    match what {
        What::Created => t!("Server created").into(),
        What::Imported => t!("Server imported").into(),
        What::CopiedFrom(other) => t!("Copied from {other}"),
        What::On => t!("On").into(),
        What::OnBy(friend) => t!("Turned on by {friend}"),
        What::Off => t!("Off").into(),
        What::Forced => t!("It didn't finish turning off and had to be closed").into(),
        What::Crashed(why) => t!("It crashed: {what}", what = lower(why)),
        What::Joined { player, friend: Some(friend) } if friend != player => t!("{player} joined ({friend})"),
        What::Joined { player, .. } => t!("{player} joined"),
        What::Left { player } => t!("{player} left"),
        What::Refused { player, friend } => {
            t!("The allowlist kept {friend} out", friend = friend.as_ref().unwrap_or(player))
        }
        What::Backup => t!("Backup saved").into(),
        What::BackupWithout(files) if files.len() == 1 => t!("Backup saved, without a file that couldn't be read").into(),
        What::BackupWithout(files) => t!("Backup saved, without {n} files that couldn't be read", n = files.len()),
        What::BackupFailed(_) => t!("Couldn't make the backup").into(),
        What::Restored => t!("Backup restored").into(),
        What::Posed { player, friend } => {
            t!("{friend} tried to join with the name of {player}", friend = friend.as_deref().unwrap_or(t!("Someone")))
        }
        What::Kicked(player) => t!("You kicked {player}"),
        What::Banned(player) => t!("You banned {player}"),
        What::Pardoned(player) => t!("{player} can join again"),
        What::GaveBack(player) => t!("{player} has their things again"),
        What::Updated(version) => t!("Updated to {version}"),
        What::PackChanged { title, version } if version.is_empty() => t!("Another version of {title}"),
        What::PackChanged { title, version } => t!("Modpack changed: {pack}", pack = pack(title, version)),
    }
}

/// For continuing a sentence: "Not enough memory" → "not enough memory".
pub fn lower(text: &str) -> String {
    // In German a noun keeps its capital wherever it is.
    if Language::current() == Language::German {
        return text.into();
    }
    let mut letters = text.chars();
    letters.next().map(|c| c.to_lowercase().chain(letters).collect()).unwrap_or_default()
}

/// How long something can still be done, to go inside a sentence: "until today", "until Dec 12".
pub fn until(at: NaiveDateTime) -> String {
    let now = chrono::Local::now().naive_local();
    if ago(at, now) == 0 { t!("until today").into() } else { t!("until {day}", day = day(at, now)) }
}

/// Days gone by: 0 is today, 1 yesterday, and less than zero is still to come.
fn ago(at: NaiveDateTime, now: NaiveDateTime) -> i64 {
    (now.date() - at.date()).num_days()
}

/// "today", "yesterday", "Dec 12" or "Dec 12, 2025".
pub fn day(at: NaiveDateTime, now: NaiveDateTime) -> String {
    const MONTHS: [&str; 12] = [
        mark!("Jan"),
        mark!("Feb"),
        mark!("Mar"),
        mark!("Apr"),
        mark!("May"),
        mark!("Jun"),
        mark!("Jul"),
        mark!("Aug"),
        mark!("Sep"),
        mark!("Oct"),
        mark!("Nov"),
        mark!("Dec"),
    ];
    let month = tr(MONTHS[at.month0() as usize]);
    match ago(at, now) {
        0 => t!("today").into(),
        1 => t!("yesterday").into(),
        _ if at.year() == now.year() => t!("{month} {day}", day = at.day()),
        _ => t!("{month} {day}, {year}", day = at.day(), year = at.year()),
    }
}

/// A day, counted from today.
pub fn date(at: NaiveDateTime) -> String {
    day(at, chrono::Local::now().naive_local())
}

/// A day, for continuing a sentence: "today", "yesterday" or "on Dec 12".
pub fn on_day(at: NaiveDateTime) -> String {
    let now = chrono::Local::now().naive_local();
    let day = day(at, now);
    if matches!(ago(at, now), 0 | 1) { day } else { t!("on {day}") }
}

/// The time of day, as each language tells it: "6:20 PM" or "18:20".
pub fn clock(at: NaiveDateTime) -> String {
    let form = if Language::current() == Language::English { "%-I:%M %p" } else { "%H:%M" };
    at.format(form).to_string()
}

/// The same with the time.
pub fn when(at: NaiveDateTime, now: NaiveDateTime) -> String {
    format!("{}, {}", day(at, now), clock(at))
}

/// The same, for starting a line: "Today, 18:20".
pub fn moment(at: NaiveDateTime, now: NaiveDateTime) -> String {
    let text = when(at, now);
    let mut letters = text.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// Where and when a world is from: "Version 1.20.1, played yesterday", or "In Cursed Walking.
/// Version 1.20.1, played yesterday".
pub fn world(world: &World) -> String {
    let made = world.version.as_ref().map_or(t!("Unknown version").into(), |version| t!("Version {version}"));
    let played = chrono::DateTime::from_timestamp_millis(world.last_played).filter(|_| world.last_played > 0);
    let about = match played.map(|at| date(at.with_timezone(&chrono::Local).naive_local())) {
        Some(day) => t!("{made}, played {day}"),
        None => made,
    };
    if world.place.is_empty() { about } else { phrases(&[&t!("In {place}.", place = world.place), &about]) }
}

/// What a file is called, without saying where it is.
pub fn file(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// The days of the week, from Monday on.
pub const DAYS: [&str; 7] = [
    mark!("Monday"),
    mark!("Tuesday"),
    mark!("Wednesday"),
    mark!("Thursday"),
    mark!("Friday"),
    mark!("Saturday"),
    mark!("Sunday"),
];

/// Something about to happen: "today at 18:00", "on Friday at 18:00".
pub fn coming(at: NaiveDateTime, now: NaiveDateTime) -> String {
    let time = clock(at);
    match ago(at, now) {
        0 => t!("today at {time}"),
        -1 => t!("tomorrow at {time}"),
        _ => t!("on {weekday} at {time}", weekday = tr(DAYS[at.weekday().num_days_from_monday() as usize])),
    }
}

pub fn lasting(since: NaiveDateTime, now: NaiveDateTime) -> String {
    let minutes = (now - since).num_minutes().max(0);
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, 0) => t!("less than a minute").into(),
        (0, 0, m) => t!("{m} min"),
        (0, h, 0) => t!("{h} h"),
        (0, h, m) => t!("{h} h {m} min"),
        (1, h, _) => t!("1 day and {h} h"),
        (d, h, _) => t!("{d} days and {h} h"),
    }
}

/// How long someone has played. Past a few hours, the minutes no longer say anything.
pub fn played(time: Duration) -> String {
    let minutes = time.as_secs() / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => String::new(),
        (0, m) => t!("{m} min in total"),
        (h @ 1..10, m @ 1..) => t!("{h} h {m} min in total"),
        (h, _) => t!("{h} h in total"),
    }
}

/// When someone was last seen: "today at 18:20", "on Dec 12".
pub fn seen(at: NaiveDateTime, now: NaiveDateTime) -> String {
    match ago(at, now) {
        0 => t!("today at {time}", time = clock(at)),
        1 => t!("yesterday at {time}", time = clock(at)),
        _ => t!("on {day}", day = day(at, now)),
    }
}

/// What someone was carrying, to recognize it at a glance: "Level 31, with Diamond Sword, Torch and
/// 3 more".
pub fn things(things: &Things) -> String {
    const SHOWN: usize = 3;
    let level = things.level;
    let names: Vec<&str> = things.items.iter().take(SHOWN).map(|(name, _)| name.as_str()).collect();
    match (names.join(", "), things.items.len().saturating_sub(SHOWN)) {
        (none, _) if none.is_empty() => t!("Level {level}, carrying nothing"),
        (some, 0) => t!("Level {level}, with {some}"),
        (some, n) => t!("Level {level}, with {some} and {n} more"),
    }
}

/// A decimal number with at most one decimal place.
fn decimal(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").unwrap_or(&text).replace('.', Language::current().decimal())
}

pub fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    if mb < 1.0 {
        t!("less than 1 MB").into()
    } else if mb < 1000.0 {
        t!("{n} MB", n = format!("{mb:.0}"))
    } else {
        t!("{n} GB", n = decimal(mb / 1024.0))
    }
}

/// Memory, which the engine counts in megabytes.
pub fn memory(mb: u32) -> String {
    t!("{n} GB", n = decimal(f64::from(mb) / 1024.0))
}

pub fn downloads(n: u64) -> String {
    match n {
        1 => t!("1 download").into(),
        0..1000 => t!("{n} downloads"),
        1000..1_000_000 => t!("{n}K downloads", n = n / 1000),
        _ => match decimal(n as f64 / 1e6).as_str() {
            "1" => t!("1M downloads").into(),
            n => t!("{n}M downloads"),
        },
    }
}

/// "35 ms, direct".
pub fn link(link: &engine::Link) -> String {
    let ms = link.rtt.as_millis();
    if link.direct { t!("{ms} ms, direct") } else { t!("{ms} ms, through a relay") }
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
    fn lists_of_names() {
        assert_eq!(names::<&str>(&[], 3), "");
        assert_eq!(names(&["Ana"], 3), "Ana");
        assert_eq!(names(&["Ana", "Luis"], 3), "Ana and Luis");
        let soft = |next| softens(next, Language::LatinSpanish);
        assert_eq!((soft("Inés"), soft("Hierro"), soft("Luis")), (true, false, false));
        assert!(!softens("Inés", Language::Italian));
        assert_eq!(names(&["Ana", "Luis", "Marta", "Nico", "Eva"], 3), "Ana, Luis, Marta and 2 more");
    }

    #[test]
    fn says_which_mod_keeps_it_from_turning_on() {
        let told = |why, names: &[&str], needed: &[&str], files: usize| {
            let own = |all: &[&str]| all.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            let fix = Fix { why, names: own(names), needed: own(needed), files: vec![String::new(); files] };
            broken(&Trouble { fix: Some(fix), ..Trouble::new("It closed by itself", "an error") })
        };
        assert_eq!(broken(&Trouble::new("It closed by itself", "an error")), ("It closed by itself".into(), "an error".into()));
        assert_eq!(
            told(Why::Off, &["JEI"], &["KubeJS", "Create"], 1),
            ("JEI is off".into(), "KubeJS and Create need it.".into())
        );
        assert_eq!(told(Why::Missing, &["a", "b"], &["Create"], 0), ("a and b are missing".into(), "Create needs them.".into()));
        let (title, text) = told(Why::ForPlayers, &["Oculus"], &[], 1);
        assert_eq!(
            (title.as_str(), text.as_str()),
            ("It closed by itself", "It's most likely because of Oculus, which only works on the PC of whoever plays.")
        );
        assert_eq!(
            told(Why::Failed, &["Create"], &["Trains"], 2).1,
            "It seems to be because of Create. Trains doesn't work without it."
        );
        assert_eq!(
            told(Why::Failed, &["Create"], &["Trains", "Boats"], 0).1,
            "It seems to be because of Create. Trains and Boats don't work without it. Try another version in Mods."
        );
    }

    /// Whoever reads that their friend is offline asks them to open bonfire, which may be open.
    #[test]
    fn a_friend_is_only_offline_when_they_do_not_answer() {
        let told = |why: Option<&str>| {
            let view = GuestView {
                id: 1,
                name: "Island".into(),
                flame: Default::default(),
                land: Default::default(),
                game: String::new(),
                version: String::new(),
                phase: GuestPhase::Away(why.map(String::from)),
                news: None,
                link: None,
                address: None,
                sides: vec![],
                playing: false,
            };
            [false, true].map(|short| guest(&view, short).1)
        };
        assert_eq!(told(None), ["Your friend is offline", "Offline"]);
        assert_eq!(told(Some("Their disk is full.")), ["Offline", "Offline"]);
    }

    #[test]
    fn what_they_play_and_what_they_carry() {
        let time = |minutes: u64| played(Duration::from_secs(minutes * 60 + 59));
        assert_eq!(
            [0, 35, 120, 200, 1625].map(time),
            ["", "35 min in total", "2 h in total", "3 h 20 min in total", "27 h in total"]
        );
        let bag =
            |names: &[&str]| super::things(&Things { items: names.iter().map(|n| (n.to_string(), 1)).collect(), level: 31 });
        assert_eq!(bag(&[]), "Level 31, carrying nothing");
        assert_eq!(bag(&["Torch", "Dirt"]), "Level 31, with Torch, Dirt");
        assert_eq!(bag(&["Torch", "Dirt", "Bread", "Elytra", "Map"]), "Level 31, with Torch, Dirt, Bread and 2 more");
    }

    #[test]
    fn names_that_do_not_fit() {
        assert_eq!(shorten(" The island ", 32), "The island");
        assert_eq!(shorten("Cursed Walking - A Modern Zombie Apocalypse", 32), "Cursed Walking");
        assert_eq!(shorten("The server for our Friday night games", 32), "The server for our Friday night");
        assert_eq!(shorten("Onewordthatisfartoolongtofitinsidewhole", 32).chars().count(), 32);
        assert_eq!(tail(r"D:\games\village", 20), r"D:\games\village");
        assert_eq!(tail(r"C:\Users\Ana\Documents\servidores\village", 20), r"…\servidores\village");
        assert_eq!(tail("afolderwithaveryveryverylongnamé", 10), "…rylongnamé");
    }

    #[test]
    fn dates() {
        let now = at(21, 21, 46);
        assert_eq!(when(at(21, 9, 5), now), "today, 9:05 AM");
        assert_eq!(when(at(20, 23, 59), now), "yesterday, 11:59 PM");
        assert_eq!(when(at(12, 8, 0), now), "Dec 12, 8:00 AM");
        assert_eq!(day(at(12, 8, 0).with_year(2025).unwrap(), now), "Dec 12, 2025");
        assert_eq!(coming(at(21, 22, 0), now), "today at 10:00 PM");
        assert_eq!(coming(at(22, 0, 0), now), "tomorrow at 12:00 AM");
        assert_eq!(coming(at(25, 19, 0), now), "on Friday at 7:00 PM");
        assert_eq!(
            (moment(at(20, 23, 59), now), moment(at(12, 8, 0), now)),
            ("Yesterday, 11:59 PM".into(), "Dec 12, 8:00 AM".into())
        );
        assert_eq!((seen(at(20, 23, 59), now), seen(at(12, 8, 0), now)), ("yesterday at 11:59 PM".into(), "on Dec 12".into()));
        assert_eq!(lasting(at(21, 21, 46), now), "less than a minute");
        assert_eq!(lasting(at(21, 19, 31), now), "2 h 15 min");
        assert_eq!(lasting(at(19, 19, 46), now), "2 days and 2 h");
    }

    #[test]
    fn amounts() {
        assert_eq!(size(55_327_850), "53 MB");
        assert_eq!(size(1_300_000_000), "1.2 GB");
        assert_eq!(size(300), "less than 1 MB");
        assert_eq!(memory(1536), "1.5 GB");
        assert_eq!(memory(4096), "4 GB");
        assert_eq!(downloads(950), "950 downloads");
        assert_eq!(downloads(12_300), "12K downloads");
        assert_eq!(downloads(1_000_000), "1M downloads");
        assert_eq!(downloads(4_200_000), "4.2M downloads");
    }
}
