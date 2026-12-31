//! Prints osmium's curve and easing maths as raw IEEE bits, in the same format as the stable-side twin,
//! so `rust-anything app replay` can diff the two byte for byte.
//!   ease <type> <t> <b> <c> <d> | bezier x,y ... | bezier-wrong x,y ... | catmull x,y x,y x,y x,y <t> | circle x,y x,y x,y
use osm_beatmap::{curve::raw, storyboard::ease};
use std::process::ExitCode;

fn p(s: &str) -> (f32, f32) {
    let (x, y) = s.split_once(',').expect("point is x,y");
    (x.parse().expect("x"), y.parse().expect("y"))
}
fn hf(f: f32) -> String {
    format!("{:08x}", f.to_bits())
}
fn hd(d: f64) -> String {
    format!("{:016x}", d.to_bits())
}
fn hv((x, y): (f32, f32)) -> String {
    format!("{} {}", hf(x), hf(y))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = &args[1..];
    let pts = || rest.iter().map(|s| p(s)).collect::<Vec<_>>();
    match args[0].as_str() {
        "ease" => {
            let n: Vec<f64> = rest[1..]
                .iter()
                .map(|s| s.parse().expect("number"))
                .collect();
            println!(
                "{}",
                hd(ease(rest[0].parse().expect("type"), n[0], n[1], n[2], n[3]))
            );
        }
        "bezier" => raw::bezier_adaptive(&pts())
            .into_iter()
            .for_each(|v| println!("{}", hv(v))),
        "bezier-wrong" => raw::bezier_fixed(&pts())
            .into_iter()
            .for_each(|v| println!("{}", hv(v))),
        "catmull" => println!(
            "{}",
            hv(raw::catmull_rom(
                [p(&rest[0]), p(&rest[1]), p(&rest[2]), p(&rest[3])],
                rest[4].parse().expect("t")
            ))
        ),
        "circle" => {
            let (o, r, s, e) = raw::circle_through(p(&rest[0]), p(&rest[1]), p(&rest[2]));
            println!("{} {} {} {}", hv(o), hf(r), hd(s), hd(e));
        }
        _ => {
            eprintln!("unknown command");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
