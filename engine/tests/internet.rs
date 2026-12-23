//! The real sites still answer what bonfire understands. Only lists are read: no server is
//! downloaded and no license accepted.
//!
//! `cargo test -p engine --test internet -- --ignored`

use engine::addons::Store;
use engine::http::{Hash, Http};
use engine::packs::loaders;
use engine::profile::{Kind, Profile, Source};
use engine::providers::{Provider, Query, Shop, Sort, best};
use engine::sources::{Endpoints, Sources};
use engine::version::Version;

fn sources() -> Sources {
    Sources { http: Http::new().unwrap(), at: Endpoints::default() }
}

fn minecraft() -> Profile {
    Profile::parse(include_str!("../profiles/minecraft.toml")).unwrap()
}

fn kinds() -> impl Iterator<Item = Kind> {
    minecraft().kinds.into_iter().filter(|k| k.source != Source::Own)
}

#[tokio::test]
#[ignore = "usa internet"]
async fn versions_and_downloads_of_each_server() {
    let sources = sources();
    for kind in kinds() {
        let all = sources.releases(kind.source, &kind.oldest).await.unwrap();
        let stable = all.iter().find(|r| !r.testing).unwrap();
        let build = sources.build(kind.source, &stable.version, None).await.unwrap();
        println!(
            "{}: {} versions, the new one {} and the stable one {} ({}, Java {}, {:?} bytes)",
            kind.name,
            all.len(),
            all[0].version,
            stable.version,
            build.label,
            build.java,
            build.file.size
        );
        assert!(Version::parse(&all[0].version) >= Version::parse(&stable.version));
        assert_eq!(all.last().unwrap().version, kind.oldest, "{} reaches the first one that is accepted", kind.name);
        assert!(build.file.url.starts_with("https://"));
        assert_eq!(build.installer, [Source::Forge, Source::NeoForge].contains(&kind.source));
        // An old version asks for an old Java.
        assert!(sources.build(kind.source, &kind.oldest, None).await.unwrap().java <= build.java);
    }
}

#[tokio::test]
#[ignore = "usa internet"]
async fn java_for_this_pc() {
    for major in [17, 21, 25] {
        let java = sources().java(major).await.unwrap();
        println!("{}: {:?} bytes", java.name, java.size);
        assert!(java.url.starts_with("https://") && matches!(java.hash, Hash::Sha256(_)));
    }
}

#[tokio::test]
#[ignore = "usa internet"]
async fn plugins_and_mods() {
    let sources = sources();
    let shop = Shop { http: &sources.http, at: &sources.at };
    for kind in kinds() {
        let Some(rules) = &kind.addons else { continue };
        let version = if kind.source == Source::Forge { "1.20.1" } else { "1.21.1" };
        for site in Shop::sites(rules) {
            let top = shop.search(site, rules, version, Query::of("")).await.unwrap();
            let next = shop.search(site, rules, version, Query { page: 1, ..Query::of("") }).await.unwrap();
            assert!(!top.iter().any(|p| next.iter().any(|n| n.id == p.id)), "the second page repeats");
            let detail = shop.detail(&top[0]).await.unwrap();
            println!("{} in {}: {} ({} paragraphs)", kind.name, site.name(), top[0].title, detail.body.len());
            assert!(!detail.body.is_empty() && top[0].updated.is_some() && top[0].icon.is_some());
            let store = Store { shop, rules, version };
            let picks = store.resolve(&top[0], None, &[]).await.unwrap();
            assert!(!picks.is_empty() && picks.iter().all(|p| p.record.file.ends_with(".jar") && p.record.date.is_some()));
            // What was just chosen is already the latest there is.
            assert_eq!(store.update(&picks[0].record, &[]).await.unwrap().map(|p| p.len()), Some(0));
        }
    }
}

/// An order name they no longer know would leave the list empty.
#[tokio::test]
#[ignore = "usa internet"]
async fn the_sites_sort_as_asked() {
    let (sources, game) = (sources(), minecraft());
    let shop = Shop { http: &sources.http, at: &sources.at };
    let rules = game.kind("paper").unwrap().addons.as_ref().unwrap();
    for sort in [Sort::Relevance, Sort::Popularity, Sort::Downloads, Sort::Updated, Sort::Newest] {
        for site in Shop::sites(rules) {
            let found = shop.search(site, rules, "1.21.1", Query { sort, ..Query::of("") }).await.unwrap();
            println!("{} by {sort:?}: {}", site.name(), found[0].title);
            assert!(sort != Sort::Downloads || found.is_sorted_by_key(|p| std::cmp::Reverse(p.downloads)));
            assert!(sort != Sort::Updated || found.is_sorted_by_key(|p| std::cmp::Reverse(p.updated)));
        }
        let packs = shop.search_packs(Provider::Modrinth, &loaders(&game), Query { sort, ..Query::of("") }).await.unwrap();
        println!("Modpacks by {sort:?}: {}", packs[0].title);
    }
}

#[tokio::test]
#[ignore = "usa internet"]
async fn modpacks_and_recognizing_a_file() {
    let (sources, game) = (sources(), minecraft());
    let shop = Shop { http: &sources.http, at: &sources.at };
    let pack = shop.search_packs(Provider::Modrinth, &loaders(&game), Query::of("")).await.unwrap().remove(0);
    let uploads = shop.pack_uploads(Provider::Modrinth, &pack.id).await.unwrap();
    let upload = best(&uploads).unwrap();
    println!("{} {}: {:?} {:?}", pack.title, upload.name, upload.games, upload.loaders);
    let file = upload.file.as_ref().unwrap();
    assert!(file.name.ends_with(".mrpack"));
    assert_eq!(shop.upload(Provider::Modrinth, &pack.id, &upload.id).await.unwrap().file.as_ref(), Some(file));
    // Its hash tells which page it is from.
    let Hash::Sha512(hash) = &file.hash else { panic!("no fingerprint") };
    let found = shop.identify(&["0".repeat(128), hash.clone()]).await.unwrap();
    assert_eq!((found.len(), found[&1].0.title.as_str()), (1, pack.title.as_str()));
}

#[tokio::test]
#[ignore = "usa internet"]
async fn asks_about_a_new_version() {
    let nowhere = std::env::temp_dir().join("bonfire-with-nothing-beside");
    // If the repository is private there is none, and that is not an error either.
    let found = engine::update::look(
        &Http::new().unwrap(),
        Some(engine::update::NEWS),
        &engine::update::KEYS.map(String::from),
        &nowhere,
        "0.0.1",
    )
    .await
    .unwrap();
    println!("{:?}", found.map(|f| f.notice.version));
}
