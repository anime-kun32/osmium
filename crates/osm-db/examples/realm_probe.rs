// dev aid: print a Realm file's tables (with `cols`: their columns). usage: realm_probe <file.realm> [cols]
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let r = osm_db::realm::Realm::open(std::fs::read(&a[0]).unwrap()).unwrap();
    for n in r.table_names().map(String::from).collect::<Vec<_>>() {
        let t = r.table(&n).unwrap();
        println!("{n}: {} rows", t.rows().map_or(0, |v| v.len()));
        if a.len() > 1 {
            for c in &t.columns {
                println!(
                    "    {} type {} nullable {} list {}",
                    c.name,
                    c.kind(),
                    c.nullable(),
                    c.list()
                )
            }
        }
    }
}
