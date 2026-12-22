//! Los sitios de verdad siguen contestando lo que Fogata entiende. Solo se leen
//! listas: no se descarga ningún servidor ni se acepta ninguna licencia.
//!
//! `cargo test -p motor --test internet -- --ignored`

use motor::addons::Store;
use motor::http::{Hash, Http};
use motor::profile::Profile;
use motor::sources::{Endpoints, Sources};
use motor::version::Version;

fn sources() -> Sources {
    Sources { http: Http::new().unwrap(), at: Endpoints::default() }
}

fn minecraft() -> Profile {
    Profile::parse(include_str!("../perfiles/minecraft.toml")).unwrap()
}

#[tokio::test]
#[ignore = "usa internet"]
async fn versiones_y_descargas_de_cada_servidor() {
    let sources = sources();
    for kind in minecraft().kinds {
        let all = sources.releases(kind.source, &kind.oldest).await.unwrap();
        let stable = all.iter().find(|r| !r.testing).unwrap();
        let build = sources.build(kind.source, &stable.version).await.unwrap();
        println!(
            "{}: {} versiones, la nueva {} y la estable {} ({}, Java {}, {:?} bytes)",
            kind.name,
            all.len(),
            all[0].version,
            stable.version,
            build.label,
            build.java,
            build.jar.size
        );
        assert!(Version::parse(&all[0].version) >= Version::parse(&stable.version));
        assert_eq!(all.last().unwrap().version, kind.oldest, "{} llega hasta la primera que se admite", kind.name);
        assert!(build.jar.url.starts_with("https://"));
        assert!(build.java >= 21);
        // Una versión vieja pide un Java viejo.
        assert!(sources.build(kind.source, &kind.oldest).await.unwrap().java < build.java);
    }
}

#[tokio::test]
#[ignore = "usa internet"]
async fn java_para_este_pc() {
    let java = sources().java(25).await.unwrap();
    println!("{}: {:?} bytes", java.name, java.size);
    assert!(java.url.starts_with("https://") && matches!(java.hash, Hash::Sha256(_)));
}

#[tokio::test]
#[ignore = "usa internet"]
async fn plugins_y_mods() {
    let sources = sources();
    for kind in minecraft().kinds {
        let Some(rules) = &kind.addons else { continue };
        let all = sources.releases(kind.source, &kind.oldest).await.unwrap();
        let version = &all.iter().find(|r| !r.testing).unwrap().version;
        let store = Store { http: &sources.http, at: &sources.at, rules, version };
        let top = store.search("").await.unwrap();
        let found = store.search("voice chat").await.unwrap();
        println!("{} {version}: {} y {}", kind.name, top[0].title, found[0].title);
        let picks = store.resolve(&top[0], &[]).await.unwrap();
        assert!(!picks.is_empty() && picks.iter().all(|p| p.record.file.ends_with(".jar")));
        // Lo que se acaba de elegir ya es lo último que hay.
        assert_eq!(store.update(&picks[0].record, &[]).await.unwrap().map(|p| p.len()), Some(0));
    }
}
