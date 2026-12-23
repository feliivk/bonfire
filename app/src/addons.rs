//! A server's mods and plugins: the list of those there are, the search for new ones and those
//! arriving in Downloads.

use crate::import::EVERY;
use crate::kit::KitButton;
use crate::renew::{Follow, Next, Undo, Versions};
use crate::server::leads;
use crate::shop::{About, Answer, Hits, Picked, SearchField, Sites, SortBy, use_finding};
use crate::ui::{Dialog, Icon, Notice, Pic, Retry, Segments, Wait, again, attempt, browse, check, go, icon, say, turn};
use crate::{engine, pick, pics, words};
use dioxus::prelude::*;
use engine::addons::Addon;
use engine::profile::Addons as Rules;
use engine::providers::{Project, Provider, Query, Sort, Upload, best};
use engine::{Arrival, Arrived, Phase, Results, ServerView, Whose};
use i18n::t;
use std::cmp::Reverse;
use std::path::PathBuf;
use tokio::time::sleep;

/// The title of the notice about what is missing and something else asks for.
fn lacking_title(n: usize, mods: bool) -> String {
    match (n, mods) {
        (1, true) => t!("A mod that another one needs is missing").into(),
        (1, false) => t!("A plugin that another one needs is missing").into(),
        (n, true) => t!("{n} mods that others need are missing"),
        (n, false) => t!("{n} plugins that others need are missing"),
    }
}

#[component]
pub fn Addons(view: ServerView) -> Element {
    let mut adding = use_signal(|| view.addons.is_empty());
    let mut wanted = use_signal(String::new);
    let record = &view.record;
    let rules = engine().game(&record.game).ok().and_then(|g| g.kind(&record.kind).ok()?.addons.clone());
    let Some(rules) = rules else { return rsx! {} };
    let have = if view.addons.is_empty() { t!("Installed").into() } else { t!("Installed ({n})", n = view.addons.len()) };
    rsx! {
        Segments {
            label: rules.title.clone(),
            options: vec![("installed".to_string(), have), ("more".to_string(), t!("Add").to_string())],
            value: if adding() { "more" } else { "installed" },
            onchange: move |id: String| adding.set(id == "more"),
        }
        Fresh { id: view.id.clone(), locked: view.phase.alive(), all: adding() }
        if adding() {
            Search { view: view.clone(), rules, text: wanted }
        } else {
            Installed {
                view: view.clone(),
                rules,
                onadd: move |name: String| {
                    wanted.set(name);
                    adding.set(true);
                },
            }
        }
    }
}

// ── Just arrived ────────────────────────────────────────────────

