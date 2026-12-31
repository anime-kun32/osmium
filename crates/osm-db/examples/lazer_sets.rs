// dev aid: the beatmap sets of a lazer `client.realm` (a copy is fine) as JSON lines: online id, status, artist, title, creator,
// difficulties [name, ruleset], files [name, hash], audio, preview. usage: lazer_sets <client.realm>
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let sets = osm_db::lazer::read_sets(std::fs::read(&a[0]).unwrap()).unwrap();
    let q = |s: &str| format!("{s:?}");
    for s in sets {
        let diffs: Vec<String> = s
            .diffs
            .iter()
            .map(|(n, m)| format!("[{},{m}]", q(n)))
            .collect();
        let mut files: Vec<String> = s
            .files
            .iter()
            .map(|(n, h)| format!("[{},{}]", q(n), q(h)))
            .collect();
        files.sort();
        println!("{{\"online\":{},\"status\":{},\"artist\":{},\"title\":{},\"creator\":{},\"diffs\":[{}],\"files\":[{}],\"audio\":{},\"preview\":{}}}",
            s.online_id, s.status, q(&s.artist), q(&s.title), q(&s.creator), diffs.join(","), files.join(","), q(&s.audio), s.preview);
    }
}
