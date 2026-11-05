// usage: names <dll> <substring> — list built-in resources whose name contains the substring, with image sizes
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let r = osm_assets::Resources::open(&a[0]).unwrap();
    let mut n: Vec<_> = r.names().filter(|n| n.contains(&a[1])).collect();
    n.sort();
    for x in n {
        println!("{x} {:?}", r.image(x).map(|i| (i.w, i.h)));
    }
}