/// Some pages only allow downloads through the browser. What arrives from them in Downloads is
/// added with one click. Without `all`, only what updates another one.
#[component]
fn Fresh(id: String, locked: bool, all: bool) -> Element {
    let id = use_hook(|| Signal::new(id));
    let mut seen = use_signal(Vec::<Arrival>::new);
    let putting = use_signal(|| false);
    use_future(move || async move {
        loop {
            let now = engine().arrived_addons(&id.peek()).await.list;
            if *seen.peek() != now {
                seen.set(now);
            }
            sleep(EVERY).await;
        }
    });
    let put = move |files: Vec<PathBuf>| {
        let (id, done) = (id(), files.clone());
        let work = async move {
            for file in files {
                engine().add_addon_file(&id, &file).await?;
            }
            Ok(())
        };
        go(putting, work, move |()| seen.write().retain(|a| !done.contains(&a.path)));
    };
    let list: Vec<Arrival> = seen().into_iter().filter(|a| all || matches!(a.what, Arrived::Addon(_, Some(_)))).collect();
    let ready: Vec<PathBuf> =
        list.iter().filter(|a| !locked || matches!(a.what, Arrived::Addon(_, None))).map(|a| a.path.clone()).collect();
    if list.is_empty() {
        return rsx! {};
    }
    rsx! {
        section { class: "stack",
            div { class: "row row-apart",
                h3 { {t!("Just downloaded")} }
                if ready.len() > 1 {
                    button { class: "btn btn-s", aria_busy: putting(), onclick: move |_| put(ready.clone()),
                        if putting() { {t!("Adding")} Wait {} } else { {t!("Add all {n}", n = ready.len())} }
                    }
                }
            }
            ul { class: "list",
                for one in list {
                    if let Arrived::Addon(info, old) = one.what.clone() {
                        li { key: "{one.path.display()}",
                            div { class: "hit",
                                Pic { src: pics::arrived(&words::file(&one.path)) }
                                span { class: "hit-text",
                                    strong { {info.name.clone().unwrap_or(words::file(&one.path))} }
                                    span { class: "hit-about", "{info.summary}" }
                                    span { class: "hit-facts nums", {info.version.clone().unwrap_or(words::file(&one.path))} }
                                }
                                button {
                                    class: "btn btn-s",
                                    aria_busy: putting(),
                                    disabled: locked && old.is_some(),
                                    title: if locked && old.is_some() { t!("To change it, turn off the server first") },
                                    onclick: { let path = one.path.clone(); move |_| put(vec![path.clone()]) },
                                    if old.is_some() { {t!("Update")} } else { {t!("Add")} }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ── Those there are ─────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Order {
    Name,
    Date,
    Site,
}

/// Whose page an add-on has, if known.
fn site(addon: &Addon) -> &'static str {
    addon.record.as_ref().map_or(t!("Not recognized"), |r| r.provider.name())
}

fn sorted(mut list: Vec<Addon>, order: Order, text: &str) -> Vec<Addon> {
    let text = text.trim().to_lowercase();
    list.retain(|a| [a.title(), a.file.as_str(), a.author()].iter().any(|t| t.to_lowercase().contains(&text)));
    list.sort_by_cached_key(|a| a.title().to_lowercase());
    match order {
        Order::Name => {}
        Order::Date => list.sort_by_key(|a| Reverse(a.date())),
        Order::Site => list.sort_by_key(|a| (a.record.is_none(), site(a))),
    }
    list
}

#[component]
fn Installed(view: ServerView, rules: Rules, onadd: EventHandler<String>) -> Element {
    let id = use_hook(|| view.id.clone());
    let text = use_signal(String::new);
    let mut order = use_signal(|| Order::Name);
    let mut open = use_signal(|| None::<String>);
    let renewing = use_signal(|| false);
    let naming = use_signal(|| false);
    let mut renewed = use_signal(|| None::<Vec<String>>);
    let mut whole = use_signal(|| None::<Next>);
    if view.addons.is_empty() {
        return rsx! {
            div { class: "stack narrow",
                p { class: "muted", {t!("There are none yet. What you add shows up here with its version and its page.")} }
                div { class: "row",
                    button {
                        class: if leads(&view.phase) { "btn" } else { "btn btn-main" },
                        onclick: move |_| onadd.call(String::new()),
                        Icon { svg: icon::PLUS }
                        if rules.mods() { {t!("Add mods")} } else { {t!("Add plugins")} }
                    }
                }
            }
        };
    }
    let record = &view.record;
    let locked = view.phase.alive();
    let pack = record.pack.as_ref();
    let lacking = engine().lacking(&id);
    let unnamed = engine().unnamed(&id);
    let outside = view.addons.iter().any(|a| a.record.as_ref().is_some_and(|r| !r.provider.inside()));
    let shared: Vec<&str> = view.addons.iter().filter(|a| a.for_friends()).map(|a| a.title()).collect();
    let list = sorted(view.addons.to_vec(), order(), &text.read());
    let shown = open().and_then(|file| view.addons.iter().find(|a| a.file == file).cloned());
    // When it is removed, its sheet goes with it and never gets to say it closed: if it came back,
    // it would open by itself.
    let gone = open().is_some() && shown.is_none();
    use_effect(use_reactive!(|gone| {
        if gone {
            open.set(None);
        }
    }));
    // A modpack changes them all at once; a mod is only added.
    let packs = rules.mods();
    let from_file = {
        let (id, game) = (id.clone(), record.game.clone());
        move |_| {
            let (id, game) = (id.clone(), game.clone());
            async move {
                let (label, ends): (_, &[&str]) =
                    if packs { (t!("Mods and modpacks"), &["jar", "zip", "mrpack"]) } else { (t!(".jar files"), &["jar"]) };
                let Some(path) = pick::file(t!("Choose the file"), label, ends).await else { return };
                if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("jar")) {
                    attempt(async move { engine().add_addon_file(&id, &path).await }).await;
                    return;
                }
                let name = words::file(&path);
                if let Some(found) = attempt(async move { engine().look(&game, &path).await }).await {
                    whole.set(Some(Next::file(&found, name)));
                }
            }
        }
    };
    let head = move |one: Order, label: &'static str, class: &'static str| {
        rsx! {
            th { class, scope: "col", aria_sort: if order() == one { if one == Order::Date { "descending" } else { "ascending" } },
                button { r#type: "button", onclick: move |_| order.set(one), "{label}" Icon { svg: icon::CHEVRON } }
            }
        }
    };
    let renew = {
        let id = id.clone();
        move |_| {
            let id = id.clone();
            renewed.set(None);
            go(renewing, async move { engine().update_addons(&id).await }, move |fresh| renewed.set(Some(fresh)));
        }
    };
    let name_them = {
        let id = id.clone();
        move |_| {
            let id = id.clone();
            go(naming, async move { engine().identify(&id).await }, |found| {
                if found == 0 {
                    say(t!("They are not on Modrinth or among those of your other launchers.").into());
                }
            });
        }
    };
    rsx! {
        if !lacking.is_empty() {
            Notice {
                bad: true,
                title: lacking_title(lacking.len(), packs),
                text: t!("Without it, the server may not turn on."),
                ul { class: "missing",
                    for (name, who) in lacking {
                        li { key: "{name}",
                            button { r#type: "button", class: "link", onclick: { let name = name.clone(); move |_| onadd.call(name.clone()) }, "{name}" }
                            ", "
                            {t!("needed by {names}", names = words::names(&who, 2))}
                        }
                    }
                }
            }
        }
        if unnamed > 0 {
            Notice { text: t!("It's not known which page {count} came from. It can be found out from the contents of the file.", count = words::addons(unnamed, &rules)),
                button { class: "btn btn-s", aria_busy: naming(), onclick: name_them,
                    if naming() { {t!("Searching")} Wait {} } else { {t!("Recognize them")} }
                }
            }
        }
        if pack.is_none() && !shared.is_empty() {
            Notice { text: t!("To play you also need to install {names}. Your friends will see it in their bonfire.", names = words::names(&shared, 4)),
                if engine().has_kit(&id) { KitButton { whose: Whose::Own(id.clone()) } }
            }
        }
        if let Some(pack) = pack.cloned() {
            Follow { view: view.clone(), pack }
        }
        if let Some(before) = record.before.clone() {
            Undo { view: view.clone(), before }
        }
        div { class: "stack",
            div { class: "toolbar",
                SearchField { id: "filter", label: t!("Filter the installed ones"), placeholder: t!("Filter by name or author"), value: text }
                div { class: "row",
                    if view.addons.iter().any(|a| !record.of_pack(&a.file)) {
                        button { class: "btn", aria_busy: renewing(), disabled: locked, onclick: renew,
                            if renewing() { {t!("Searching")} Wait {} } else { Icon { svg: icon::RELOAD } {t!("Look for new versions")} }
                        }
                    }
                    button { class: "btn", title: if packs { t!("A mod, or a whole modpack") }, onclick: from_file, Icon { svg: icon::FOLDER } {t!("From a file")} }
                }
            }
            p { class: "small muted", role: "status",
                if locked {
                    {t!("To change them, turn off the server first.")}
                } else {
                    match renewed().as_deref() {
                        Some([]) => t!("There is nothing new for now.").to_string(),
                        Some([one]) => t!("{one} was updated."),
                        Some(all) => t!("{names} were updated.", names = words::names(all, 3)),
                        None => String::new(),
                    }
                    if outside && renewed().is_some() { " " {t!("The ones from CurseForge are updated from its page.")} }
                }
            }
            if list.is_empty() {
                p { class: "muted", {t!("None match “{text}”.")} }
            } else {
                table { class: "mods",
                    thead {
                        tr {
                            {head(Order::Name, {t!("Name")}, "mod-name")}
                            th { class: "mod-version", scope: "col", {t!("Version")} }
                            {head(Order::Date, {t!("Last modified")}, "mod-date")}
                            {head(Order::Site, {t!("Provider")}, "mod-site")}
                            th { class: "mod-use", scope: "col", span { class: "hidden-text", {t!("In use")} } }
                        }
                    }
                    tbody {
                        for addon in list {
                            Row { key: "{addon.file}", id: id.clone(), locked, version: record.version.clone(), addon, onopen: move |file| open.set(Some(file)) }
                        }
                    }
                }
            }
        }
        if let Some(addon) = shown {
            Sheet {
                id: id.clone(),
                addon: Some(addon.clone()),
                project: addon.record.as_ref().map(|r| r.project()),
                locked,
                fixed: record.of_pack(&addon.file),
                rules: rules.clone(),
                onclose: move |_| open.set(None),
            }
        }
        if let Some(first) = whole() {
            Versions { view: view.clone(), first, onclose: move |()| whole.set(None) }
        }
    }
}

/// The picture the file carries or, failing that, the one from its page.
fn picture(server: &str, addon: &Addon) -> String {
    match &addon.info.icon {
        Some(_) => pics::addon(server, &addon.file),
        None => addon.record.as_ref().and_then(|r| r.icon.clone()).unwrap_or_default(),
    }
}

#[component]
fn Row(id: String, addon: Addon, locked: bool, version: String, onopen: EventHandler<String>) -> Element {
    let known = addon.record.as_ref();
    let about = match (known.is_some_and(|r| r.waiting), !addon.enabled && known.is_some_and(|r| r.for_players)) {
        (true, _) => t!("Off: not found for {version}"),
        (_, true) => t!("Off: it's only for playing").into(),
        _ => addon.summary().to_string(),
    };
    let (title, file, other) = (addon.title().to_string(), addon.file.clone(), addon.file.clone());
    let src = picture(&id, &addon);
    rsx! {
        tr { "data-off": if !addon.enabled { "" },
            td { class: "mod-name",
                button { r#type: "button", class: "mod-open", onclick: move |_| onopen.call(file.clone()),
                    Pic { src }
                    strong { "{title}" }
                    span { "{about}" }
                }
            }
            td { class: "mod-version nums", title: addon.version().unwrap_or_default(), {addon.version().unwrap_or(t!("Not given"))} }
            td { class: "mod-date nums", {addon.date().map(words::date).unwrap_or_default()} }
            td { class: "mod-site", {site(&addon)} }
            td { class: "mod-use",
                input {
                    class: "switch",
                    r#type: "checkbox",
                    role: "switch",
                    aria_label: t!("Use {title}"),
                    title: if addon.enabled { t!("Turn it off without removing it") } else { t!("Use it again") },
                    checked: addon.enabled,
                    disabled: locked,
                    onclick: move |e| turn(&e, || _ = check(engine().enable_addon(&id, &other, !addon.enabled))),
                }
            }
        }
    }
}

// ── The card of one ─────────────────────────────────────────────

/// What its page says and which version to install. Works for those already there, with `addon`,
/// and for those found by searching.
#[component]
fn Sheet(
    id: String,
    addon: Option<Addon>,
    project: Option<Project>,
    locked: bool,
    /// The modpack decides the versions.
    #[props(default)]
    fixed: bool,
    rules: Rules,
    onclose: EventHandler<()>,
) -> Element {
    let server = use_hook(|| Signal::new(id.clone()));
    let page = use_hook(|| {
        let mut project = project.clone();
        // Those recorded by another launcher have no description: the file's one will do.
        if let (Some(page), Some(addon)) = (project.as_mut().filter(|p| p.summary.is_empty()), &addon) {
            page.summary = addon.summary().into();
        }
        Signal::new(project)
    });
    let mut picked = use_signal(|| None::<String>);
    let busy = use_signal(|| false);
    // Some sites only show their versions in a browser.
    let outside = project.as_ref().is_some_and(|p| !p.provider.inside());
    let choose = project.is_some() && !fixed && !outside;
    let uploads = use_resource(move || async move {
        let (server, project) = (server(), page().filter(|p| p.provider.inside())?);
        attempt(async move { engine().uploads(&server, &project).await }).await
    });
    let current = addon.as_ref().and_then(|a| a.record.as_ref()).map(|r| r.upload.clone()).unwrap_or_default();
    let list = uploads().flatten().unwrap_or_default();
    let failed = matches!(uploads(), Some(None));
    let now = {
        let wanted = picked().unwrap_or_else(|| current.clone());
        list.iter().find(|u| u.id == wanted).or(best(&list)).cloned()
    };
    let title = addon.as_ref().map(|a| a.title().to_string()).or(project.as_ref().map(|p| p.title.clone())).unwrap_or_default();
    let author =
        addon.as_ref().map(|a| a.author().to_string()).or(project.as_ref().map(|p| p.author.clone())).unwrap_or_default();
    let about = match project.as_ref().map(|p| p.provider.name()) {
        Some(site) if author.is_empty() => site.to_string(),
        Some(site) => t!("By {author}, on {site}"),
        None if author.is_empty() => t!("Not recognized").to_string(),
        None => t!("By {author}"),
    };
    let src = match (&addon, &project) {
        (Some(a), _) => picture(&id, a),
        (None, Some(p)) => p.icon.clone().unwrap_or_default(),
        _ => String::new(),
    };
    let same = now.as_ref().is_some_and(|u| u.id == current);
    let by_hand = now.as_ref().is_some_and(|u| u.file.is_none());
    let file = addon.as_ref().map(|a| a.file.clone());
    let put = {
        let (now, file) = (now.clone(), file.clone());
        move |_| {
            let (Some(upload), Some(project)) = (now.clone(), page()) else { return };
            let (title, id) = (project.title.clone(), server());
            match file.clone() {
                Some(file) => {
                    go(busy, async move { engine().switch_addon(&id, &file, &upload).await }, move |()| onclose.call(()))
                }
                None => go(busy, async move { engine().add_addon(&id, &project, Some(&upload)).await }, move |more| {
                    onclose.call(());
                    // That it is now there shows in the list. That it brought company does not.
                    match more {
                        0 => {}
                        1 => say(t!("{title} is now in your server, with another one it needs.")),
                        n => say(t!("{title} is now in your server, with {n} others it needs.")),
                    }
                }),
            }
        }
    };
    let remove = {
        let file = file.clone().unwrap_or_default();
        move |_| {
            let (id, file) = (server(), file.clone());
            go(busy, async move { engine().remove_addon(&id, &file).await }, move |()| onclose.call(()));
        }
    };
    let needed = addon.as_ref().and_then(|a| a.record.as_ref()).is_some_and(|r| r.dependency);
    // Without its page, all that is known is what its file says.
    let alone = addon.as_ref().filter(|a| a.record.is_none() && project.is_none());
    let friends = alone.map_or_else(|| project.as_ref().is_some_and(|p| p.friends), |a| a.info.for_players());
    let friends = match (friends, alone) {
        (true, Some(_)) => {
            t!("Its page was not found. Just in case, expect that your friends need to install it too.")
        }
        (true, None) => t!("Your friends need to install it too."),
        (false, _) => t!("It's enough to have it in the server."),
    };
    rsx! {
        Dialog { title, wide: true, onclose: move |_| if !busy() { onclose.call(()) },
            Picked { src, title: about, about: if !needed { friends } else if rules.mods() { t!("Another mod needs it.") } else { t!("Another plugin needs it.") } }
            div { class: "sheet-page", tabindex: "0", role: "region", aria_label: t!("Description"),
                if let Some(project) = page() {
                    About { project }
                } else if let Some(addon) = &addon {
                    div { class: "prose selectable",
                        p { if addon.summary().is_empty() { {t!("Its file has no description.")} } else { "{addon.summary()}" } }
                        p { class: "small muted", "{addon.file}" }
                    }
                }
            }
            if outside && !fixed {
                p { class: "small muted", {t!("To update it, download the new version from its page: it will show up in this tab.")} }
            }
            if choose {
                div { class: "field",
                    label { r#for: "mod-version", {t!("Version")} }
                    select {
                        id: "mod-version",
                        class: "select",
                        aria_describedby: "mod-version-help",
                        disabled: list.is_empty() || busy(),
                        onchange: move |e| picked.set(Some(e.value())),
                        if list.is_empty() {
                            option {
                                if failed {
                                    {t!("Couldn't look them up")}
                                } else if uploads().is_none() {
                                    {t!("Looking for versions")}
                                } else {
                                    {t!("There are none for this server")}
                                }
                            }
                        }
                        for one in &list {
                            option { key: "{one.id}", value: "{one.id}", selected: Some(&one.id) == now.as_ref().map(|u| &u.id),
                                {upload_label(one, &current)}
                            }
                        }
                    }
                    p { id: "mod-version-help", class: "help",
                        if by_hand {
                            {t!("Its author only lets people download it from its page. When you have it, it will show up in this tab.")}
                        } else if locked && file.is_some() {
                            {t!("To change it, turn off the server first.")}
                        }
                    }
                    if failed {
                        Retry { text: t!("Check your internet connection."), onretry: move |()| again(uploads) }
                    }
                }
            }
            div { class: "row row-end",
                if file.is_some() {
                    button { r#type: "button", class: "btn btn-danger", disabled: locked || busy(), onclick: remove, Icon { svg: icon::TRASH } {t!("Remove")} }
                }
                button { r#type: "button", class: "btn btn-quiet", disabled: busy(), onclick: move |_| onclose.call(()), {t!("Close")} }
                if choose {
                    button {
                        r#type: "button",
                        class: "btn btn-main",
                        aria_busy: busy(),
                        disabled: now.is_none() || same || by_hand || (locked && file.is_some()),
                        onclick: put,
                        if busy() {
                            {t!("Downloading")}
                            Wait {}
                        } else if file.is_some() {
                            {t!("Change version")}
                        } else {
                            {t!("Add")}
                        }
                    }
                }
            }
        }
    }
}

fn upload_label(upload: &Upload, current: &str) -> String {
    let name = if upload.testing { words::testing(&upload.name) } else { upload.name.clone() };
    let mut all = vec![name];
    all.extend(upload.date.map(words::date));
    if upload.id == current {
        all.push(t!("the one you have").into());
    }
    all.join(", ")
}

// ── Search ──────────────────────────────────────────────────────

#[component]
fn Search(view: ServerView, rules: Rules, text: Signal<String>) -> Element {
    let id = use_hook(|| Signal::new(view.id.clone()));
    let sites = use_hook(|| engine().sites(&id.peek()));
    let mut one = use_signal(|| None::<Provider>);
    let sort = use_signal(Sort::default);
    let mut open = use_signal(|| None::<Project>);
    let all = use_hook(|| Signal::new(sites.clone()));
    let finding = use_finding(
        move || (one(), text().trim().to_string(), sort()),
        move |(site, text, sort), page| -> Answer {
            Box::pin(async move {
                let sites: Vec<Provider> = site.map_or_else(|| all.peek().clone(), |site| vec![site]);
                match engine().search_addons(&id(), &sites, Query { text: &text, sort, page }).await {
                    Ok(results) => results,
                    Err(e) => Results {
                        failed: vec![(sites.first().copied().unwrap_or_default(), engine::explain(&e))],
                        ..Results::default()
                    },
                }
            })
        },
    );
    let record = &view.record;
    let ready = !matches!(view.phase, Phase::Installing | Phase::NotInstalled(_));
    // CurseForge does not answer programs: the search happens on its page.
    let outside = engine().curseforge(&id.peek(), &text.read(), sort());
    let installed = view.record.clone();
    let shown = open();
    rsx! {
        div { class: "stack",
            div { class: "toolbar",
                SearchField { id: "search", label: if rules.mods() { t!("Search mods for {version}", version = record.version) } else { t!("Search plugins for {version}", version = record.version) }, placeholder: t!("Name or what it does"), value: text }
                div { class: "row",
                    if sites.len() > 1 {
                        Sites { sites: sites.clone(), all: true, value: one(), onchange: move |site| one.set(site) }
                    }
                    SortBy { value: sort }
                    if let Some(page) = outside {
                        button { r#type: "button", class: "btn", title: t!("Opens in your browser. What you download shows up here."), onclick: move |_| browse(&page),
                            {t!("Search on CurseForge")}
                            Icon { svg: icon::LINK }
                        }
                    }
                }
            }
            Hits {
                finding,
                nothing: t!("None match “{text}” on {version}. Try another word.", version = record.version),
                have: move |project: Project| installed.addons.iter().any(|a| a.is(&project)),
                onpick: move |project| open.set(Some(project)),
            }
            p { class: "small muted",
                {t!("They are made by other people: only add the ones you know or that have many downloads.")}
                " "
                {t!("What you download from CurseForge with your browser shows up in this tab, ready to add.")}
            }
        }
        if let Some(project) = shown {
            Sheet {
                id: id(),
                addon: view.addons.iter().find(|a| a.record.as_ref().is_some_and(|r| r.is(&project))).cloned(),
                project: Some(project),
                locked: view.phase.alive() && ready,
                fixed: false,
                rules: rules.clone(),
                onclose: move |_| open.set(None),
            }
        }
    }
}
