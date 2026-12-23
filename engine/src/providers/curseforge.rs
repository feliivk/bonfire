//! CurseForge only lets programs with a key of their own read its catalogue, and that key cannot be
//! handed out. So nothing is asked of it here: its page opens in the browser, and bonfire carries
//! on with what the user downloads or already has installed in their launcher.

use super::Sort;
use crate::http::encode;
use crate::profile::CurseForge;

const SITE: &str = "https://www.curseforge.com";

/// The modpacks section, and the one for worlds made by others.
pub(super) const PACKS: &str = "modpacks";
pub(super) const MAPS: &str = "worlds";

/// The page of something by its number, which is what launchers remember.
pub(super) fn page(project: &str) -> String {
    format!("{SITE}/projects/{project}")
}

/// Its search, with what was typed and the order already set.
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
    fn the_search_carries_what_was_typed() {
        let mods = CurseForge { class: "mc-mods".into(), loader: Some(1) };
        assert_eq!(
            search(&mods, Some("1.20.1"), " map & café ", Sort::Relevance),
            "https://www.curseforge.com/minecraft/search?page=1&pageSize=20&sortBy=relevancy&class=mc-mods\
             &version=1.20.1&gameVersionTypeId=1&search=map%20%26%20caf%C3%A9"
        );
        let packs = CurseForge { class: PACKS.into(), loader: None };
        let all = search(&packs, None, "", Sort::Downloads);
        assert!(all.ends_with("&sortBy=total+downloads&class=modpacks"), "{all}");
    }
}
