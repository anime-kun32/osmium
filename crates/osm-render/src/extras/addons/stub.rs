//! No add-ons on this platform (the browser and Wii U builds have no Lua): every hook does nothing.
use super::*;
use crate::draw::Canvas;
use std::path::Path;

pub fn supported() -> bool {
    false
}
pub fn load(_: &Path, _: &dyn Fn(&str) -> Option<String>) -> Vec<Out> {
    vec![]
}
pub fn sync(_: &dyn Fn(&str) -> Option<String>) -> Vec<Out> {
    vec![]
}
pub fn listing() -> Vec<Listing> {
    vec![]
}
pub fn options() -> Vec<OptionDecl> {
    vec![]
}
pub fn mods() -> Vec<ModDecl> {
    vec![]
}
pub fn rulesets() -> Vec<(String, String)> {
    vec![]
}
pub fn button(_: &str, _: &dyn Fn(&str) -> Option<String>) -> Vec<Out> {
    vec![]
}
pub fn strings(_: &str, _: &mut [(String, String)]) {}
pub fn frame(_: &mut Canvas, _: &FrameInput) -> Vec<Out> {
    vec![]
}
pub fn set_logo_animation(_: bool) {}
pub fn osmium_logo() -> bool {
    false
}
pub fn logo_animated() -> bool {
    false
}
pub fn logo_frame(_: &LogoFrame) -> Option<LogoDraw> {
    None
}
pub fn beatmap(_: &mut osm_beatmap::Beatmap, _: i32, _: i32, _: i32) -> bool {
    false
}
pub fn play_start(_: PlayInfo, _: bool) {}
pub fn set_mod_on(_: &str, _: bool) {}
pub fn played_mods() -> Vec<RecordedMod> {
    vec![]
}
pub fn set_replay_mods(_: Option<Vec<RecordedMod>>) {}
pub fn missing_mods(_: &[RecordedMod]) -> Vec<String> {
    vec![]
}
pub fn play_update(_: PlayInfo) {}
pub fn judgement(_: &osm_beatmap::judge::Event) {}
pub fn play_end(_: bool) {}
pub fn take_fail() -> bool {
    false
}
pub fn altered() -> bool {
    false
}
pub fn reset_altered() {}
pub fn ruleset_start(_: &str, _: &osm_beatmap::Beatmap, _: i32, _: i32) -> bool {
    false
}
pub fn ruleset_frame(_: &mut Canvas, _: &FrameInput, _: f64) -> RulesetStep {
    RulesetStep { done: true }
}
pub fn ruleset_end(_: bool) -> (Option<String>, Vec<Out>) {
    (None, vec![])
}
