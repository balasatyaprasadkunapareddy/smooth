//! Quick settings (Control Center): iOS-style Liquid Glass cluster, in-place Wi-Fi / Bluetooth /
//! Sound / Power popups, editable tiles (including Airplane mode), and full iOS Now Playing panel.
use super::bar::{battery_glyph, is_spotify, music_color, net_glyph, percent, volume_glyph, SPOTIFY_GREEN};
use crate::state::*;
use crate::ui::*;
use smooth_core::date::countdown;
use smooth_core::i18n::tr;
use smooth_core::{rect, Rect};
use smooth_platform::power::Mode;
use std::rc::Rc;

const W: f32 = 384.0;
const PAD: f32 = 16.0;
const TRAY_COLS: usize = 8;

/// All customizable Control Center tiles: `(id, label_key)`.
const TILE_CATALOG: [(&str, &str); 12] = [
    ("airplane", "Airplane mode"),
    ("quiet", "Quiet"),
    ("focus", "Focus"),
    ("theme", "Dark"),
    ("screenshot", "Screenshot"),
    ("picker", "Colour picker"),
    ("night", "Night light"),
    ("cast", "Cast"),
    ("access", "Accessibility"),
    ("taskmgr", "Task Manager"),
    ("lock", "Lock"),
    ("settings", "Settings"),
];

fn tray(st: &State) -> Vec<usize> {
    st.tray.iter().enumerate().filter(|(_, i)| !i.hidden && !i.of_windows() && i.image.is_some()).map(|(i, _)| i).collect()
}
fn brightness(st: &State, ctx: Ctx) -> Option<&smooth_platform::power::Screen> {
    st.screens.iter().find(|s| s.monitor == ctx.monitor).or(st.screens.first())
}
fn enabled_tiles(st: &State) -> Vec<&str> {
    let mut v: Vec<&str> = st.cfg.home.quick_tiles.iter().map(|s| s.as_str()).filter(|id| TILE_CATALOG.iter().any(|t| t.0 == *id)).collect();
    if v.is_empty() {
        v.extend(["airplane", "quiet", "focus", "theme"]);
    }
    v
}

pub fn size(st: &State, ctx: Ctx, q: Quick) -> (f32, f32) {
    let h = match q {
        Quick::Main => {
            let tile_rows = enabled_tiles(st).len().div_ceil(4).max(1) as f32;
            let n = tray(st).len().div_ceil(TRAY_COLS) as f32;
            // Exact reference proportions: header + 2 wide pills + media/vertical-sliders + DND/mode row + circle grid.
            PAD * 2.0 + 34.0 + 12.0 + 62.0 + 12.0 + 154.0 + 12.0 + 56.0 + 14.0 + tile_rows * 78.0 + if n > 0.0 { 28.0 + n * 42.0 + 6.0 } else { 0.0 } + 6.0
        }
        Quick::Wifi | Quick::Bluetooth => 440.0,
        Quick::Sound => (PAD * 2.0 + 48.0 + 28.0 + st.sound.devices.len() as f32 * 44.0 + 44.0 + st.sound.sessions.len().max(1) as f32 * 56.0).min(620.0),
        Quick::Power => PAD * 2.0 + 48.0 + if st.battery.is_some() { 76.0 } else { 0.0 } + if st.mode.is_some() { 28.0 + 40.0 + 12.0 } else { 0.0 } + 28.0 + st.plans.len() as f32 * 42.0 + 44.0,
        Quick::Media => 596.0f32.min(ctx.h - 24.0),
        Quick::Edit => (PAD * 2.0 + 48.0 + TILE_CATALOG.len() as f32 * 42.0 + 12.0 + 38.0).min(ctx.h - 24.0),
    };
    (W, h.min(ctx.h - 24.0))
}

pub fn draw(ui: &mut Ui, q: Quick) {
    let a = ui.p.area().inset(PAD, PAD);
    match q {
        Quick::Main => main(ui, a),
        Quick::Wifi => wifi(ui, a),
        Quick::Bluetooth => bluetooth(ui, a),
        Quick::Sound => {
            let mut a = a;
            let st = ui.st;
            head(ui, &mut a, tr("Sound"), Some((!st.sound.muted, Act::Mute)));
            ui.out.body = Some((a, 28.0 + st.sound.devices.len() as f32 * 44.0 + 44.0 + st.sound.sessions.len().max(1) as f32 * 56.0));
        }
        Quick::Power => power(ui, a),
        Quick::Media => full_media(ui, a),
        Quick::Edit => edit_tiles(ui, a),
    }
}

fn head(ui: &mut Ui, a: &mut Rect, title: &str, switch: Option<(bool, Act)>) {
    let mut h = a.cut_top(36.0);
    a.cut_top(12.0);
    ui.icon_button(h.cut_left(34.0).center(32.0, 32.0), g::BACK, tr("Back"), Act::Open(What::Quick(Quick::Main)));
    h.cut_left(8.0);
    if let Some((on, act)) = switch {
        ui.toggle(h.cut_right(46.0), on, title, act);
    }
    ui.text(title, h, 15.0, 600, ui.c.text);
}

