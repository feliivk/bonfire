//! Los sitios de verdad siguen contestando lo que bonfire entiende. Solo se leen
//! listas: no se descarga ningún servidor ni se acepta ninguna licencia.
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
async fn versiones_y_descargas_de_cada_servidor() {
    let sources = sources();
    for kind in kinds() {
        let all = sources.releases(kind.source, &kind.oldest).await.unwrap();
        let stable = all.iter().find(|r| !r.testing).unwrap();
        let build = sources.build(kind.source, &stable.version, None).await.unwrap();
        println!(
            "{}: {} versiones, la nueva {} y la estable {} ({}, Java {}, {:?} bytes)",
            kind.name,
            all.len(),
            all[0].version,
            stable.version,
            build.label,
            build.java,
            build.file.size
        );
        assert!(Version::parse(&all[0].version) >= Version::parse(&stable.version));
        assert_eq!(all.last().unwrap().version, kind.oldest, "{} llega hasta la primera que se admite", kind.name);
        assert!(build.file.url.starts_with("https://"));
        assert_eq!(build.installer, [Source::Forge, Source::NeoForge].contains(&kind.source));
        // Una versión vieja pide un Java viejo.
        assert!(sources.build(kind.source, &kind.oldest, None).await.unwrap().java <= build.java);
    }
}

#[tokio::test]
#[ignore = "usa internet"]
async fn java_para_este_pc() {
    for major in [17, 21, 25] {
        let java = sources().java(major).await.unwrap();
        println!("{}: {:?} bytes", java.name, java.size);
        assert!(java.url.starts_with("https://") && matches!(java.hash, Hash::Sha256(_)));
    }
}

#[tokio::test]
#[ignore = "usa internet"]
async fn plugins_y_mods() {
    let sources = sources();
    let shop = Shop { http: &sources.http, at: &sources.at };
    for kind in kinds() {
        let Some(rules) = &kind.addons else { continue };
        let version = if kind.source == Source::Forge { "1.20.1" } else { "1.21.1" };
        for site in Shop::sites(rules) {
            let top = shop.search(site, rules, version, Query::of("")).await.unwrap();
            let next = shop.search(site, rules, version, Query { page: 1, ..Query::of("") }).await.unwrap();
            assert!(!top.iter().any(|p| next.iter().any(|n| n.id == p.id)), "la segunda página repite");
            let detail = shop.detail(&top[0]).await.unwrap();
            println!("{} en {}: {} ({} párrafos)", kind.name, site.name(), top[0].title, detail.body.len());
            assert!(!detail.body.is_empty() && top[0].updated.is_some() && top[0].icon.is_some());
            let store = Store { shop, rules, version };
            let picks = store.resolve(&top[0], None, &[]).await.unwrap();
            assert!(!picks.is_empty() && picks.iter().all(|p| p.record.file.ends_with(".jar") && p.record.date.is_some()));
            // Lo que se acaba de elegir ya es lo último que hay.
            assert_eq!(store.update(&picks[0].record, &[]).await.unwrap().map(|p| p.len()), Some(0));
        }
    }
}

/// Un nombre de orden que ya no conozcan dejaría la lista vacía.
#[tokio::test]
#[ignore = "usa internet"]
async fn los_sitios_ordenan_como_se_les_pide() {
    let (sources, game) = (sources(), minecraft());
    let shop = Shop { http: &sources.http, at: &sources.at };
    let rules = game.kind("paper").unwrap().addons.as_ref().unwrap();
    for sort in [Sort::Relevance, Sort::Popularity, Sort::Downloads, Sort::Updated, Sort::Newest] {
        for site in Shop::sites(rules) {
            let found = shop.search(site, rules, "1.21.1", Query { sort, ..Query::of("") }).await.unwrap();
            println!("{} por {sort:?}: {}", site.name(), found[0].title);
            assert!(sort != Sort::Downloads || found.is_sorted_by_key(|p| std::cmp::Reverse(p.downloads)));
            assert!(sort != Sort::Updated || found.is_sorted_by_key(|p| std::cmp::Reverse(p.updated)));
        }
        let packs = shop.search_packs(Provider::Modrinth, &loaders(&game), Query { sort, ..Query::of("") }).await.unwrap();
        println!("Modpacks por {sort:?}: {}", packs[0].title);
    }
}

#[tokio::test]
#[ignore = "usa internet"]
async fn modpacks_y_reconocer_un_archivo() {
    let (sources, game) = (sources(), minecraft());
    let shop = Shop { http: &sources.http, at: &sources.at };
    let pack = shop.search_packs(Provider::Modrinth, &loaders(&game), Query::of("")).await.unwrap().remove(0);
    let uploads = shop.pack_uploads(Provider::Modrinth, &pack.id).await.unwrap();
    let upload = best(&uploads).unwrap();
    println!("{} {}: {:?} {:?}", pack.title, upload.name, upload.games, upload.loaders);
    let file = upload.file.as_ref().unwrap();
    assert!(file.name.ends_with(".mrpack"));
    assert_eq!(shop.upload(Provider::Modrinth, &pack.id, &upload.id).await.unwrap().file.as_ref(), Some(file));
    // Por su huella se sabe de qué página es.
    let Hash::Sha512(hash) = &file.hash else { panic!("sin huella") };
    let found = shop.identify(&["0".repeat(128), hash.clone()]).await.unwrap();
    assert_eq!((found.len(), found[&1].0.title.as_str()), (1, pack.title.as_str()));
}

#[tokio::test]
#[ignore = "usa internet"]
async fn pregunta_por_una_version_nueva() {
    let nowhere = std::env::temp_dir().join("bonfire-sin-nada-al-lado");
    // Si el repositorio es privado no hay ninguna, y tampoco es un error.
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
