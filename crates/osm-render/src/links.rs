//! Chat text's links, as stable formats them before showing a message: `[url text]` and `(text)[url]` become their text, `[[page]]`
//! a "wiki:page" link, bare http(s) URLs, editor timestamps ("00:12:345 (1,2)") and channel names become links where they stand, and
//! emoji (U+1F400..U+1F64F) turn into blank room for their sprite. Indices count characters of the formatted text.

/// A link: where it points, and the characters of the text it covers.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub url: String,
    pub index: usize,
    pub len: usize,
}

/// The text as shown and its links.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Formatted {
    pub text: String,
    pub links: Vec<Link>,
}

/// One pattern match: where (characters), how long, the shown text and the link target.
struct Hit {
    at: usize,
    len: usize,
    display: String,
    url: String,
}

/// Replaces each match with its display text (trimmed), unless empty or overlapping a link already made; later links shift.
fn replace(f: &mut Formatted, hits: Vec<Hit>) {
    let mut shift = 0isize;
    for h in hits {
        let (display, url) = (h.display.trim().to_string(), h.url.trim().to_string());
        let index = (h.at as isize - shift) as usize;
        let end = index + h.len;
        if display.is_empty()
            || url.is_empty()
            || f.links.iter().any(|l| {
                (l.index <= index && l.index + l.len >= end)
                    || (index <= l.index && end >= l.index + l.len)
            })
        {
            continue;
        }
        let mut chars: Vec<char> = f.text.chars().collect();
        let dl = display.chars().count();
        let delta = h.len as isize - dl as isize;
        chars.splice(index..end, display.chars());
        f.text = chars.into_iter().collect();
        for l in &mut f.links {
            if l.index > index {
                l.index = (l.index as isize - delta) as usize
            }
        }
        f.links.push(Link {
            url,
            index,
            len: dl,
        });
        shift += delta;
    }
}

fn is_scheme(c: char) -> bool {
    c.is_ascii_lowercase()
}

/// `scheme://` then non-space characters, starting at `i`: the end of the scheme's "://" and of the run.
fn url_run(c: &[char], i: usize) -> Option<(usize, usize)> {
    let mut j = i;
    while j < c.len() && is_scheme(c[j]) {
        j += 1
    }
    if j == i || c.get(j..j + 3) != Some(&[':', '/', '/']) {
        return None;
    }
    let mut k = j + 3;
    while k < c.len() && c[k] != ' ' {
        k += 1
    }
    (k > j + 3).then_some((j + 3, k))
}

