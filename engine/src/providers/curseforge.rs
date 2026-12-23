//! CurseForge solo deja leer su catálogo a los programas con una clave propia,
//! y esa clave no se puede repartir. Por eso aquí no se le pregunta nada: su
//! página se abre en el navegador, y bonfire sigue con lo que el usuario
//! descargue o con lo que ya tenga instalado en su launcher.

use super::Sort;
use crate::http::encode;
use crate::profile::CurseForge;

const SITE: &str = "https://www.curseforge.com";

/// La sección de los modpacks, y la de los mundos hechos por otros.
pub(super) const PACKS: &str = "modpacks";
pub(super) const MAPS: &str = "worlds";

/// La página de algo por su número, que es lo que recuerdan los launchers.
pub(super) fn page(project: &str) -> String {
    format!("{SITE}/projects/{project}")
}

/// Su buscador, con lo que se escribió y el orden ya puestos.
pub(super) fn search(place: &CurseForge, version: Option<&str>, text: &str, sort: Sort) -> String {
    let sort = match sort {
        Sort::Relevance => "relevancy",
        Sort::Popularity => "popularity",
        Sort::Downloads => "total+downloads",
        Sort::Updated => "latest+update",
        Sort::Newest => "creation+date",
    };
    let mut url = format!("{SITE}/minecraft/search?page=1&pageSize=20&sortBy={sort}&class={}", place.class);
    if let Some(version) = version {
        url += &format!("&version={}", encode(version));
    }
    if let Some(loader) = place.loader {
        url += &format!("&gameVersionTypeId={loader}");
    }
    if !text.trim().is_empty() {
        url += &format!("&search={}", encode(text.trim()));
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_buscador_lleva_lo_que_se_escribio() {
        let mods = CurseForge { class: "mc-mods".into(), loader: Some(1) };
        assert_eq!(
            search(&mods, Some("1.20.1"), " mapa & más ", Sort::Relevance),
            "https://www.curseforge.com/minecraft/search?page=1&pageSize=20&sortBy=relevancy&class=mc-mods\
             &version=1.20.1&gameVersionTypeId=1&search=mapa%20%26%20m%C3%A1s"
        );
        let packs = CurseForge { class: PACKS.into(), loader: None };
        let all = search(&packs, None, "", Sort::Downloads);
        assert!(all.ends_with("&sortBy=total+downloads&class=modpacks"), "{all}");
    }
}