/// Subtle frosted liquid-glass surface fill used on Control Center capsules, orbs, and cards.
fn glass_fill(ui: &mut Ui, r: Rect, q: f32) {
    let c = ui.c;
    if c.dark {
        ui.p.fill(r, q, c.card);
    } else {
        ui.p.fill_gradient(
            r,
            q,
            &[
                (0.0, smooth_core::color::Color::WHITE.alpha(0.44)),
                (1.0, smooth_core::color::Color::WHITE.alpha(0.20)),
            ],
            false,
        );
    }
    ui.p.stroke(r, q, 1.0, c.card_rim());
}

/// Wide full-pill connectivity capsule (exact reference Row 1 style: circle icon left + SSID + status).
#[allow(clippy::too_many_arguments)]
fn wide_pill(ui: &mut Ui, r: Rect, glyph: char, title: &str, sub: &str, on: bool, open: Act, toggle: Option<Act>) {
    let c = ui.c;
    let q = r.h / 2.0;
    glass_fill(ui, r, q);
    let mut a = r.inset(8.0, 0.0);
    let circ = a.cut_left(44.0).center(44.0, 44.0);
    let orb_fill = if on {
        if c.dark { smooth_core::color::Color::WHITE.alpha(0.92) } else { c.accent }
    } else if c.dark {
        smooth_core::color::Color::WHITE.alpha(0.14)
    } else {
        smooth_core::color::Color::BLACK.alpha(0.10)
    };
    let orb_ink = if on {
        if c.dark { smooth_core::color::rgb(0x16161c) } else { c.on_accent }
    } else {
        c.text
    };
    ui.p.circle(circ.cx(), circ.cy(), 22.0, orb_fill);
    if on && !c.dark {
        ui.p.stroke(circ, 22.0, 1.0, smooth_core::color::Color::WHITE.alpha(0.40));
    }
    ui.p.icon(glyph, circ, 18.0, orb_ink);
    a.cut_left(10.0);
    a.cut_right(6.0);
    ui.text(title, rect(a.x, a.cy() - 18.0, a.w, 19.0), 13.0, 600, c.text);
    ui.text(sub, rect(a.x, a.cy() + 1.0, a.w, 16.0), 11.0, 400, c.dim);
    let s = ui.spot(r, &format!("{title}: {sub}"), q, open);
    if let Some(t) = toggle {
        s.alt = t;
    }
}

/// Tall vertical capsule slider (exact reference Row 2 right: glowing fill rises from bottom up).
fn vertical_slider(ui: &mut Ui, r: Rect, value: f32, glyph: char, label: &str, slide: Slide) {
    let c = ui.c;
    let v = value.clamp(0.0, 1.0);
    let q = (r.w / 2.0).min(34.0);
    let track_bg = if c.dark { smooth_core::color::Color::WHITE.alpha(0.14) } else { smooth_core::color::Color::BLACK.alpha(0.14) };
    let fill_col = if c.dark { smooth_core::color::Color::WHITE.alpha(0.92) } else { smooth_core::color::Color::WHITE.alpha(0.95) };
    ui.p.fill(r, q, track_bg);
    if v > 0.02 {
        let fh = (r.h * v).max(r.w * 0.55).min(r.h);
        let fill_r = rect(r.x, r.bottom() - fh, r.w, fh);
        ui.p.fill(fill_r, q.min(fh / 2.0), fill_col);
    }
    ui.p.stroke(r, q, 1.0, c.card_rim());
    let ink = if v > 0.22 {
        smooth_core::color::rgb(0x16161c)
    } else if c.dark {
        smooth_core::color::Color::WHITE.alpha(0.85)
    } else {
        c.text
    };
    ui.p.icon(glyph, rect(r.x, r.bottom() - 48.0, r.w, 36.0), 19.0, ink);
    let s = ui.spot(r, label, q, Act::Slide(slide));
    s.role = Role::Slider;
    s.glow = None;
    s.value = v;
}

