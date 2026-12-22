//! Versiones de juegos como «1.21.11» o «26.4.1».

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(Vec<u32>);

impl Version {
    /// `None` si no es una versión final: «1.21-rc1», «24w14a»…
    pub fn parse(text: &str) -> Option<Version> {
        let parts = text.split('.').map(|p| p.parse().ok()).collect::<Option<Vec<u32>>>()?;
        (parts.len() >= 2).then_some(Version(parts))
    }

    /// Si está entre `from` y `until`, ambos incluidos. Sin límite, todo vale.
    pub fn within(&self, from: Option<&str>, until: Option<&str>) -> bool {
        let limit = |t: &str| Version::parse(t);
        from.and_then(limit).is_none_or(|v| *self >= v) && until.and_then(limit).is_none_or(|v| *self <= v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_ordenan_por_numeros_y_no_por_letras() {
        let v = |t| Version::parse(t).unwrap();
        assert!(v("1.21.9") < v("1.21.11"));
        assert!(v("1.21") < v("1.21.1"));
        assert!(v("1.21.11") < v("26.1"));
        assert!(v("1.21.10").within(Some("1.21.9"), Some("1.21.10")));
        assert!(!v("1.21.11").within(Some("1.21.9"), Some("1.21.10")));
        for raro in ["1.21-rc1", "24w14a", "26.4.1-pre-2", "", "26"] {
            assert_eq!(Version::parse(raro), None, "{raro}");
        }
    }
}
