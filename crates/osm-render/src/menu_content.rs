//! The title screen's online images: `<assets root>/menu-content.json` lists banners (image + link + optional begin / expiry
//! dates) that stable shows at the bottom centre of the main menu, one at a time.
use crate::account::Json;

#[derive(Clone, Debug, PartialEq)]
pub struct MenuImage {
    pub image: String,
    pub url: String,
    /// unix ms
    pub begins: Option<i64>,
    pub expires: Option<i64>,
}

impl MenuImage {
    /// Begun (or no start) and not expired (or no end), `now` in unix ms.
    pub fn is_current(&self, now: i64) -> bool {
        self.begins.is_none_or(|b| b < now) && self.expires.is_none_or(|e| e > now)
    }
}

/// `{"images":[{"image":…,"url":…,"begins":…,"expires":…}, …]}`; None when it isn't that JSON. A missing / null field reads as
/// empty / no date, as the client's JSON reader leaves the defaults.
pub fn parse(s: &str) -> Option<Vec<MenuImage>> {
    let Json::Obj(root) = Json::parse(s.trim_start_matches('\u{feff}'))? else {
        return None;
    };
    let get =
        |o: &[(String, Json)], k: &str| o.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let text = |v: Option<Json>| match v {
        Some(Json::Str(s)) => Some(s),
        None | Some(Json::Null) => Some(String::new()),
        _ => None,
    };
    let date = |v: Option<Json>| match v {
        Some(Json::Str(s)) => parse_date(&s).map(Some),
        None | Some(Json::Null) => Some(None),
        _ => None,
    };
    match get(&root, "images") {
        None | Some(Json::Null) => Some(vec![]),
        Some(Json::Arr(a)) => a
            .into_iter()
            .map(|i| {
                let Json::Obj(o) = i else { return None };
                Some(MenuImage {
                    image: text(get(&o, "image"))?,
                    url: text(get(&o, "url"))?,
                    begins: date(get(&o, "begins"))?,
                    expires: date(get(&o, "expires"))?,
                })
            })
            .collect(),
        _ => None,
    }
}

/// ISO 8601 `YYYY-MM-DDTHH:MM:SS[.fff][Z|±HH:MM]` to unix ms.
// shortcut: a date without an offset is read as UTC (the client would take it as local time), upgrade if the feed ever sends one
fn parse_date(s: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, sec) = (
        n(0..4)?,
        n(5..7)?,
        n(8..10)?,
        n(11..13)?,
        n(14..16)?,
        n(17..19)?,
    );
    let mut rest = &s[19..];
    let mut ms = 0;
    if let Some(f) = rest.strip_prefix('.') {
        let digits = f.bytes().take_while(u8::is_ascii_digit).count();
        ms = format!("{:0<3}", &f[..digits.min(3)]).parse().ok()?;
        rest = &f[digits..];
    }
    let off = match rest {
        "" | "Z" => 0,
        _ => {
            let sign = if rest.starts_with('-') { -1 } else { 1 };
            sign * (rest.get(1..3)?.parse::<i64>().ok()? * 60
                + rest.get(4..6)?.parse::<i64>().ok()?)
        }
    };
    Some(
        ((crate::chat::days_from_civil(y, mo, d) * 24 + h) * 60 + mi - off) * 60_000
            + sec * 1000
            + ms,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feed_and_dates() {
        let s = r#"{"images":[{"image":"https://assets.ppy.sh/main-menu/a@2x.png","url":"https://osu.ppy.sh/x","IsCurrent":true,"begins":null,"expires":"2026-12-11T18:00:00+00:00"},{"image":"b.png","url":"","begins":"2026-12-01T00:00:00.5Z"}]}"#;
        let v = parse(s).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].expires, Some(1_797_012_000_000));
        assert_eq!(v[1].begins, Some(1_796_083_200_500));
        assert!(v[0].is_current(1_797_011_999_999) && !v[0].is_current(1_797_012_000_000));
        assert!(!v[1].is_current(1_796_083_200_500) && v[1].is_current(1_796_083_200_501));
        assert_eq!(
            parse_date("2026-12-11T20:00:00+02:00"),
            Some(1_797_012_000_000)
        );
        assert_eq!(parse("{}").unwrap(), vec![]);
        assert!(parse("<html>").is_none());
    }
}