/// Square Now Playing card matching the reference Row 2 left.
fn mini_media(ui: &mut Ui, r: Rect) {
    let (st, c) = (ui.st, ui.c);
    let mc = music_color(st);
    let has = st.track.is_some();
    if has {
        let base = if c.dark { c.card } else { smooth_core::color::Color::WHITE.alpha(0.28) };
        ui.p.fill_gradient(r, 26.0, &[(0.0, mc.alpha(if c.dark { 0.20 } else { 0.22 })), (1.0, base)], false);
        ui.p.stroke(r, 26.0, 1.0, c.card_rim());
    } else {
        glass_fill(ui, r, 26.0);
    }
    let mut a = r.inset(12.0, 12.0);
    if let Some(t) = &st.track {
        let mut top = a.cut_top(48.0);
        let cov = top.cut_left(46.0).center(44.0, 44.0);
        match &st.cover {
            Some(k) => {
                ui.p.image(&k.1, cov, 11.0, 1.0);
                ui.p.stroke(cov, 11.0, 1.0, smooth_core::color::Color::WHITE.alpha(0.18));
            }
            None => {
                ui.p.fill(cov, 11.0, c.track);
                ui.picture(&IconRef::App(t.app.clone()), cov.center(26.0, 26.0));
            }
        }
        // Output / Cast circle button top-right (opens Sound popup!).
        let out_b = top.cut_right(28.0).center(26.0, 26.0);
        ui.p.circle(out_b.cx(), out_b.cy(), 13.0, if c.dark { smooth_core::color::Color::WHITE.alpha(0.14) } else { smooth_core::color::Color::BLACK.alpha(0.08) });
        ui.p.icon(g::CAST, out_b, 12.0, c.text);
        ui.spot(r, &format!("{} – {}", t.title, t.artist), 26.0, Act::Open(What::Quick(Quick::Media)));
        ui.spot(out_b, tr("Sound"), 13.0, Act::Open(What::Quick(Quick::Sound)));
        a.cut_top(6.0);
        ui.text(&t.title, a.cut_top(20.0), 13.0, 600, c.text);
        ui.text(if t.artist.is_empty() { tr("Unknown artist") } else { &t.artist }, a.cut_top(16.0), 11.2, 400, c.dim);
        let row = a.cut_bottom(32.0);
        let m = row.center(120.0, 32.0);
        use smooth_platform::media::Cmd;
        let [p, k, n] = [0.0, 44.0, 88.0].map(|x| rect(m.x + x, m.y, 32.0, 32.0));
        if t.can_prev {
            ui.p.icon(g::PREV, p, 15.0, c.text);
            ui.spot(p, tr("Previous"), 16.0, Act::Media(Cmd::Prev));
        }
        ui.p.icon(if t.playing { g::PAUSE } else { g::PLAY }, k, 18.0, c.text);
        ui.spot(k, if t.playing { tr("Pause") } else { tr("Play") }, 16.0, Act::Media(Cmd::Toggle));
        if t.can_next {
            ui.p.icon(g::NEXT, n, 15.0, c.text);
            ui.spot(n, tr("Next"), 16.0, Act::Media(Cmd::Next));
        }
    } else {
        ui.spot(r, tr("Now playing"), 26.0, Act::Open(What::Quick(Quick::Media)));
        let ic = a.cut_top(68.0).center(46.0, 46.0);
        ui.p.circle(ic.cx(), ic.cy(), 23.0, c.track);
        ui.p.icon(g::PLAY, ic, 17.0, c.dim);
        ui.center(tr("Not playing"), a.cut_top(22.0), 12.5, 600, c.dim);
        ui.center("Spotify / Media", a.cut_top(16.0), 10.5, 400, c.faint);
    }
}