/// `[scheme://url text]`, the text's brackets balanced.
fn new_links(c: &[char]) -> Vec<Hit> {
    let mut out = vec![];
    let mut i = 0;
    while i < c.len() {
        if c[i] == '[' {
            if let Some((_, end)) = url_run(c, i + 1).filter(|&(_, e)| c.get(e) == Some(&' ')) {
                let mut depth = 0i32;
                let mut k = end + 1;
                let mut close = None;
                while k < c.len() {
                    match c[k] {
                        '[' => depth += 1,
                        ']' if depth == 0 => {
                            close = Some(k);
                            break;
                        }
                        ']' => depth -= 1,
                        _ => {}
                    }
                    k += 1;
                }
                if let Some(k) = close {
                    out.push(Hit {
                        at: i,
                        len: k + 1 - i,
                        display: c[end + 1..k].iter().collect(),
                        url: c[i + 1..end].iter().collect(),
                    });
                    i = k + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// `(text)[scheme://url]` (the url runs to the last ']' before a space).
fn old_links(c: &[char]) -> Vec<Hit> {
    let mut out = vec![];
    let mut i = 0;
    while i < c.len() {
        if c[i] == '(' {
            if let Some(p) = (i + 1..c.len()).find(|&k| c[k] == ')') {
                if c.get(p + 1) == Some(&'[') {
                    if let Some((_, run_end)) = url_run(c, p + 2) {
                        if let Some(b) = (p + 2..run_end).rev().find(|&k| c[k] == ']') {
                            if b > p + 2 && url_run(c, p + 2).is_some_and(|(s, _)| b > s) {
                                out.push(Hit {
                                    at: i,
                                    len: b + 1 - i,
                                    display: c[i + 1..p].iter().collect(),
                                    url: c[p + 2..b].iter().collect(),
                                });
                                i = b + 1;
                                continue;
                            }
                        }
                    }
                }
            }
        }
        i += 1;
    }
    out
}

/// `[[page]]`
fn wiki_links(c: &[char]) -> Vec<Hit> {
    let mut out = vec![];
    let mut i = 0;
    while i + 1 < c.len() {
        if c[i] == '[' && c[i + 1] == '[' {
            if let Some(k) = (i + 2..c.len())
                .find(|&k| c[k] == ']')
                .filter(|&k| k > i + 2 && c.get(k + 1) == Some(&']'))
            {
                let page: String = c[i + 2..k].iter().collect();
                out.push(Hit {
                    at: i,
                    len: k + 2 - i,
                    display: format!("wiki:{page}"),
                    url: format!("https://osu.ppy.sh/wiki/{page}"),
                });
                i = k + 2;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Bare http(s) URLs: a domain (with a port) and a path / query / fragment of URL characters. One opened by an unclosed '(' before it
/// loses a trailing ')'.
fn bare_urls(f: &mut Formatted) {
    let c: Vec<char> = f.text.chars().collect();
    let lower: Vec<char> = c.iter().map(|x| x.to_ascii_lowercase()).collect();
    let path_char = |x: char| x.is_ascii_alphanumeric() || "$_.+!*',;:()@&~=/-%?#".contains(x);
    let mut i = 0;
    let mut open_paren: Option<usize> = None;
    while i < c.len() {
        match c[i] {
            '(' => open_paren = Some(i),
            ')' => open_paren = None,
            _ => {}
        }
        let starts = lower[i..].starts_with(&['h', 't', 't', 'p', ':', '/', '/'])
            || lower[i..].starts_with(&['h', 't', 't', 'p', 's', ':', '/', '/']);
        if !starts {
            i += 1;
            continue;
        }
        let mut j = i + if lower[i + 4] == 's' { 8 } else { 7 };
        let dom = j;
        while j < c.len() && (c[j].is_ascii_alphanumeric() || c[j] == '.' || c[j] == '-') {
            j += 1
        }
        while j > dom && (c[j - 1] == '.' || c[j - 1] == '-') {
            j -= 1
        }
        if j == dom || !c[dom..j].iter().any(|x| x.is_ascii_alphabetic()) {
            i += 1;
            continue;
        }
        if c.get(j) == Some(&':') && c.get(j + 1).is_some_and(|x| x.is_ascii_digit()) {
            j += 1;
            while j < c.len() && c[j].is_ascii_digit() {
                j += 1
            }
        }
        while j < c.len() && path_char(c[j]) {
            j += 1
        }
        let mut len = j - i;
        if open_paren.is_some() && c[j - 1] == ')' {
            len -= 1
        }
        f.links.push(Link {
            url: c[i..i + len].iter().collect(),
            index: i,
            len,
        });
        open_paren = None;
        i = j;
    }
}

/// Editor timestamps: "mm:ss:mmm" (two or three digits last), a space, then everything up to a '-'.
fn timestamps(c: &[char]) -> Vec<Hit> {
    let d = |k: usize| c.get(k).is_some_and(|x| x.is_ascii_digit());
    let mut out = vec![];
    let mut i = 0;
    while i < c.len() {
        if d(i)
            && d(i + 1)
            && c.get(i + 2) == Some(&':')
            && d(i + 3)
            && d(i + 4)
            && c.get(i + 5) == Some(&':')
            && d(i + 6)
            && d(i + 7)
        {
            let mut j = i + 8;
            if d(j) {
                j += 1
            }
            if c.get(j) == Some(&' ') {
                let mut k = j + 1;
                while k < c.len() && c[k] != '-' {
                    k += 1
                }
                let s: String = c[i..k].iter().collect();
                out.push(Hit {
                    at: i,
                    len: k - i,
                    display: s.clone(),
                    url: format!("osu://edit/{s}"),
                });
                i = k;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// "#" + letters + letters or digits (at least two characters).
fn channels(c: &[char]) -> Vec<Hit> {
    let mut out = vec![];
    let mut i = 0;
    while i < c.len() {
        if c[i] == '#' && c.get(i + 1).is_some_and(|x| x.is_ascii_alphabetic()) {
            let mut j = i + 1;
            while j < c.len() && c[j].is_ascii_alphabetic() {
                j += 1
            }
            // the letters may end early to leave one for the alphanumeric part
            while j < c.len() && c[j].is_ascii_alphanumeric() {
                j += 1
            }
            if j - i >= 3 {
                let s: String = c[i..j].iter().collect();
                out.push(Hit {
                    at: i,
                    len: j - i,
                    display: s.clone(),
                    url: format!("osu://chan/{s}"),
                });
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// An emoji stable has a sprite for: U+1F400..U+1F64F.
pub fn is_emoji(c: char) -> bool {
    ('\u{1F400}'..='\u{1F64F}').contains(&c)
}

/// The emoji's sprite number (`emoji-<n>`): its UTF-16 low surrogate.
pub fn emoji_code(c: char) -> u32 {
    ((c as u32 - 0x10000) & 0x3ff) | 0xdc00
}

/// stable's `LinkFormatter.Format`; each emoji becomes `space` blank characters (U+0000 in stable; here spaces, which take room) with a
/// link to the emoji itself.
pub fn format(input: &str, space: usize) -> Formatted {
    let mut f = Formatted {
        text: input.to_string(),
        links: vec![],
    };
    for pass in 0..2 {
        let c: Vec<char> = f.text.chars().collect();
        let hits = if pass == 0 {
            new_links(&c)
        } else {
            old_links(&c)
        };
        replace(&mut f, hits);
    }
    let c: Vec<char> = f.text.chars().collect();
    replace(&mut f, wiki_links(&c));
    bare_urls(&mut f);
    let c: Vec<char> = f.text.chars().collect();
    replace(&mut f, timestamps(&c));
    let c: Vec<char> = f.text.chars().collect();
    replace(&mut f, channels(&c));
    let c: Vec<char> = f.text.chars().collect();
    let hits = c
        .iter()
        .enumerate()
        .filter(|(_, &x)| is_emoji(x))
        .map(|(i, &x)| Hit {
            at: i,
            len: 1,
            display: " ".repeat(space.max(1)),
            url: x.to_string(),
        })
        .collect();
    // (blank display text: the replacement keeps its spaces, unlike other links)
    replace_raw(&mut f, hits);
    f
}

/// `replace` without trimming the display text.
fn replace_raw(f: &mut Formatted, hits: Vec<Hit>) {
    let mut shift = 0isize;
    for h in hits {
        let index = (h.at as isize + shift) as usize;
        let dl = h.display.chars().count();
        let mut chars: Vec<char> = f.text.chars().collect();
        chars.splice(index..index + h.len, h.display.chars());
        f.text = chars.into_iter().collect();
        for l in &mut f.links {
            if l.index > index {
                l.index = l.index + dl - h.len
            }
        }
        f.links.push(Link {
            url: h.url,
            index,
            len: dl,
        });
        shift += dl as isize - h.len as isize;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_like_stable() {
        let f = format("see [https://osu.ppy.sh/b/1 this map] now", 2);
        assert_eq!(f.text, "see this map now");
        assert_eq!(
            f.links,
            vec![Link {
                url: "https://osu.ppy.sh/b/1".into(),
                index: 4,
                len: 8
            }]
        );
        let f = format(
            "(old)[http://a.com/x] and https://example.com/path?a=1 ok",
            2,
        );
        assert_eq!(f.text, "old and https://example.com/path?a=1 ok");
        assert_eq!(
            f.links[0],
            Link {
                url: "http://a.com/x".into(),
                index: 0,
                len: 3
            }
        );
        assert_eq!(
            f.links[1],
            Link {
                url: "https://example.com/path?a=1".into(),
                index: 8,
                len: 28
            }
        );
        let f = format("go to #osu or [[Rules]]", 2);
        assert_eq!(f.text, "go to #osu or wiki:Rules");
        assert!(f
            .links
            .iter()
            .any(|l| l.url == "osu://chan/#osu" && l.index == 6 && l.len == 4));
        assert!(f
            .links
            .iter()
            .any(|l| l.url == "https://osu.ppy.sh/wiki/Rules" && l.index == 14));
        let f = format("(see https://a.com/x)", 2);
        assert_eq!(f.links[0].url, "https://a.com/x");
        let f = format("00:12:345 (1,2) - fix", 2);
        assert_eq!(
            f.links[0],
            Link {
                url: "osu://edit/00:12:345 (1,2)".into(),
                index: 0,
                len: 15
            }
        );
        let f = format("hi \u{1F604}!", 3);
        assert_eq!(f.text, "hi    !");
        assert_eq!(
            (f.links[0].index, f.links[0].len, emoji_code('\u{1F604}')),
            (3, 3, 56836)
        );
    }
}
