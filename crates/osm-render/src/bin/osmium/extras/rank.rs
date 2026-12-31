//! What osmium adds to the ranking screen's loop.
use super::*;

/// Quick Retry held on the ranking screen of a play that has the Retry button: the hold, fade and sound of a play's, then true, to leave as
/// that button does. `keys`: the keyboard is the screen's (no overlay or text box has it).
pub(super) fn quick_retry(
    win: &Window,
    ctx: &Ctx,
    rk: &osm_render::ranking::Ranking,
    keys: bool,
    now: f64,
    last: &mut f64,
) -> bool {
    let listen = keys && rk.can_retry() && !ctx.opts_took.get() && !ctx.chat.borrow().visible();
    if !ctx.retry_hold(win, listen, now, last) {
        return false;
    }
    // (on the engine that outlives the screen, centred as in play)
    if let Some(s) = ctx.bank.named("pause-retry-click") {
        ctx.ui_sfx.hits(vec![osm_audio::Hit {
            rate: 1.0,
            t: 0.0,
            s,
            vol: 1.0,
            pan: 0.0,
        }])
    }
    ctx.notice.borrow_mut().clear(now);
    true
}
