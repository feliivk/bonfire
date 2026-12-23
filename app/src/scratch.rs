//! A server from scratch: how it is played, what type and in which world.

use crate::create::{Basics, Choice, Draft, Extras, Summary};
use crate::settings::Rules;
use crate::ui::{Retry, Wait, again, attempt, tell};
use crate::world::{Origin, use_start};
use crate::{engine, words};
use dioxus::prelude::*;
use engine::NewWay;
use engine::profile::Value;
use engine::sources::Release;
use i18n::t;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[component]
pub fn Scratch(draft: Draft) -> Element {
    let game = draft.game;
    let templates = use_hook(|| engine().templates(&game.id));
    let mut template = use_signal(|| templates[0].id.clone());
    let mut kind = use_signal(|| game.kinds[0].id.clone());
    // The version chosen by hand, and for which world: with another one, it goes back to its own.
    let mut picked = use_signal(|| None::<(Option<PathBuf>, String)>);
    let start = use_start();
    // What was changed by hand, on top of the template.
    let mut touched = use_signal(BTreeMap::<String, Value>::new);

    // Each list goes with its type: on changing it, the one there belongs to the other until its
    // own arrives.
    let releases = use_resource(move || {
        let of = kind();
        async move {
            let kind = of.clone();
            (of, attempt(async move { engine().releases(&game.id, &kind).await }).await)
        }
    });
    let listed = use_memo(move || releases().filter(|(of, _)| *of == kind()).map(|(_, list)| list));
    let releases_now = use_memo(move || listed().flatten().unwrap_or_default());
    let world = use_memo(move || start.world(&releases_now.read()));
    // Comes out with the type from its own list: if each were computed separately, changing type
    // would briefly ask for the other's version.
    let wanted = use_memo(move || {
        let (of, all) = releases().filter(|(of, _)| *of == kind())?;
        let (all, world) = (all?, world());
        let by_hand = picked().filter(|(of, _)| *of == world.as_ref().map(|w| w.folder.clone())).map(|(_, version)| version);
        let fits: Vec<&Release> = all.iter().filter(|r| world.as_ref().is_none_or(|w| w.fits(&r.version))).collect();
        let stable = |r: &&&Release| !r.testing;
        // To start with, the newest one that is already stable. To carry on a world, the closest to
        // its own: that way nothing changes on opening it.
        let usual = match &world {
            Some(w) if w.version.is_some() => fits.iter().rev().find(stable).or(fits.last()),
            _ => fits.iter().find(stable).or(fits.first()),
        };
        fits.iter().find(|r| Some(&r.version) == by_hand.as_ref()).or(usual).map(|r| (of, r.version.clone()))
    });
    let sizes = use_resource(move || {
        let of = wanted();
        async move {
            let (kind, version) = of.clone()?;
            let list = attempt(async move { engine().downloads(&game.id, &kind, &version).await }).await;
            Some((of, list))
        }
    });
    let failed = matches!(listed(), Some(None));
    let sizes = match sizes().flatten().filter(|(of, _)| *of == wanted()) {
        Some((_, list)) => Some(list),
        None => failed.then_some(None),
    };

    let mut settings = templates.iter().find(|t| t.id == template()).map(|t| t.settings.clone()).unwrap_or_default();
    settings.extend(touched());
    let now = wanted().map(|(_, version)| version).unwrap_or_default();
    let missing_world = draft.tried() && !start.is_new() && world().is_none();
    let keeps = world().is_some() && start.keeps();
    let chosen = game.kind(&kind()).ok();
    let kind_name = chosen.map_or("", |k| &k.name);
    // Those with mods ask for more memory than those with plugins.
    let heavy = chosen.and_then(|k| k.addons.as_ref()).is_some_and(|a| a.mods());

    let submit = {
        let settings = settings.clone();
        move |e: FormEvent| {
            e.prevent_default();
            draft.send(heavy, false, start.is_new() || world().is_some(), || {
                let Some((kind, version)) = wanted() else {
                    tell(t!("It's not known yet which versions there are. Check your connection and try again.").into());
                    return None;
                };
                let mut settings = settings.clone();
                // What belongs to a new world is no use to one already made.
                if world().is_some() {
                    settings.retain(|key, _| !keeps && game.setting(key).is_some_and(|s| !s.creation && !s.asked));
                }
                Some(NewWay::Scratch { kind, version, settings, world: world().map(|w| w.folder) })
            });
        }
    };
    rsx! {
        form { class: "create", onsubmit: submit, novalidate: true,
            div { class: "form",
                Basics { draft }
                fieldset {
                    legend { {t!("How you want to play")} }
                    div { class: "options",
                        for t in &templates {
                            Choice {
                                key: "{t.id}",
                                group: "template",
                                title: t.name.clone(),
                                about: t.summary.clone(),
                                on: !keeps && template() == t.id,
                                locked: keeps,
                                onpick: { let id = t.id.clone(); move |_| { template.set(id.clone()); touched.set(BTreeMap::new()); } },
                            }
                        }
                    }
                    p { class: "small muted",
                        if keeps {
                            {t!("That world keeps its own rules: you can change them later in Settings.")}
                        } else {
                            {t!("It's only the starting point: each rule can be changed later in Settings.")}
                        }
                    }
                }
                fieldset {
                    legend { {t!("Type of server")} }
                    div { class: "options",
                        for k in game.kinds.iter().filter(|k| !k.hidden) {
                            Choice {
                                key: "{k.id}",
                                group: "tipo",
                                title: k.name.clone(),
                                about: k.summary.clone(),
                                on: kind() == k.id,
                                onpick: { let id = k.id.clone(); move |_| kind.set(id.clone()) },
                            }
                        }
                    }
                    div { class: "field version",
                        label { r#for: "version", {t!("{name} version", name = game.name)} }
                        select {
                            id: "version",
                            class: "select",
                            aria_describedby: "version-help",
                            disabled: releases_now.read().is_empty(),
                            onchange: move |e| picked.set(Some((world().map(|w| w.folder), e.value()))),
                            if releases_now.read().is_empty() {
                                option { if failed { {t!("Couldn't look them up")} } else { {t!("Looking for versions")} } }
                            }
                            for r in releases_now() {
                                option {
                                    key: "{r.version}",
                                    value: "{r.version}",
                                    selected: r.version == now,
                                    disabled: world().is_some_and(|w| !w.fits(&r.version)),
                                    if r.testing { {words::testing(&r.version)} } else { "{r.version}" }
                                }
                            }
                        }
                        p { id: "version-help", class: "help", {t!("Your friends have to use the same one.")} }
                        if failed {
                            Retry { text: t!("Check your internet connection."), onretry: move |()| again(releases) }
                        }
                    }
                }
                Origin { draft, start, releases: releases_now, version: now.clone(), missing: missing_world,
                    div {
                        for rule in game.settings.iter().filter(|s| (s.creation || s.asked) && s.target(&now).is_some()) {
                            Rules {
                                key: "{rule.key}",
                                rule: rule.clone(),
                                value: game.value(rule, &settings).clone(),
                                onchange: { let key = rule.key.clone(); move |v| _ = touched.write().insert(key.clone(), v) },
                            }
                        }
                    }
                }
                Extras { draft, heavy }
            }
            Summary { draft, title: "{kind_name} {now}", heavy, action: t!("Create server"),
                dt { {t!("World")} }
                dd { {world().map_or(t!("A new one").into(), |w| w.name)} }
                match sizes {
                    Some(Some(list)) => rsx! {
                        for (what, size) in list {
                            dt { key: "{what}", {t!("Download of {what}", what = what.trim_end_matches(&now).trim_end())} }
                            dd { {size.map_or(t!("size not given").into(), words::size)} }
                        }
                    },
                    Some(None) => rsx! { dt { {t!("Download")} } dd { {t!("Couldn't look it up")} } },
                    None => rsx! { dt { {t!("Download")} } dd { Wait {} } },
                }
            }
        }
    }
}