/// Exact iOS-style full Now Playing Spotify panel with clean alignment, typography, and working volume bar.
fn full_media(ui: &mut Ui, a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let mc = music_color(st);
    let area = ui.p.area();
    if st.track.is_some() {
        ui.p.fill_gradient(
            area,
            28.0,
            &[
                (0.0, mc.alpha(if c.dark { 0.22 } else { 0.16 })),
                (0.58, smooth_core::color::Color::BLACK.alpha(if c.dark { 0.14 } else { 0.0 })),
                (1.0, smooth_core::color::Color::BLACK.alpha(if c.dark { 0.24 } else { 0.0 })),
            ],
            false,
        );
    }
    let mut a = a.inset(6.0, 2.0);
    // Top bar: Back arrow on left, Home / switch player on right.
    let mut top = a.cut_top(30.0);
    ui.icon_button(top.cut_left(32.0).center(30.0, 30.0), g::BACK, tr("Back"), Act::Close);
    let Some(t) = &st.track else {
        ui.empty(a, g::PLAY, tr("Not playing"), "Spotify / Media");
        return;
    };
    ui.icon_button(top.cut_right(32.0).center(30.0, 30.0), g::HOME, tr("Home"), Act::Open(What::Home));
    if t.sources > 1 {
        top.cut_right(4.0);
        ui.icon_button(top.cut_right(32.0).center(30.0, 30.0), g::CAST, tr("Another player"), Act::Media(smooth_platform::media::Cmd::Other));
    }
    a.cut_top(8.0);

    // Reserve exact bottom section FIRST so transport & volume bars NEVER overlap!
    let mut vol_row = a.cut_bottom(24.0);
    a.cut_bottom(12.0);
    let ctrl = a.cut_bottom(52.0);
    a.cut_bottom(10.0);
    let mut times = a.cut_bottom(18.0);
    let line = a.cut_bottom(20.0);
    a.cut_bottom(10.0);
    let artist_r = a.cut_bottom(22.0);
    let title_r = a.cut_bottom(26.0);
    let src_r = a.cut_bottom(18.0);
    a.cut_bottom(12.0);

    // Whatever space remains cleanly fits the dominant rounded-square album artwork centered!
    let art_s = a.w.min(a.h).min(316.0).max(120.0);
    let cover = a.center(art_s, art_s);
    match &st.cover {
        Some(k) => {
            ui.p.image(&k.1, cover, 18.0, 1.0);
            ui.p.stroke(cover, 18.0, 1.0, smooth_core::color::Color::WHITE.alpha(if c.dark { 0.16 } else { 0.35 }));
        }
        None => {
            ui.p.fill(cover, 18.0, c.card);
            ui.p.stroke(cover, 18.0, 1.0, c.card_rim());
            ui.picture(&IconRef::App(t.app.clone()), cover.center((art_s * 0.32).round(), (art_s * 0.32).round()));
        }
    }

    // Source label, bold title, muted artist.
    let src = if is_spotify(&t.app) { "Spotify" } else { "Media" };
    ui.text(src, src_r, 11.5, 600, if is_spotify(&t.app) { SPOTIFY_GREEN.mix(c.text, 0.35) } else { c.faint });
    let t_style = Ui::style(18.5, 700, c.text, smooth_compose::Align::Left);
    if ui.p.measure(&t.title, 18.5, 700) > title_r.w && st.cfg.look.marquee && st.look.animations {
        ui.out.marquee = Some((title_r, t.title.clone(), t_style));
    } else {
        ui.p.text(&t.title, title_r, t_style);
    }
    ui.text(if t.artist.is_empty() { tr("Unknown artist") } else { &t.artist }, artist_r, 14.0, 400, c.dim);

    // Scrubber bar with elapsed left & remaining `-2:10` right.
    let now = t.now();
    if t.duration > 0.0 {
        let bar = rect(line.x, line.cy() - 3.5, line.w, 7.0);
        let v = (now / t.duration).clamp(0.0, 1.0) as f32;
        ui.p.fill(bar, 3.5, if c.dark { smooth_core::color::Color::WHITE.alpha(0.20) } else { smooth_core::color::Color::BLACK.alpha(0.14) });
        let fill_col = if c.dark { smooth_core::color::Color::WHITE.alpha(0.88) } else { c.text };
        ui.p.fill(rect(bar.x, bar.y, (bar.w * v).max(7.0), bar.h), 3.5, fill_col);
        if t.can_seek {
            let s = ui.spot(line, tr("Position"), 0.0, Act::Slide(Slide::Seek));
            s.role = Role::Slider;
            s.glow = None;
            s.value = v;
        }
        let left_s = countdown(now as i64);
        let rem_s = format!("-{}", countdown((t.duration - now).max(0.0) as i64));
        ui.text(&left_s, times.cut_left(64.0), 11.5, 500, c.faint);
        ui.right(&rem_s, times.cut_right(64.0), 11.5, 500, c.faint);
    }

    // Symmetrical centered transport controls + Sound Output button on the right.
    use smooth_platform::media::Cmd;
    ui.icon_button(rect(ctrl.right() - 36.0, ctrl.cy() - 18.0, 36.0, 36.0), g::CAST, tr("Sound"), Act::Open(What::Quick(Quick::Sound)));
    let m = ctrl.center(188.0, 50.0);
    let [p, k, n] = [0.0, 69.0, 138.0].map(|x| rect(m.x + x, m.y, 50.0, 50.0));
    if t.can_prev {
        ui.p.icon(g::PREV, p, 22.0, c.text);
        ui.spot(p, tr("Previous"), 25.0, Act::Media(Cmd::Prev));
    }
    ui.p.icon(if t.playing { g::PAUSE } else { g::PLAY }, k, 27.0, c.text);
    ui.spot(k, if t.playing { tr("Pause") } else { tr("Play") }, 25.0, Act::Media(Cmd::Toggle));
    if t.can_next {
        ui.p.icon(g::NEXT, n, 22.0, c.text);
        ui.spot(n, tr("Next"), 25.0, Act::Media(Cmd::Next));
    }

    // Dedicated non-overlapping bottom volume bar (`speaker-low` mute toggle, full `32px` slider hit zone).
    let mute_r = vol_row.cut_left(26.0);
    ui.p.icon(if st.sound.muted { g::MUTE } else { g::VOLUME[1] }, mute_r, 14.0, if st.sound.muted { c.warn } else { c.faint });
    ui.spot(mute_r, tr("Mute"), 12.0, Act::Mute).role = Role::Toggle(st.sound.muted);
    let max_r = vol_row.cut_right(26.0);
    ui.p.icon(g::VOLUME[3], max_r, 15.0, c.faint);
    let track = vol_row.inset(6.0, 0.0);
    let v = if st.sound.muted { 0.0 } else { st.sound.volume.clamp(0.0, 1.0) };
    let bar = rect(track.x, track.cy() - 3.5, track.w, 7.0);
    ui.p.fill(bar, 3.5, if c.dark { smooth_core::color::Color::WHITE.alpha(0.20) } else { smooth_core::color::Color::BLACK.alpha(0.14) });
    ui.p.fill(rect(bar.x, bar.y, (bar.w * v).max(if v > 0.0 { 7.0 } else { 0.0 }), bar.h), 3.5, if c.dark { smooth_core::color::Color::WHITE.alpha(0.88) } else { c.text });
    let s = ui.spot(track, tr("Volume"), 0.0, Act::Slide(Slide::Volume));
    s.role = Role::Slider;
    s.glow = None;
    s.value = v;
}

fn small(ui: &mut Ui, r: Rect, id: &str, glyph: char, label: &str, on: Option<bool>, act: Act) {
    let c = ui.c;
    let lit = on == Some(true);
    let circ = rect(r.cx() - 26.0, r.y + 2.0, 52.0, 52.0);
    // Match reference: Airplane mode lights up emerald green; active toggles pop sharply in both themes.
    let (fill, ink) = if lit && id == "airplane" {
        (smooth_core::color::rgb(0x34c759), smooth_core::color::Color::WHITE)
    } else if lit {
        if c.dark {
            (smooth_core::color::Color::WHITE.alpha(0.94), smooth_core::color::rgb(0x16161c))
        } else {
            (c.accent, c.on_accent)
        }
    } else {
        (c.card, c.text)
    };
    if !lit && !c.dark {
        glass_fill(ui, circ, 26.0);
    } else {
        ui.p.circle(circ.cx(), circ.cy(), 26.0, fill);
        ui.p.stroke(circ, 26.0, 1.0, if lit { smooth_core::color::Color::WHITE.alpha(if c.dark { 0.18 } else { 0.42 }) } else { c.card_rim() });
    }
    ui.p.icon(glyph, circ, 19.0, ink);
    ui.center(label, rect(r.x + 1.0, circ.bottom() + 4.0, r.w - 2.0, 16.0), 10.4, 500, if lit { c.text } else { c.dim });
    let s = ui.spot(r, label, 22.0, act);
    if let Some(v) = on {
        s.role = Role::Toggle(v);
    }
}

