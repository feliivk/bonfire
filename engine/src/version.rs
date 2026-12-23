//! Game versions like "1.21.11" or "26.4.1".

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(Vec<u32>);

impl Version {
    /// `None` if it is not a final version: "1.21-rc1", "24w14a"…
    pub fn parse(text: &str) -> Option<Version> {
        let parts = text.split('.').map(|p| p.parse().ok()).collect::<Option<Vec<u32>>>()?;
        (parts.len() >= 2).then_some(Version(parts))
    }

    /// Whether it is between `from` and `until`, both included. With no limit, anything goes.
    pub fn within(&self, from: Option<&str>, until: Option<&str>) -> bool {
        let limit = |t: &str| Version::parse(t);
        from.and_then(limit).is_none_or(|v| *self >= v) && until.and_then(limit).is_none_or(|v| *self <= v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_sort_by_numbers_and_not_by_letters() {
        let v = |t| Version::parse(t).unwrap();
        assert!(v("1.21.9") < v("1.21.11"));
        assert!(v("1.21") < v("1.21.1"));
        assert!(v("1.21.11") < v("26.1"));
        assert!(v("1.21.10").within(Some("1.21.9"), Some("1.21.10")));
        assert!(!v("1.21.11").within(Some("1.21.9"), Some("1.21.10")));
        for odd in ["1.21-rc1", "24w14a", "26.4.1-pre-2", "", "26"] {
            assert_eq!(Version::parse(odd), None, "{odd}");
        }
    }
}
