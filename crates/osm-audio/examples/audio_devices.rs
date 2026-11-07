// dev aid: the output devices the options list (normal and compatibility mode)
fn main() {
    for compat in [false, true] {
        osm_audio::set_output("", compat);
        println!("compat {compat}: {:?}", osm_audio::output_devices());
    }
}