fn tile_spec(st: &State, id: &str) -> Option<(char, String, Option<bool>, Act)> {
    let c = st.pal;
    let focus = st.timer.as_ref().is_some_and(|t| t.focus);
    Some(match id {
        "airplane" => (g::AIRPLANE, tr("Airplane mode").into(), Some(st.net.airplane), Act::Airplane(!st.net.airplane)),
        "quiet" => (g::BELL, tr("Quiet").into(), Some(st.cfg.alerts.do_not_disturb), Act::Set(Rc::new(|c| c.alerts.do_not_disturb ^= true))),
        "focus" => (g::FOCUS, tr("Focus").into(), Some(focus), if focus { Act::TimerStop } else { Act::Focus }),
        "theme" => {
            let dark = c.dark;
            (g::BRUSH, if dark { tr("Dark") } else { tr("Light") }.into(), Some(dark), Act::Set(Rc::new(move |c| c.look.theme = if dark { smooth_core::config::Theme::Light } else { smooth_core::config::Theme::Dark })))
        }
        "screenshot" => (g::PICTURE, tr("Screenshot").into(), None, Act::Url("ms-screenclip:".into())),
        "picker" => (g::PICKER, tr("Colour picker").into(), None, Act::ColorPicker),
        "night" => (g::NIGHT, tr("Night light").into(), None, Act::Url("ms-settings:nightlight".into())),
        "cast" => (g::CAST, tr("Cast").into(), None, Act::Url("ms-settings-connectabledevices:devicediscovery".into())),
        "access" => (g::ACCESS, tr("Accessibility").into(), None, Act::Url("ms-settings:easeofaccess".into())),
        "taskmgr" => (g::SPEED, tr("Task Manager").into(), None, Act::Url("taskmgr.exe".into())),
        "lock" => (g::LOCK, tr("Lock").into(), None, Act::Session(Session::Lock)),
        "settings" => (g::SETTINGS, tr("Settings").into(), None, Act::Open(What::Settings(Page::General))),
        _ => return None,
    })
}

pub fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Efficiency => tr("Efficiency"),
        Mode::Balanced => tr("Balanced"),
        Mode::Performance => tr("Performance"),
    }
}

fn main(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let n = &st.net;

    // Header row: Edit circle left, tiny status icons + battery right, Settings circle far right.
    let mut hdr = a.cut_top(34.0);
    let edit_b = hdr.cut_left(34.0).center(32.0, 32.0);
    glass_fill(ui, edit_b, 16.0);
    ui.p.icon(g::EDIT, edit_b, 13.0, c.text);
    ui.spot(edit_b, tr("Edit"), 16.0, Act::Open(What::Quick(Quick::Edit)));

    let set_b = hdr.cut_right(34.0).center(32.0, 32.0);
    glass_fill(ui, set_b, 16.0);
    ui.p.icon(g::SETTINGS, set_b, 13.5, c.text);
    ui.spot(set_b, tr("Settings"), 16.0, Act::Open(What::Settings(Page::General)));
    hdr.cut_right(10.0);

    if let Some(b) = &st.battery {
        let bt = format!("{}%", b.percent);
        let bw = ui.p.measure(&bt, 11.0, 600) + 28.0;
        let bp = hdr.cut_right(bw).center(bw, 22.0);
        glass_fill(ui, bp, 11.0);
        ui.p.icon(battery_glyph(b), rect(bp.x + 5.0, bp.y, 16.0, bp.h), 13.0, if b.plugged { c.good } else { c.dim });
        ui.text(&bt, rect(bp.x + 22.0, bp.y, bp.w - 26.0, bp.h), 10.8, 600, c.dim);
        hdr.cut_right(6.0);
    }
    if n.wifi == Some(true) {
        ui.p.icon(net_glyph(st), hdr.cut_right(18.0), 12.5, c.dim);
    }
    if n.bluetooth == Some(true) {
        ui.p.icon(g::BLUETOOTH, hdr.cut_right(18.0), 12.5, c.dim);
    }
    a.cut_top(12.0);

    // Row 1: Two wide full-pill connectivity capsules (Wi-Fi with real SSID + Bluetooth/My Devices).
    let row1 = a.cut_top(62.0).columns(2, 12.0);
    let wifi_on = n.wifi.unwrap_or(n.online);
    let wifi_name = if !wifi_on {
        "Wi-Fi"
    } else if !n.name.is_empty() {
        &n.name
    } else if let Some(w) = n.networks.iter().find(|x| x.connected) {
        &w.ssid
    } else {
        "Wi-Fi"
    };
    let wifi_sub = if wifi_on { if n.online { tr("Connected") } else { tr("On") } } else { tr("Off") };
    wide_pill(
        ui,
        row1[0],
        if wifi_on { net_glyph(st) } else { g::WIFI[0] },
        wifi_name,
        wifi_sub,
        wifi_on,
        Act::Open(What::Quick(Quick::Wifi)),
        n.wifi.map(|on| Act::Wifi(!on)),
    );
    let bt_on = n.bluetooth.unwrap_or(false);
    let bt_sub = match n.devices.iter().find(|d| d.connected) {
        _ if n.bluetooth.is_none() || !bt_on => tr("Off"),
        Some(d) => &d.name,
        None => tr("Paired"),
    };
    wide_pill(
        ui,
        row1[1],
        g::BLUETOOTH,
        "Bluetooth",
        bt_sub,
        bt_on,
        Act::Open(What::Quick(Quick::Bluetooth)),
        n.bluetooth.map(|on| Act::Bluetooth(!on)),
    );
    a.cut_top(12.0);

    // Row 2: Square Now Playing card on left + TWO tall vertical Brightness & Volume sliders on right!
    let row2 = a.cut_top(154.0).columns(2, 12.0);
    mini_media(ui, row2[0]);
    let vcols = row2[1].columns(2, 12.0);
    let bright_val = brightness(st, ui.ctx).map_or(0.8, |s| s.level);
    let bright_mon = brightness(st, ui.ctx).map(|s| s.monitor).unwrap_or(ui.ctx.monitor);
    vertical_slider(ui, vcols[0], bright_val, g::SUN, tr("Brightness"), Slide::Brightness(bright_mon));
    vertical_slider(ui, vcols[1], if st.sound.muted { 0.0 } else { st.sound.volume }, volume_glyph(st), tr("Volume"), Slide::Volume);
    a.cut_top(12.0);

    // Row 3: Do Not Disturb (Quiet) pill on left + 3-icon Sound/Mute/Power capsule on right!
    let row3 = a.cut_top(56.0).columns(2, 12.0);
    let dnd = st.cfg.alerts.do_not_disturb;
    wide_pill(
        ui,
        row3[0],
        g::MOON,
        tr("Quiet"),
        if dnd { tr("On") } else { tr("Off") },
        dnd,
        Act::Set(Rc::new(|c| c.alerts.do_not_disturb ^= true)),
        None,
    );
    // 3-segment Sound/Mute/Power capsule matching reference Row 3 right!
    let mode_pill = row3[1];
    let q = mode_pill.h / 2.0;
    glass_fill(ui, mode_pill, q);
    let segs = mode_pill.inset(6.0, 6.0).columns(3, 4.0);
    let out_active = !st.sound.muted;
    let items: [(char, &str, bool, Act); 3] = [
        (g::BELL, tr("Sound"), out_active, Act::Open(What::Quick(Quick::Sound))),
        (g::MUTE, tr("Mute"), st.sound.muted, Act::Mute),
        (g::POWER, tr("Power"), false, Act::Open(What::Menu(Menu::Power))),
    ];
    for (seg, (gl, lbl, lit, act)) in segs.into_iter().zip(items) {
        let b = seg.center(40.0, 40.0);
        if lit {
            ui.p.circle(b.cx(), b.cy(), 20.0, if c.dark { smooth_core::color::Color::WHITE.alpha(0.92) } else { c.accent });
            ui.p.icon(gl, b, 16.0, if c.dark { smooth_core::color::rgb(0x16161c) } else { c.on_accent });
        } else {
            ui.p.icon(gl, b, 16.0, c.dim);
        }
        ui.spot(b, lbl, 20.0, act);
    }
    a.cut_top(14.0);

    // Row 4+: Editable 4-column circular glass orbs (Airplane green, active white, inactive dark glass).
    let chosen: Vec<String> = enabled_tiles(st).into_iter().map(|s| s.to_string()).collect();
    for row in chosen.chunks(4) {
        for (id, r) in row.iter().zip(a.cut_top(76.0).columns(4, 6.0)) {
            if let Some((gl, label, on, act)) = tile_spec(st, id) {
                small(ui, r, id, gl, &label, on, act);
            }
        }
        a.cut_top(2.0);
    }
    let icons = tray(st);
    if !icons.is_empty() {
        ui.text(tr("In the background"), a.cut_top(28.0).inset(4.0, 0.0), 12.0, 600, c.dim);
        for row in icons.chunks(TRAY_COLS) {
            for (i, r) in row.iter().zip(a.cut_top(42.0).columns(TRAY_COLS, 0.0)) {
                let t = &st.tray[*i];
                let q = r.center(38.0, 38.0);
                let tip = if t.tip.is_empty() { tr("App in the background").to_string() } else { t.tip.replace(['\r', '\n'], " ") };
                let s = ui.spot(q, &tip, 11.0, Act::Tray(*i));
                s.alt = Act::TrayMenu(*i);
                s.tip = Some(tip);
                ui.picture(&IconRef::File(format!("tray:{i}")), q.center(20.0, 20.0));
            }
        }
    }
}

fn edit_tiles(ui: &mut Ui, mut a: Rect) {
    let st = ui.st;
    head(ui, &mut a, tr("Edit"), None);
    let foot = a.cut_bottom(38.0);
    ui.button(foot, None, tr("Done"), Kind::Primary, Act::Open(What::Quick(Quick::Main)));
    a.cut_bottom(10.0);
    for (id, label_key) in TILE_CATALOG {
        let on = st.cfg.home.quick_tiles.iter().any(|t| t == id);
        let r = a.cut_top(40.0);
        let mut inner = r.inset(8.0, 0.0);
        let glyph = tile_spec(st, id).map_or(g::APPS, |t| t.0);
        ui.p.icon(glyph, inner.cut_left(24.0), 15.0, if on { ui.c.accent } else { ui.c.dim });
        inner.cut_left(8.0);
        ui.text(tr(label_key), inner.cut_left(inner.w - 52.0), 13.0, if on { 600 } else { 400 }, ui.c.text);
        ui.toggle(r, on, tr(label_key), Act::ToggleTile(id.into()));
    }
}

fn wifi(ui: &mut Ui, mut a: Rect) {
    let st = ui.st;
    let on = st.net.wifi.unwrap_or(false);
    head(ui, &mut a, "Wi-Fi", st.net.wifi.map(|on| (on, Act::Wifi(!on))));
    let foot = a.cut_bottom(36.0);
    ui.button(foot, None, tr("Network settings"), Kind::Normal, Act::Url("ms-settings:network-wifi".into()));
    a.cut_bottom(10.0);
    if !on {
        ui.empty(a, g::WIFI[0], tr("Wi-Fi is off"), "");
    } else if st.net.blocked {
        ui.empty(rect(a.x, a.y, a.w, a.h - 40.0), g::PLACE, tr("Windows hides the network list"), tr("Allow location access for desktop apps"));
        ui.button(rect(a.cx() - 90.0, a.bottom() - 110.0, 180.0, 34.0), None, tr("Open settings"), Kind::Normal, Act::Url("ms-settings:privacy-location".into()));
    } else if st.net.networks.is_empty() {
        ui.empty(a, g::WIFI[4], tr("Looking for networks…"), "");
    } else {
        let ask = st.wifi_ask.is_some() as u8 as f32 * 46.0;
        ui.out.body = Some((a, st.net.networks.len() as f32 * 48.0 + ask));
    }
}

fn bluetooth(ui: &mut Ui, mut a: Rect) {
    let st = ui.st;
    let on = st.net.bluetooth.unwrap_or(false);
    head(ui, &mut a, "Bluetooth", st.net.bluetooth.map(|on| (on, Act::Bluetooth(!on))));
    let foot = a.cut_bottom(36.0);
    ui.button(foot, Some(g::ADD), tr("Devices"), Kind::Normal, Act::Url("ms-settings:bluetooth".into()));
    a.cut_bottom(10.0);
    if !on {
        ui.empty(a, g::BLUETOOTH, tr("Bluetooth is off"), "");
    } else if st.net.devices.is_empty() {
        ui.empty(a, g::BLUETOOTH, tr("No paired devices"), "");
    } else {
        ui.out.body = Some((a, st.net.devices.len() as f32 * 48.0));
    }
}

fn power(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    head(ui, &mut a, tr("Power"), None);
    if let Some(b) = &st.battery {
        let mut r = a.cut_top(64.0);
        a.cut_top(12.0);
        ui.card(r);
        r = r.inset(16.0, 0.0);
        let ring = r.cut_left(44.0);
        let col = if b.percent <= 15 && !b.plugged { c.bad } else { c.good };
        ui.p.ring(ring.cx(), ring.cy(), 18.0, 4.5, b.percent as f32 / 100.0, col, c.track);
        r.cut_left(12.0);
        ui.text(&format!("{}%", b.percent), rect(r.x, r.cy() - 21.0, r.w, 22.0), 17.0, 600, c.text);
        let sub = if b.charging {
            tr("Charging").to_string()
        } else if b.plugged {
            tr("Plugged in").to_string()
        } else {
            b.minutes.map_or(tr("On battery").to_string(), |m| format!("{} {}", smooth_core::date::span(m as i64 * 60), tr("left")))
        };
        ui.text(&sub, rect(r.x, r.cy() + 2.0, r.w, 18.0), 12.5, 400, c.dim);
    }
    if let Some(m) = st.mode {
        ui.text(tr("Mode"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
        let items: Vec<_> = [Mode::Efficiency, Mode::Balanced, Mode::Performance].into_iter().map(|x| (mode_name(x).to_string(), x == m, Act::Mode(x))).collect();
        ui.segments(a.cut_top(40.0), &items);
        a.cut_top(12.0);
    }
    ui.text(tr("Plan"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
    for p in &st.plans {
        let r = a.cut_top(42.0).inset(0.0, 2.0);
        choice(ui, r, &p.name, p.active, Act::Plan(p.id));
    }
    a.cut_top(8.0);
    ui.button(a.cut_top(36.0), None, tr("Power settings"), Kind::Normal, Act::Url("ms-settings:powersleep".into()));
}

fn choice(ui: &mut Ui, r: Rect, label: &str, on: bool, act: Act) {
    let c = ui.c;
    ui.p.fill(r, 12.0, if on { c.accent.alpha(0.22) } else { c.card });
    let mut a = r.inset(14.0, 0.0);
    if on {
        ui.p.icon(g::CHECK, a.cut_right(20.0), 13.0, c.accent);
    }
    ui.text(label, a, 13.0, if on { 600 } else { 400 }, c.text);
    ui.spot(r, label, 12.0, act).role = Role::Radio(on);
}

pub fn body(ui: &mut Ui, q: Quick) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    match q {
        Quick::Wifi => {
            for w in &st.net.networks {
                let r = a.cut_top(48.0).inset(0.0, 2.0);
                let ask = w.secure && !w.known;
                ui.spot(r, &w.ssid, 12.0, if w.connected { Act::Disconnect } else { Act::Connect(w.ssid.clone(), ask) }).role = Role::Radio(w.connected);
                let mut r = r.inset(12.0, 0.0);
                if w.connected {
                    ui.p.icon(g::CHECK, r.cut_left(18.0), 12.5, c.accent);
                    r.cut_left(4.0);
                }
                ui.p.icon(g::WIFI[(w.signal as usize / 25).clamp(1, 4)], r.cut_left(20.0), 16.0, if w.connected { c.accent } else { c.text });
                r.cut_left(12.0);
                if w.secure {
                    ui.p.icon(g::LOCK, r.cut_right(18.0), 11.0, c.faint);
                }
                if w.connected {
                    ui.text(&w.ssid, rect(r.x, r.y + 4.0, r.w, 20.0), 13.0, 600, c.text);
                    ui.text(tr("Connected"), rect(r.x, r.y + 22.0, r.w, 16.0), 11.5, 400, c.dim);
                } else if st.net.failed.as_deref() == Some(&w.ssid) {
                    ui.text(&w.ssid, rect(r.x, r.y + 4.0, r.w, 20.0), 13.0, 400, c.text);
                    ui.text(tr("Could not connect"), rect(r.x, r.y + 22.0, r.w, 16.0), 11.5, 400, c.warn);
                } else {
                    ui.text(&w.ssid, r, 13.0, 400, c.text);
                }
                if st.wifi_ask.as_deref() == Some(&w.ssid) {
                    let mut f = a.cut_top(46.0).inset(0.0, 4.0);
                    ui.button(f.cut_right(90.0), None, tr("Connect"), Kind::Primary, Act::Submit(Field::WifiPassword));
                    f.cut_right(8.0);
                    ui.field(f, Field::WifiPassword, tr("Password"), Some(g::KEY), 13.0);
                }
            }
        }
        Quick::Bluetooth => {
            for d in &st.net.devices {
                let mut r = a.cut_top(48.0).inset(12.0, 2.0);
                ui.p.icon(g::BLUETOOTH, r.cut_left(20.0), 15.0, if d.connected { c.accent } else { c.dim });
                r.cut_left(12.0);
                if let Some(b) = d.battery {
                    ui.right(&format!("{b}%"), r.cut_right(44.0), 12.5, 600, c.dim);
                }
                ui.text(&d.name, rect(r.x, r.y + 4.0, r.w, 20.0), 13.0, 600, c.text);
                ui.text(if d.connected { tr("Connected") } else { tr("Paired") }, rect(r.x, r.y + 22.0, r.w, 16.0), 11.5, 400, c.dim);
            }
        }
        Quick::Sound => {
            ui.text(tr("Play through"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
            for d in &st.sound.devices {
                let r = a.cut_top(44.0).inset(0.0, 2.0);
                choice(ui, r, &d.name, d.id == st.sound.device, Act::Output(d.id.clone()));
            }
            a.cut_top(12.0);
            ui.text(tr("Apps"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
            a.cut_top(4.0);
            if st.sound.sessions.is_empty() {
                ui.text(tr("Nothing is playing"), a.cut_top(40.0).inset(4.0, 0.0), 13.0, 400, c.faint);
            }
            for s in &st.sound.sessions {
                let mut r = a.cut_top(56.0).inset(4.0, 2.0);
                let name = if s.exe.is_empty() { tr("System sounds").to_string() } else { st.app_name(&s.exe) };
                let i = r.cut_left(32.0).center(30.0, 30.0);
                if s.exe.is_empty() {
                    ui.p.icon(g::SPEAKER, i, 18.0, c.dim);
                } else {
                    ui.picture(&IconRef::App(s.exe.clone()), i);
                }
                ui.spot(i, &format!("{} {name}", if s.muted { tr("Unmute") } else { tr("Mute") }), 9.0, Act::MuteApp(s.exe.clone(), !s.muted)).role = Role::Toggle(s.muted);
                r.cut_left(12.0);
                let mut top = r.cut_top(24.0);
                ui.right(&if s.muted { tr("Muted").to_string() } else { percent(s.volume) }, top.cut_right(64.0), 11.5, 400, c.dim);
                ui.text(&name, top, 12.5, 600, c.text);
                let line = r.cut_top(18.0);
                let v = if s.muted { 0.0 } else { s.volume };
                let b = rect(line.x, line.cy() - 3.0, line.w, 6.0);
                ui.p.fill(b, 3.0, c.track);
                ui.p.fill(rect(b.x, b.y, (b.w * v).max(6.0), 6.0), 3.0, c.accent);
                ui.p.circle(b.x + 6.0 + (b.w - 12.0) * v, b.cy(), 7.0, c.accent.mix(c.text, 0.35));
                let s = ui.spot(line, &name, 0.0, Act::Slide(Slide::App(s.exe.clone())));
                s.role = Role::Slider;
                s.glow = None;
                s.value = v;
            }
        }
        _ => {}
    }
}
