//! Quick settings (Control Center): clean Windows-11-native wide landscape Liquid Glass panel,
//! honest ON/OFF tile states, in-place Wi-Fi / Bluetooth / Sound / Power popups, full tile editor
//! (add, remove, reorder), and iOS-style Now Playing panel.
use super::bar::{battery_glyph, is_spotify, music_color, net_glyph, percent, speed, volume_glyph, SPOTIFY_GREEN};
use crate::state::*;
use crate::ui::*;
use smooth_core::color::{rgb, Color};
use smooth_core::date::countdown;
use smooth_core::i18n::tr;
use smooth_core::{rect, Rect};
use smooth_platform::power::Mode;
use std::rc::Rc;

const W: f32 = 384.0;
const W_MAIN: f32 = 756.0;
const H_MAIN: f32 = 398.0;
const W_EDIT: f32 = 436.0;
const PAD: f32 = 16.0;
const TRAY_COLS: usize = 6;
const PAGE_TILES: usize = 12;

const IOS_BLUE: Color = rgb(0x0a84ff);
const IOS_GREEN: Color = rgb(0x34c759);
const IOS_AMBER: Color = rgb(0xf5a623);
const INK_DARK: Color = rgb(0x16161c);

/// 100% Windows-native quick tiles: `(id, label_key)`.
const TILE_CATALOG: [(&str, &str); 16] = [
    ("airplane", "Airplane mode"),
    ("theme", "Dark mode"),
    ("quiet", "Do Not Disturb"),
    ("focus", "Focus"),
    ("eco", "Power saving"),
    ("screenshot", "Screenshot"),
    ("picker", "Colour picker"),
    ("night", "Night light"),
    ("cast", "Cast"),
    ("location", "Location"),
    ("lock", "Lock"),
    ("taskmgr", "Task Manager"),
    ("access", "Accessibility"),
    ("display", "Display"),
    ("clips", "Clipboard"),
    ("settings", "Settings"),
];

fn tray(st: &State) -> Vec<usize> {
    st.tray.iter().enumerate().filter(|(_, i)| i.available()).map(|(i, _)| i).collect()
}

fn tray_label(st: &State, i: usize) -> String {
    let tip = &st.tray[i].tip;
    if tip.is_empty() {
        tr("App in the background").to_string()
    } else {
        tip.replace(['\r', '\n'], " ")
    }
}

pub(super) fn toggle_pin(key: String) -> Act {
    Act::Set(Rc::new(move |cfg| cfg.bar.toggle_tray_pin(&key)))
}

pub(super) fn tray_icon(ui: &mut Ui, i: usize, q: Rect) {
    let tip = tray_label(ui.st, i);
    let s = ui.spot(q, &tip, 11.0, Act::Tray(i));
    s.alt = Act::TrayMenu(i);
    s.tip = Some(tip);
    ui.picture(&IconRef::File(format!("tray:{i}")), q.center(16.0, 16.0));
}
fn brightness(st: &State, ctx: Ctx) -> Option<&smooth_platform::power::Screen> {
    st.screens.iter().find(|s| s.monitor == ctx.monitor)
}

#[test]
fn brightness_never_controls_a_different_screen() {
    let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, polish: false, accent: None };
    let mut st = State::new(Default::default(), look);
    let ctx = Ctx { apps: 10, monitor: 1, w: 1920.0, h: 1080.0 };
    st.screens.push(smooth_platform::power::Screen { monitor: 2, level: 0.5 });
    assert!(brightness(&st, ctx).is_none());
    st.screens.push(smooth_platform::power::Screen { monitor: 1, level: 0.3 });
    assert_eq!(brightness(&st, ctx).unwrap().level, 0.3);
}
pub fn page_count(st: &State) -> usize {
    let tiles = enabled_tiles(st);
    let tile_pages = tiles.len().div_ceil(PAGE_TILES).max(1);
    let has_tray = !tray(st).is_empty();
    tile_pages + has_tray as usize
}
fn enabled_tiles(st: &State) -> Vec<String> {
    let mut v: Vec<String> = st
        .cfg
        .home
        .quick_tiles
        .iter()
        .filter(|id| TILE_CATALOG.iter().any(|t| t.0 == id.as_str()))
        .cloned()
        .collect();
    if v.is_empty() {
        v.extend(["airplane", "theme", "quiet", "focus", "eco", "screenshot"].into_iter().map(String::from));
    }
    v
}

pub fn size(st: &State, ctx: Ctx, q: Quick) -> (f32, f32) {
    match q {
        Quick::Main => (W_MAIN.min(ctx.w - 24.0), H_MAIN.min(ctx.h - 24.0)),
        Quick::Wifi | Quick::Bluetooth => (368.0, 412.0_f32.min(ctx.h - 24.0)),
        Quick::Tray => (W, (PAD * 2.0 + 48.0 + tray(st).len().max(1) as f32 * 46.0).min(500.0).min(ctx.h - 24.0)),
        Quick::Sound => (368.0, (20.0 * 2.0 + 42.0 + 30.0 + st.sound.devices.len() as f32 * 44.0 + 38.0 + st.sound.sessions.len().max(1) as f32 * 56.0 + 58.0).min(620.0).min(ctx.h - 24.0)),
        Quick::Power => (368.0, (20.0 * 2.0 + 42.0 + if st.battery.is_some() { 76.0 } else { 0.0 } + if st.mode.is_some() { 28.0 + 40.0 + 12.0 } else { 0.0 } + 28.0 + st.plans.len() as f32 * 44.0 + 54.0 + 50.0).min(ctx.h - 24.0)),
        Quick::Media => (W, 596.0_f32.min(ctx.h - 24.0)),
        Quick::Edit => (W_EDIT, 560.0_f32.min(ctx.h - 24.0)),
    }
}

pub fn draw(ui: &mut Ui, q: Quick) {
    let area = ui.p.area();
    if !matches!(q, Quick::Main) {
        let rad: f32 = if matches!(q, Quick::Media) { 28.0 } else { 32.0 };
        contour_glass_border(ui, area.inset(1.2, 1.2), (rad - 1.2).max(0.0), None);
    }
    let a = area.inset(PAD, PAD);
    let ap = area.inset(20.0, 20.0);
    match q {
        Quick::Main => main(ui, area.inset(18.0, 14.0)),
        Quick::Tray => {
            let mut a = a;
            head(ui, &mut a, tr("Show on the bar"), None);
            let n = tray(ui.st).len();
            if n == 0 {
                ui.center(tr("No tray icons"), a, 13.0, 400, ui.c.dim);
            } else {
                ui.out.body = Some((a, n as f32 * 46.0));
            }
        }
        Quick::Wifi => wifi(ui, ap),
        Quick::Bluetooth => bluetooth(ui, ap),
        Quick::Sound => {
            let mut a = ap;
            let st = ui.st;
            popup_header(ui, &mut a, tr("Sound"), Some((!st.sound.muted, Act::Mute)));
            let foot = a.cut_bottom(44.0);
            glass_pill_button(ui, foot, tr("More settings"), Act::Url("ms-settings:sound".into()));
            a.cut_bottom(12.0);
            popup_subheader(ui, &mut a, tr("Play through"), Some((tr("Refresh"), Act::RefreshAudio)));
            ui.out.body = Some((a, st.sound.devices.len() as f32 * 44.0 + 38.0 + st.sound.sessions.len().max(1) as f32 * 56.0));
        }
        Quick::Power => power(ui, ap),
        Quick::Media => full_media(ui, a),
        Quick::Edit => edit_tiles(ui, a),
    }
}

/// Clean reference-style header: crisp bold title on left, vibrant blue pill toggle on right.
fn popup_header(ui: &mut Ui, a: &mut Rect, title: &str, switch: Option<(bool, Act)>) {
    let mut h = a.cut_top(34.0);
    a.cut_top(10.0);
    if let Some((on, act)) = switch {
        ios_switch(ui, h.cut_right(54.0), on, title, act);
    }
    ui.text(title, h, 18.5, 600, ui.c.text);
}

/// Clean sub-header row: muted label left (`Other networks`) + clickable text action right (`Refresh`).
fn popup_subheader(ui: &mut Ui, a: &mut Rect, left_lbl: &str, right: Option<(&str, Act)>) {
    let c = ui.c;
    let mut row = a.cut_top(26.0);
    a.cut_top(4.0);
    if let Some((rl, act)) = right {
        let rw = ui.p.measure(rl, 12.5, 600) + 10.0;
        let rr = row.cut_right(rw);
        let active_scan = matches!(act, Act::None);
        ui.right(rl, rr, 12.5, 600, if active_scan { c.accent } else { c.text });
        if !active_scan {
            ui.spot(rr, rl, 8.0, act).glow = None;
        }
    }
    ui.text(left_lbl, row, 12.5, 500, c.dim);
}

/// Vibrant iOS / OxygenOS blue pill toggle switch with white circular thumb.
fn ios_switch(ui: &mut Ui, r: Rect, on: bool, label: &str, act: Act) {
    let c = ui.c;
    let pill = r.center(52.0, 28.0);
    let bg = if on {
        IOS_BLUE
    } else if c.dark {
        Color::WHITE.alpha(0.22)
    } else {
        Color::BLACK.alpha(0.16)
    };
    ui.p.fill(pill, 14.0, bg);
    ui.p.stroke(pill, 14.0, 0.9, Color::WHITE.alpha(if on { 0.30 } else if c.dark { 0.22 } else { 0.40 }));
    let knob_x = if on { pill.right() - 14.0 } else { pill.x + 14.0 };
    ui.p.circle(knob_x, pill.cy(), 11.5, Color::WHITE.alpha(0.98));
    let s = ui.spot(pill, label, 14.0, act);
    s.role = Role::Toggle(on);
    s.glow = None;
}

/// Signature full-pill frosted Liquid Glass button (`More settings`) with its own Contour Glow bevel.
fn glass_pill_button(ui: &mut Ui, r: Rect, label: &str, act: Act) {
    let q = r.h / 2.0;
    glass_fill(ui, r, q);
    ui.center(label, r, 14.0, 600, ui.c.text);
    ui.spot(r, label, q, act).glow = None;
}

/// Whisper-thin horizontal hairline divider between clean borderless pop-up rows.
fn hairline(ui: &Ui, r: Rect) {
    let col = if ui.c.dark { Color::WHITE.alpha(0.11) } else { Color::BLACK.alpha(0.08) };
    ui.p.fill(rect(r.x + 2.0, r.bottom() - 0.75, (r.w - 4.0).max(0.0), 0.75), 0.0, col);
}

/// iOS 26 directional Liquid Glass border + OxygenOS 16 Contour Glow (edge-lighting for Quick Settings tiles).
fn contour_glass_border(ui: &mut Ui, r: Rect, q: f32, tint: Option<Color>) {
    let c = ui.c;
    let glow_col = tint.unwrap_or(Color::WHITE);
    let diag = ((r.x, r.y), (r.right(), r.bottom()));

    // 1. OxygenOS 16 Contour Glow: feathered edge-lighting hugging the tile's exact contour.
    let (oa0, oa_mid, oa1) = if c.dark {
        if tint.is_some() { (0.30, 0.085, 0.21) } else { (0.20, 0.045, 0.13) }
    } else if tint.is_some() {
        (0.32, 0.095, 0.23)
    } else {
        (0.24, 0.06, 0.16)
    };
    ui.p.stroke_gradient(
        r.inset(-1.2, -1.2),
        q + 1.2,
        2.6,
        &[
            (0.0, glow_col.alpha(oa0 * 0.45)),
            (0.42, glow_col.alpha(oa_mid * 0.36)),
            (0.76, glow_col.alpha(oa1 * 0.40)),
            (1.0, glow_col.alpha(oa1 * 0.58)),
        ],
        diag.0,
        diag.1,
    );
    ui.p.stroke_gradient(
        r.inset(-0.4, -0.4),
        q + 0.4,
        1.5,
        &[
            (0.0, glow_col.alpha(oa0 * 0.85)),
            (0.48, glow_col.alpha(oa_mid * 0.65)),
            (1.0, glow_col.alpha(oa1 * 0.82)),
        ],
        diag.0,
        diag.1,
    );

    // 2. iOS 26 directional Liquid Glass outer bevel: bright top-left specular -> clear mid -> bottom-right caustic.
    let edge_hi = match tint {
        Some(t) => t.mix(Color::WHITE, if c.dark { 0.72 } else { 0.58 }),
        None => Color::WHITE,
    };
    let (ra0, ra_mid, ra1) = if c.dark { (0.76, 0.16, 0.44) } else { (0.98, 0.34, 0.68) };
    ui.p.stroke_gradient(
        r,
        q,
        1.15,
        &[
            (0.0, edge_hi.alpha(ra0)),
            (0.28, edge_hi.alpha(ra_mid * 1.45)),
            (0.52, edge_hi.alpha(ra_mid * 0.75)),
            (0.80, edge_hi.alpha(ra1 * 0.72)),
            (1.0, edge_hi.alpha(ra1)),
        ],
        diag.0,
        diag.1,
    );

    // 3. Delicate inner glass step rim for cut-lens depth inside every tile.
    if r.w > 6.0 && r.h > 6.0 {
        ui.p.stroke_gradient(
            r.inset(1.1, 1.1),
            (q - 1.1).max(0.0),
            0.75,
            &[
                (0.0, Color::WHITE.alpha(if c.dark { 0.24 } else { 0.48 })),
                (0.5, Color::WHITE.alpha(0.0)),
                (1.0, Color::WHITE.alpha(if c.dark { 0.11 } else { 0.24 })),
            ],
            diag.0,
            diag.1,
        );
    }
}

/// Liquid-glass surface fill used on Control Center capsules, orbs, and cards (specular dome + contour rim).
fn glass_fill(ui: &mut Ui, r: Rect, q: f32) {
    glass_fill_tinted(ui, r, q, None);
}

fn glass_fill_tinted(ui: &mut Ui, r: Rect, q: f32, tint: Option<Color>) {
    let c = ui.c;
    if c.dark {
        ui.p.fill_gradient(
            r,
            q,
            &[
                (0.0, Color::WHITE.alpha(0.135)),
                (0.42, Color::WHITE.alpha(0.068)),
                (1.0, Color::WHITE.alpha(0.038)),
            ],
            false,
        );
    } else {
        ui.p.fill_gradient(
            r,
            q,
            &[
                (0.0, Color::WHITE.alpha(0.56)),
                (0.48, Color::WHITE.alpha(0.30)),
                (1.0, Color::WHITE.alpha(0.18)),
            ],
            false,
        );
    }
    contour_glass_border(ui, r, q, tint);
}

/// Wide full-pill connectivity capsule: left circular orb toggles ON/OFF directly,
/// right text area opens the side-by-side floating Liquid Glass pop-up (right-click also toggles).
#[allow(clippy::too_many_arguments)]
fn wide_pill(ui: &mut Ui, r: Rect, glyph: char, on_glyph: char, title: &str, sub: Option<&str>, on: bool, orb_tint: Option<Color>, open: Act, toggle: Option<Act>) {
    let c = ui.c;
    let q = r.h / 2.0;
    glass_fill_tinted(ui, r, q, on.then_some(orb_tint.unwrap_or(IOS_BLUE)));
    let mut a = r.inset(8.0, 0.0);
    let circ = a.cut_left(44.0).center(44.0, 44.0);
    let (orb_fill, orb_ink) = if on {
        match orb_tint {
            Some(col) => (Color::WHITE.alpha(0.96), col),
            None if c.dark => (Color::WHITE.alpha(0.92), INK_DARK),
            None => (c.accent, c.on_accent),
        }
    } else if c.dark {
        (Color::WHITE.alpha(0.14), c.text)
    } else {
        (Color::BLACK.alpha(0.10), c.text)
    };
    if on {
        ui.p.circle(circ.cx(), circ.cy(), 22.0, orb_fill);
        ui.p.stroke(circ, 22.0, 1.0, Color::WHITE.alpha(if c.dark { 0.30 } else { 0.56 }));
    } else {
        let stops = if c.dark {
            [(0.0, Color::WHITE.alpha(0.18)), (1.0, Color::WHITE.alpha(0.08))]
        } else {
            [(0.0, Color::BLACK.alpha(0.07)), (1.0, Color::BLACK.alpha(0.13))]
        };
        ui.p.fill_gradient(circ, 22.0, &stops, false);
        ui.p.stroke(circ, 22.0, 0.75, Color::WHITE.alpha(if c.dark { 0.14 } else { 0.32 }));
    }
    ui.p.icon(glyph, circ, 18.0, orb_ink);
    a.cut_left(10.0);
    a.cut_right(6.0);
    if let Some(sub) = sub {
        ui.text(title, rect(a.x, a.cy() - 17.0, a.w, 19.0), 13.0, 600, c.text);
        ui.text(sub, rect(a.x, a.cy() + 2.0, a.w, 15.0), 11.0, 400, c.dim);
    } else {
        ui.text(title, a, 13.5, 600, c.text);
    }
    let pop_col = orb_tint.unwrap_or(if c.dark { INK_DARK } else { c.accent });
    let anim = Some(ToggleAnim { orb: circ, glyph: if !on { on_glyph } else { glyph }, size: 18.0, col: pop_col, on: !on });
    // Non-overlapping hit-zones split cleanly in the gap between the circular orb and the label.
    let split = 58.0;
    let orb_hit = rect(r.x, r.y, split, r.h);
    let body_hit = rect(r.x + split, r.y, (r.w - split).max(1.0), r.h);
    let orb_act = toggle.clone().unwrap_or_else(|| open.clone());
    let os = ui.spot(orb_hit, title, 26.0, orb_act);
    os.alt = open.clone();
    os.role = Role::Toggle(on);
    os.glow = None;
    os.anim = anim;
    let bs = ui.spot(body_hit, title, 20.0, open);
    bs.glow = None;
    if let Some(t) = toggle {
        bs.alt = t;
        bs.anim = anim;
    }
}

/// Thick horizontal capsule slider matching reference (liquid track + silk-white fill + dark glyph left).
fn pill_slider(ui: &mut Ui, r: Rect, value: f32, glyph: char, label: &str, slide: Slide) {
    let c = ui.c;
    let v = value.clamp(0.0, 1.0);
    let q = r.h / 2.0;
    let track_stops = if c.dark {
        [(0.0, Color::WHITE.alpha(0.14)), (1.0, Color::WHITE.alpha(0.20))]
    } else {
        [(0.0, Color::BLACK.alpha(0.11)), (1.0, Color::BLACK.alpha(0.16))]
    };
    ui.p.fill_gradient(r, q, &track_stops, false);
    contour_glass_border(ui, r, q, None);
    let fw = (r.h + (r.w - r.h) * v).clamp(r.h, r.w);
    let fill_r = rect(r.x, r.y, fw, r.h);
    ui.p.fill_gradient(
        fill_r,
        q,
        &[
            (0.0, Color::WHITE.alpha(if c.dark { 0.84 } else { 0.90 })),
            (1.0, Color::WHITE.alpha(if c.dark { 0.96 } else { 1.0 })),
        ],
        true,
    );
    ui.p.stroke(fill_r, q, 0.9, Color::WHITE.alpha(if c.dark { 0.42 } else { 0.70 }));
    ui.p.icon(glyph, rect(r.x, r.y, r.h, r.h), 19.0, INK_DARK);
    let s = ui.spot(r, label, q, Act::Slide(slide));
    s.role = Role::Slider;
    s.glow = None;
    s.value = v;
}

/// Square Now Playing card sitting side-by-side with the Connected Devices & Displays tile.
fn mini_media(ui: &mut Ui, r: Rect) {
    let (st, c) = (ui.st, ui.c);
    let mc = music_color(st);
    if st.track.is_some() {
        let base = if c.dark { Color::WHITE.alpha(0.055) } else { Color::WHITE.alpha(0.30) };
        ui.p.fill_gradient(r, 24.0, &[(0.0, mc.alpha(if c.dark { 0.24 } else { 0.24 })), (1.0, base)], false);
        contour_glass_border(ui, r, 24.0, Some(mc));
    } else {
        glass_fill(ui, r, 24.0);
    }
    let mut a = r.inset(12.0, 11.0);
    let mut top = a.cut_top(42.0);
    let cov = top.cut_left(40.0).center(40.0, 40.0);
    if let Some(t) = &st.track {
        match &st.cover {
            Some(k) => {
                ui.p.image(&k.1, cov, 10.0, 1.0);
                ui.p.stroke(cov, 10.0, 1.0, Color::WHITE.alpha(0.20));
            }
            None => {
                ui.p.fill(cov, 10.0, c.track);
                ui.picture(&IconRef::App(t.app.clone()), cov.center(24.0, 24.0));
            }
        }
    } else {
        ui.p.fill(cov, 10.0, if c.dark { Color::WHITE.alpha(0.11) } else { Color::BLACK.alpha(0.08) });
        ui.p.icon(g::NOTE, cov, 18.0, c.dim);
    }
    let out_b = top.cut_right(26.0).center(26.0, 26.0);
    ui.p.icon(g::HEADPHONES, out_b, 15.5, c.text);
    if let Some(t) = &st.track {
        ui.spot(r, &format!("{} – {}", t.title, t.artist), 24.0, Act::Open(What::Quick(Quick::Media))).glow = None;
    } else {
        ui.spot(r, tr("Now playing"), 24.0, Act::Open(What::Quick(Quick::Media))).glow = None;
    }
    ui.spot(out_b, tr("Sound"), 13.0, Act::Open(What::Quick(Quick::Sound))).glow = None;

    a.cut_top(6.0);
    if let Some(t) = &st.track {
        ui.text(&t.title, a.cut_top(18.0), 12.6, 600, c.text);
        ui.text(if t.artist.is_empty() { tr("Unknown artist") } else { &t.artist }, a.cut_top(15.0), 10.8, 400, c.dim);
    } else {
        ui.text(tr("Not playing"), a.cut_top(20.0), 12.6, 500, c.dim);
    }

    let row = a.cut_bottom(26.0);
    let m = row.center(116.0, 26.0);
    use smooth_platform::media::Cmd;
    let [p, k, n] = [0.0, 44.0, 88.0].map(|x| rect(m.x + x, m.y, 28.0, 26.0));
    let playing = st.track.as_ref().is_some_and(|t| t.playing);
    let can_prev = st.track.as_ref().is_some_and(|t| t.can_prev);
    let can_next = st.track.as_ref().is_some_and(|t| t.can_next);
    ui.p.icon(g::PREV, p, 14.5, if can_prev { c.text } else { c.faint });
    if can_prev {
        ui.spot(p, tr("Previous"), 13.0, Act::Media(Cmd::Prev)).glow = None;
    }
    ui.p.icon(if playing { g::PAUSE } else { g::PLAY }, k, 17.0, c.text);
    ui.spot(k, if playing { tr("Pause") } else { tr("Play") }, 13.0, Act::Media(Cmd::Toggle)).glow = None;
    ui.p.icon(g::NEXT, n, 14.5, if can_next { c.text } else { c.faint });
    if can_next {
        ui.spot(n, tr("Next"), 13.0, Act::Media(Cmd::Next)).glow = None;
    }
}

/// Square Connected Devices & Displays tile paired beside the square Now Playing card.
fn devices_tile(ui: &mut Ui, r: Rect) {
    let (st, c) = (ui.st, ui.c);
    let bt_conn = st.net.devices.iter().find(|d| d.connected);
    glass_fill_tinted(ui, r, 24.0, bt_conn.map(|_| IOS_BLUE));
    let mut a = r.inset(12.0, 11.0);
    let mut top = a.cut_top(30.0);
    let icon_b = top.cut_left(30.0).center(30.0, 30.0);
    ui.p.circle(icon_b.cx(), icon_b.cy(), 15.0, if bt_conn.is_some() { Color::WHITE.alpha(0.95) } else { c.track });
    ui.p.icon(
        if bt_conn.is_some() { g::HEADPHONES } else { g::SCREEN },
        icon_b,
        14.5,
        if bt_conn.is_some() { IOS_BLUE } else { c.text },
    );
    top.cut_left(8.0);
    ui.text(tr("Devices"), top, 12.6, 600, c.text);
    a.cut_top(8.0);

    // Row 1: Display status (clicks straight into Windows Display settings).
    let disp_r = a.cut_top(34.0);
    let screens = st.screens.len().max(1);
    let disp_sub = if screens > 1 { format!("{screens} · {}", tr("Display")) } else { tr("Display").to_string() };
    let mut dr = disp_r;
    ui.p.icon(g::SCREEN, dr.cut_left(18.0), 13.5, c.dim);
    dr.cut_left(7.0);
    ui.text(&disp_sub, rect(dr.x, dr.y + 1.0, dr.w, 16.0), 11.4, 600, c.text);
    ui.text(tr("Connected"), rect(dr.x, dr.y + 16.0, dr.w, 14.0), 10.2, 400, c.dim);
    ui.spot(disp_r, tr("Display"), 10.0, Act::Url("ms-settings:display".into())).glow = None;

    a.cut_top(4.0);

    // Row 2: Active audio / Bluetooth device (clicks into Sound or Bluetooth popup).
    let out_r = a.cut_top(34.0);
    let mut or = out_r;
    let (dev_glyph, dev_name, dev_sub, dev_act) = if let Some(d) = bt_conn {
        let sub = d.battery.map_or_else(|| tr("Connected").to_string(), |b| format!("{b}%"));
        (g::BLUETOOTH, d.name.as_str(), sub, Act::Open(What::Quick(Quick::Bluetooth)))
    } else if let Some(d) = st.sound.devices.iter().find(|d| d.id == st.sound.device).or(st.sound.devices.first()) {
        (g::SPEAKER, d.name.as_str(), tr("Sound").to_string(), Act::Open(What::Quick(Quick::Sound)))
    } else {
        (g::BLUETOOTH, "Bluetooth", tr("Off").to_string(), Act::Open(What::Quick(Quick::Bluetooth)))
    };
    ui.p.icon(dev_glyph, or.cut_left(18.0), 13.5, if bt_conn.is_some() { IOS_BLUE } else { c.dim });
    or.cut_left(7.0);
    ui.text(dev_name, rect(or.x, or.y + 1.0, or.w, 16.0), 11.4, 600, c.text);
    ui.text(&dev_sub, rect(or.x, or.y + 16.0, or.w, 14.0), 10.2, 400, c.dim);
    ui.spot(out_r, tr("Devices"), 10.0, dev_act).glow = None;
}

/// Circular orb tile — lights up white ONLY when its real Windows state is ON.
#[allow(clippy::too_many_arguments)]
fn matrix_orb(ui: &mut Ui, r: Rect, glyph: char, label: &str, on_color: Option<Color>, pop_col: Option<Color>, act: Act, alt: Act) {
    let c = ui.c;
    let circ = rect(r.cx() - 28.0, r.y + 2.0, 56.0, 56.0);
    let lit = on_color.is_some();
    if let Some(icon_col) = on_color {
        let glow_tint = if icon_col == INK_DARK { None } else { Some(icon_col) };
        ui.p.radial_glow(
            circ.cx(),
            circ.cy(),
            34.0,
            34.0,
            &[(0.0, Color::WHITE.alpha(if c.dark { 0.20 } else { 0.30 })), (1.0, Color::WHITE.alpha(0.0))],
        );
        ui.p.circle(circ.cx(), circ.cy(), 28.0, Color::WHITE.alpha(if c.dark { 0.96 } else { 0.99 }));
        contour_glass_border(ui, circ, 28.0, glow_tint);
        ui.p.icon(glyph, circ, 21.0, icon_col);
    } else {
        glass_fill(ui, circ, 28.0);
        ui.p.icon(glyph, circ, 21.0, c.text);
    }
    let text_r = rect(r.x + 2.0, circ.bottom() + 4.0, r.w - 4.0, 26.0);
    ui.p.text(
        label,
        text_r,
        smooth_compose::TextStyle {
            size: 10.2,
            weight: if lit { 600 } else { 500 },
            align: smooth_compose::Align::Center,
            color: if lit { c.text } else { c.dim },
            wrap: true,
        },
    );
    let s = ui.spot(r, label, 24.0, act);
    s.alt = alt;
    s.glow = None;
    if let Some(col) = pop_col {
        s.anim = Some(ToggleAnim { orb: circ, glyph, size: 21.0, col, on: !lit });
    }
}

/// Exact iOS-style full Now Playing Spotify panel with soft feathered playhead glow & white Play/Pause orb.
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
                (0.58, Color::BLACK.alpha(if c.dark { 0.14 } else { 0.0 })),
                (1.0, Color::BLACK.alpha(if c.dark { 0.24 } else { 0.0 })),
            ],
            false,
        );
    }
    let mut a = a.inset(6.0, 2.0);
    let mut top = a.cut_top(30.0);
    ui.icon_button(top.cut_left(32.0).center(30.0, 30.0), g::BACK, tr("Back"), Act::Close);
    let Some(t) = &st.track else {
        ui.empty(a, g::NOTE, tr("Not playing"), "Spotify / Media");
        return;
    };
    ui.icon_button(top.cut_right(32.0).center(30.0, 30.0), g::HOME, tr("Home"), Act::Open(What::Home));
    if t.sources > 1 {
        top.cut_right(4.0);
        ui.icon_button(top.cut_right(32.0).center(30.0, 30.0), g::CAST, tr("Another player"), Act::Media(smooth_platform::media::Cmd::Other));
    }
    a.cut_top(8.0);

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

    let art_s = a.w.min(a.h).min(316.0).max(120.0);
    let cover = a.center(art_s, art_s);
    match &st.cover {
        Some(k) => {
            ui.p.image(&k.1, cover, 18.0, 1.0);
            ui.p.stroke(cover, 18.0, 1.0, Color::WHITE.alpha(if c.dark { 0.16 } else { 0.35 }));
        }
        None => {
            ui.p.fill(cover, 18.0, c.card);
            ui.p.stroke(cover, 18.0, 1.0, c.card_rim());
            ui.picture(&IconRef::App(t.app.clone()), cover.center((art_s * 0.32).round(), (art_s * 0.32).round()));
        }
    }

    let src = if is_spotify(&t.app) { "Spotify" } else { "Media" };
    ui.text(src, src_r, 11.5, 600, if is_spotify(&t.app) { SPOTIFY_GREEN.mix(c.text, 0.35) } else { c.faint });
    let t_style = Ui::style(18.5, 700, c.text, smooth_compose::Align::Left);
    if ui.p.measure(&t.title, 18.5, 700) > title_r.w && st.cfg.look.marquee && st.look.animations {
        ui.out.marquee = Some((title_r, t.title.clone(), t_style));
    } else {
        ui.p.text(&t.title, title_r, t_style);
    }
    ui.text(if t.artist.is_empty() { tr("Unknown artist") } else { &t.artist }, artist_r, 14.0, 400, c.dim);

    let now = t.now();
    if t.duration > 0.0 {
        let bar = rect(line.x, line.cy() - 2.6, line.w, 5.2);
        let v = (now / t.duration).clamp(0.0, 1.0) as f32;
        glow_track(ui.p, bar, v, mc, c.dark);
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

    use smooth_platform::media::Cmd;
    ui.icon_button(rect(ctrl.right() - 36.0, ctrl.cy() - 18.0, 36.0, 36.0), g::HEADPHONES, tr("Sound"), Act::Open(What::Quick(Quick::Sound)));
    let m = ctrl.center(188.0, 52.0);
    let [p, k, n] = [0.0, 68.0, 136.0].map(|x| rect(m.x + x, m.y, 52.0, 52.0));
    if t.can_prev {
        ui.p.icon(g::PREV, p, 22.0, c.text);
        ui.spot(p, tr("Previous"), 25.0, Act::Media(Cmd::Prev));
    }
    let orb = k.center(50.0, 50.0);
    ui.p.circle(orb.cx(), orb.cy(), 25.0, if c.dark { Color::WHITE.alpha(0.95) } else { Color::WHITE });
    if !c.dark {
        ui.p.stroke(orb, 25.0, 1.0, Color::BLACK.alpha(0.08));
    }
    ui.p.icon(if t.playing { g::PAUSE } else { g::PLAY }, orb, 22.0, INK_DARK);
    ui.spot(orb, if t.playing { tr("Pause") } else { tr("Play") }, 25.0, Act::Media(Cmd::Toggle));
    if t.can_next {
        ui.p.icon(g::NEXT, n, 22.0, c.text);
        ui.spot(n, tr("Next"), 25.0, Act::Media(Cmd::Next));
    }

    let mute_r = vol_row.cut_left(26.0);
    ui.p.icon(if st.sound.muted { g::MUTE } else { g::VOLUME[1] }, mute_r, 14.0, if st.sound.muted { c.warn } else { c.faint });
    ui.spot(mute_r, tr("Mute"), 12.0, Act::Mute).role = Role::Toggle(st.sound.muted);
    let max_r = vol_row.cut_right(26.0);
    ui.p.icon(g::VOLUME[3], max_r, 15.0, c.faint);
    let track = vol_row.inset(6.0, 0.0);
    let v = if st.sound.muted { 0.0 } else { st.sound.volume.clamp(0.0, 1.0) };
    let bar = rect(track.x, track.cy() - 3.5, track.w, 7.0);
    ui.p.fill(bar, 3.5, if c.dark { Color::WHITE.alpha(0.20) } else { Color::BLACK.alpha(0.14) });
    ui.p.fill(rect(bar.x, bar.y, (bar.w * v).max(if v > 0.0 { 7.0 } else { 0.0 }), bar.h), 3.5, if c.dark { Color::WHITE.alpha(0.88) } else { c.text });
    let s = ui.spot(track, tr("Volume"), 0.0, Act::Slide(Slide::Volume));
    s.role = Role::Slider;
    s.glow = None;
    s.value = v;
}

/// Returns `(glyph, localized_label, active_icon_color_when_actually_ON, toggle_pop_color, click_action)`.
/// Action/shortcut tiles ALWAYS return `None` for `active_icon_color` so nothing fakes being ON.
fn tile_spec(st: &State, id: &str) -> Option<(char, String, Option<Color>, Option<Color>, Act)> {
    let dark = st.pal.dark;
    let focus = st.timer.as_ref().is_some_and(|t| t.focus);
    let eco = st.mode == Some(Mode::Efficiency) || st.battery.is_some_and(|b| b.saver);
    let dnd = st.cfg.alerts.do_not_disturb;
    Some(match id {
        "airplane" => (
            g::AIRPLANE,
            tr("Airplane mode").into(),
            st.net.airplane.then_some(IOS_GREEN),
            Some(IOS_GREEN),
            Act::Airplane(!st.net.airplane),
        ),
        "theme" => (
            g::CONTRAST,
            tr("Dark mode").into(),
            dark.then_some(INK_DARK),
            Some(INK_DARK),
            Act::Set(Rc::new(move |c| c.look.theme = if dark { smooth_core::config::Theme::Light } else { smooth_core::config::Theme::Dark })),
        ),
        "quiet" => (
            g::MOON,
            tr("Do Not Disturb").into(),
            dnd.then_some(INK_DARK),
            Some(INK_DARK),
            Act::Set(Rc::new(|c| c.alerts.do_not_disturb ^= true)),
        ),
        "focus" => (
            g::FOCUS,
            tr("Focus").into(),
            focus.then_some(IOS_BLUE),
            Some(IOS_BLUE),
            if focus { Act::TimerStop } else { Act::Focus },
        ),
        "eco" => (
            g::LEAF,
            tr("Power saving").into(),
            eco.then_some(IOS_GREEN),
            Some(IOS_GREEN),
            Act::Mode(if eco { Mode::Balanced } else { Mode::Efficiency }),
        ),
        "screenshot" => (g::PICTURE, tr("Screenshot").into(), None, None, Act::Url("ms-screenclip:".into())),
        "picker" => (g::PICKER, tr("Colour picker").into(), None, None, Act::ColorPicker),
        "night" => (g::NIGHT, tr("Night light").into(), st.night_light_on.then_some(IOS_AMBER), None, Act::Url("ms-settings:nightlight".into())),
        "cast" => (g::CAST, tr("Cast").into(), None, None, Act::Url("ms-settings-connectabledevices:devicediscovery".into())),
        "location" => (g::PLACE, tr("Location").into(), st.location_on.then_some(IOS_BLUE), None, Act::Url("ms-settings:privacy-location".into())),
        "lock" => (g::LOCK, tr("Lock").into(), None, None, Act::Session(Session::Lock)),
        "taskmgr" => (g::SPEED, tr("Task Manager").into(), None, None, Act::Url("taskmgr.exe".into())),
        "access" => (g::ACCESS, tr("Accessibility").into(), None, None, Act::Url("ms-settings:easeofaccess".into())),
        "display" => (g::SCREEN, tr("Display").into(), None, None, Act::Url("ms-settings:display".into())),
        "clips" => (g::STASH, tr("Clipboard").into(), None, None, Act::Open(What::Clips)),
        "settings" => (g::SETTINGS, tr("Settings").into(), None, None, Act::Open(What::Settings(Page::General))),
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
    let wifi_on = n.wifi.unwrap_or(n.online);
    let bt_on = n.bluetooth.unwrap_or(false);
    let wifi_name = if !wifi_on {
        "Wi-Fi"
    } else if !n.name.is_empty() {
        &n.name
    } else if let Some(w) = n.networks.iter().find(|x| x.connected) {
        &w.ssid
    } else {
        "Wi-Fi"
    };

    // ── Top status strip (clean Windows-native indicators — no fake carrier/mobile icons) ──
    let mut hdr = a.cut_top(30.0);
    let set_b = hdr.cut_left(30.0).center(30.0, 30.0);
    glass_fill(ui, set_b, 15.0);
    ui.p.icon(g::SETTINGS, set_b, 14.0, c.text);
    ui.spot(set_b, tr("Settings"), 15.0, Act::Open(What::Settings(Page::General))).glow = None;
    hdr.cut_left(10.0);
    let status_lbl = if !wifi_on {
        tr("Offline").to_string()
    } else if n.wireless {
        format!("{wifi_name} — Wi-Fi")
    } else {
        wifi_name.to_string()
    };

    // Far right: Edit button pill so customizing tiles ("here and there") is one obvious click away.
    let edit_w = ui.p.measure(tr("Edit"), 11.2, 600) + 32.0;
    let edit_p = hdr.cut_right(edit_w).center(edit_w, 24.0);
    glass_fill(ui, edit_p, 12.0);
    ui.p.icon(g::EDIT, rect(edit_p.x + 8.0, edit_p.y, 14.0, edit_p.h), 11.5, c.text);
    ui.text(tr("Edit"), rect(edit_p.x + 25.0, edit_p.y, edit_p.w - 30.0, edit_p.h), 11.2, 600, c.text);
    ui.spot(edit_p, tr("Edit"), 12.0, Act::Open(What::Quick(Quick::Edit))).glow = None;
    hdr.cut_right(10.0);

    // Compact battery pill (clicking opens Power popup).
    if let Some(b) = &st.battery {
        let bt = format!("{}%", b.percent);
        let bw = ui.p.measure(&bt, 10.8, 600) + 28.0;
        let bp = hdr.cut_right(bw).center(bw, 22.0);
        glass_fill(ui, bp, 11.0);
        ui.p.icon(battery_glyph(b), rect(bp.x + 5.0, bp.y, 15.0, bp.h), 12.5, if b.plugged { IOS_GREEN } else { c.dim });
        ui.text(&bt, rect(bp.x + 21.0, bp.y, bp.w - 25.0, bp.h), 10.8, 600, c.text);
        ui.spot(bp, tr("Power"), 11.0, Act::Open(What::Quick(Quick::Power))).glow = None;
        hdr.cut_right(8.0);
    }
    if wifi_on {
        ui.p.icon(net_glyph(st), hdr.cut_right(18.0), 12.5, c.dim);
        hdr.cut_right(6.0);
    }
    if bt_on {
        ui.p.icon(g::BLUETOOTH, hdr.cut_right(15.0), 12.0, c.dim);
        hdr.cut_right(6.0);
    }
    if st.net.devices.iter().any(|d| d.connected) {
        ui.p.icon(g::HEADPHONES, hdr.cut_right(16.0), 12.0, c.dim);
        hdr.cut_right(6.0);
    }
    let sp = speed(st.stats.down.max(st.stats.up));
    let sw = ui.p.measure(&sp, 10.2, 600) + 4.0;
    ui.text(&sp, hdr.cut_right(sw), 10.2, 600, c.dim);
    hdr.cut_right(6.0);
    ui.text(&status_lbl, hdr, 12.5, 600, c.text);

    a.cut_top(12.0);
    let home_bar = a.cut_bottom(10.0);
    let hb = home_bar.center(84.0, 3.5);
    ui.p.fill(hb, 1.75, if c.dark { Color::WHITE.alpha(0.32) } else { Color::BLACK.alpha(0.24) });
    a.cut_bottom(4.0);

    // ── Left Core Cluster (344px) + Right Customizable 4×3 Orb Matrix (358px) ──
    let mut left = a.cut_left(344.0);
    a.cut_left(18.0);
    let mut right = a;

    // LEFT ROW 1: Wi-Fi pill + Bluetooth pill (lit ONLY when radio is ON).
    let row1 = left.cut_top(60.0).columns(2, 12.0);
    wide_pill(
        ui,
        row1[0],
        if wifi_on { net_glyph(st) } else { g::WIFI[0] },
        g::WIFI[3],
        wifi_name,
        Some(if wifi_on { if n.online { tr("Connected") } else { tr("On") } } else { tr("Off") }),
        wifi_on,
        None,
        Act::Open(What::Quick(Quick::Wifi)),
        n.wifi.map(|on| Act::Wifi(!on)),
    );
    let bt_sub = match n.devices.iter().find(|d| d.connected) {
        _ if n.bluetooth.is_none() || !bt_on => tr("Off"),
        Some(d) => &d.name,
        None => tr("On"),
    };
    wide_pill(
        ui,
        row1[1],
        g::BLUETOOTH,
        g::BLUETOOTH,
        "Bluetooth",
        Some(bt_sub),
        bt_on,
        Some(IOS_BLUE),
        Act::Open(What::Quick(Quick::Bluetooth)),
        n.bluetooth.map(|on| Act::Bluetooth(!on)),
    );
    left.cut_top(12.0);

    // LEFT ROW 2: Square Now Playing card + Square Connected Devices & Displays tile.
    let row2 = left.cut_top(130.0).columns(2, 12.0);
    mini_media(ui, row2[0]);
    devices_tile(ui, row2[1]);
    left.cut_top(10.0);

    // LEFT ROW 3: Horizontal Brightness pill slider + Do Not Disturb (Moon) circle orb.
    let mut b_row = left.cut_top(46.0);
    let moon_orb = b_row.cut_right(46.0).center(46.0, 46.0);
    b_row.cut_right(10.0);
    let bright_val = brightness(st, ui.ctx).map_or(0.8, |s| s.level);
    let bright_mon = brightness(st, ui.ctx).map(|s| s.monitor).unwrap_or(ui.ctx.monitor);
    pill_slider(ui, b_row, bright_val, g::SUN, tr("Brightness"), Slide::Brightness(bright_mon));
    let dnd = st.cfg.alerts.do_not_disturb;
    if dnd {
        ui.p.circle(moon_orb.cx(), moon_orb.cy(), 23.0, Color::WHITE.alpha(0.95));
        contour_glass_border(ui, moon_orb, 23.0, None);
        ui.p.icon(g::MOON, moon_orb, 19.0, INK_DARK);
    } else {
        glass_fill(ui, moon_orb, 23.0);
        ui.p.icon(g::MOON, moon_orb, 19.0, c.text);
    }
    let moon_s = ui.spot(moon_orb, tr("Do Not Disturb"), 23.0, Act::Set(Rc::new(|c| c.alerts.do_not_disturb ^= true)));
    moon_s.glow = None;
    moon_s.anim = Some(ToggleAnim { orb: moon_orb, glyph: g::MOON, size: 19.0, col: INK_DARK, on: !dnd });
    left.cut_top(10.0);

    // LEFT ROW 4: Horizontal Volume pill slider + Speaker/Mute circle orb (instant Sound <-> Silent!).
    let mut v_row = left.cut_top(46.0);
    let spk_orb = v_row.cut_right(46.0).center(46.0, 46.0);
    v_row.cut_right(10.0);
    let vol_icon = if st.sound.muted { g::MUTE } else { g::NOTE };
    pill_slider(ui, v_row, if st.sound.muted { 0.0 } else { st.sound.volume }, vol_icon, tr("Volume"), Slide::Volume);
    if !st.sound.muted {
        ui.p.circle(spk_orb.cx(), spk_orb.cy(), 23.0, Color::WHITE.alpha(0.95));
        contour_glass_border(ui, spk_orb, 23.0, None);
        ui.p.icon(volume_glyph(st), spk_orb, 19.0, INK_DARK);
    } else {
        glass_fill(ui, spk_orb, 23.0);
        ui.p.icon(g::BELL_OFF, spk_orb, 18.0, c.text);
    }
    let spk_s = ui.spot(spk_orb, if st.sound.muted { tr("Silent") } else { tr("Sound") }, 23.0, Act::Mute);
    spk_s.alt = Act::Open(What::Quick(Quick::Sound));
    spk_s.glow = None;
    let unmute_glyph = match (st.sound.volume * 100.0) as u32 {
        0..=33 => g::VOLUME[1],
        34..=66 => g::VOLUME[2],
        _ => g::VOLUME[3],
    };
    spk_s.anim = Some(ToggleAnim {
        orb: spk_orb,
        glyph: if st.sound.muted { unmute_glyph } else { g::BELL_OFF },
        size: 19.0,
        col: INK_DARK,
        on: st.sound.muted,
    });

    // ── RIGHT HALF: Your exact customizable Windows tile pages + Background tray page ──
    let tiles = enabled_tiles(st);
    let tile_pages = tiles.len().div_ceil(PAGE_TILES).max(1);
    let has_tray = !tray(st).is_empty();
    let total_pages = tile_pages + has_tray as usize;
    let page = (st.quick_page as usize).min(total_pages.saturating_sub(1));

    if total_pages > 1 {
        let dots_r = right.cut_bottom(14.0);
        let dot_cols = dots_r.center((total_pages as f32) * 16.0, 12.0).columns(total_pages, 6.0);
        for (idx, dr) in dot_cols.into_iter().enumerate() {
            let on = idx == page;
            ui.p.circle(dr.cx(), dr.cy(), if on { 3.3 } else { 2.7 }, if on { c.text } else { c.faint });
            let lbl = if idx < tile_pages { tr("Quick settings") } else { tr("In the background") };
            ui.spot(dr, lbl, 6.0, Act::QuickPage(idx as u8)).glow = None;
        }
        right.cut_bottom(6.0);
    } else {
        right.cut_bottom(20.0);
    }

    // Right column pages (tiles + Background tray) live inside `ui.out.body` so sliding
    // glides ONLY the right matrix — Wi-Fi, Bluetooth, Media, Devices, and Sliders stay bolted still.
    ui.out.body = Some((right, right.h));
}

fn main_right_body(ui: &mut Ui, mut right: Rect) {
    let (st, c) = (ui.st, ui.c);
    let tiles = enabled_tiles(st);
    let tile_pages = tiles.len().div_ceil(PAGE_TILES).max(1);
    let has_tray = !tray(st).is_empty();
    let total_pages = tile_pages + has_tray as usize;
    let page = (st.quick_page as usize).min(total_pages.saturating_sub(1));

    if page < tile_pages {
        let slice = &tiles[page * PAGE_TILES..((page + 1) * PAGE_TILES).min(tiles.len())];
        let row_h = (right.h - 12.0) / 3.0;
        let rows = (0..3).map(|i| rect(right.x, right.y + i as f32 * (row_h + 6.0), right.w, row_h));
        for (row_ids, row_r) in slice.chunks(4).zip(rows) {
            for (id, cell) in row_ids.iter().zip(row_r.columns(4, 6.0)) {
                if let Some((gl, label, on_col, pop_col, act)) = tile_spec(st, id) {
                    // Right-clicking any orb opens Edit so rearranging tiles is effortless.
                    matrix_orb(ui, cell, gl, &label, on_col, pop_col, act, Act::Open(What::Quick(Quick::Edit)));
                }
            }
        }
    } else {
        let icons = tray(st);
        ui.text(tr("In the background"), right.cut_top(26.0).inset(6.0, 0.0), 12.0, 600, c.dim);
        for row in icons.chunks(TRAY_COLS) {
            for (i, r) in row.iter().zip(right.cut_top(58.0).columns(TRAY_COLS, 6.0)) {
                let t = &st.tray[*i];
                let q = r.center(46.0, 46.0);
                glass_fill(ui, q, 23.0);
                let tip = if t.tip.is_empty() { tr("App in the background").to_string() } else { t.tip.replace(['\r', '\n'], " ") };
                let s = ui.spot(q, &tip, 23.0, Act::Tray(*i));
                s.alt = Act::TrayMenu(*i);
                s.glow = None;
                s.tip = Some(tip);
                ui.picture(&IconRef::File(format!("tray:{i}")), q.center(22.0, 22.0));
            }
        }
        let pin_w = ui.p.measure(tr("Pin icons"), 12.0, 600) + 34.0;
        let pin_r = right.cut_bottom(30.0).cut_left(pin_w);
        ui.button(pin_r, Some(g::PIN), tr("Pin icons"), Kind::Normal, Act::Open(What::Quick(Quick::Tray)));
    }
}

/// Full Tile Editor: reorder shown tiles (`↑` / `↓`), remove (`×`), and add hidden Windows tiles (`+`).
fn edit_tiles(ui: &mut Ui, mut a: Rect) {
    let st = ui.st;
    head(ui, &mut a, tr("Edit"), None);
    let foot = a.cut_bottom(38.0);
    ui.button(foot, None, tr("Done"), Kind::Primary, Act::Open(What::Quick(Quick::Main)));
    a.cut_bottom(8.0);
    let shown = enabled_tiles(st);
    let hidden: Vec<&(&str, &str)> = TILE_CATALOG.iter().filter(|t| !shown.iter().any(|s| s == t.0)).collect();
    let total_h = 26.0 + shown.len() as f32 * 40.0 + if hidden.is_empty() { 0.0 } else { 34.0 + hidden.len() as f32 * 40.0 };
    ui.out.body = Some((a, total_h));
}

fn head(ui: &mut Ui, a: &mut Rect, title: &str, switch: Option<(bool, Act)>) {
    let mut h = a.cut_top(36.0);
    a.cut_top(12.0);
    ui.icon_button(h.cut_left(34.0).center(32.0, 32.0), g::BACK, tr("Back"), Act::Open(What::Quick(Quick::Main)));
    h.cut_left(8.0);
    if let Some((on, act)) = switch {
        ui.toggle(h.cut_right(46.0), 0.0, 12.0, on, title, act);
    }
    ui.text(title, h, 15.0, 600, ui.c.text);
}

fn wifi(ui: &mut Ui, mut a: Rect) {
    let st = ui.st;
    let on = st.net.wifi.unwrap_or(false);
    popup_header(ui, &mut a, "Wi-Fi", st.net.wifi.map(|on| (on, Act::Wifi(!on))));
    let foot = a.cut_bottom(44.0);
    glass_pill_button(ui, foot, tr("More settings"), Act::Url("ms-settings:network-wifi".into()));
    a.cut_bottom(12.0);
    if !on {
        ui.empty(a, g::WIFI[0], tr("Wi-Fi is off"), "");
    } else if st.net.blocked {
        ui.empty(rect(a.x, a.y, a.w, a.h - 40.0), g::PLACE, tr("Windows hides the network list"), tr("Allow location access for desktop apps"));
        glass_pill_button(ui, rect(a.cx() - 90.0, a.bottom() - 104.0, 180.0, 36.0), tr("Open settings"), Act::Url("ms-settings:privacy-location".into()));
    } else {
        let right = if st.net.scanning { (tr("Scanning…"), Act::None) } else { (tr("Refresh"), Act::ScanNet) };
        let sub_lbl = if st.net.networks.iter().any(|w| w.connected) { tr("Connected") } else { tr("Other networks") };
        popup_subheader(ui, &mut a, sub_lbl, Some(right));
        if st.net.networks.is_empty() {
            ui.empty(a, g::WIFI[4], tr("Looking for networks…"), "");
        } else {
            let has_conn = st.net.networks.iter().any(|w| w.connected);
            let has_other = st.net.networks.iter().any(|w| !w.connected);
            let hdr_h = if has_conn && has_other { 26.0 } else { 0.0 };
            let ask = st.wifi_ask.is_some() as u8 as f32 * 46.0;
            ui.out.body = Some((a, st.net.networks.len() as f32 * 46.0 + hdr_h + ask));
        }
    }
}

fn bluetooth(ui: &mut Ui, mut a: Rect) {
    let st = ui.st;
    let on = st.net.bluetooth.unwrap_or(false);
    popup_header(ui, &mut a, "Bluetooth", st.net.bluetooth.map(|on| (on, Act::Bluetooth(!on))));
    let foot = a.cut_bottom(44.0);
    glass_pill_button(ui, foot, tr("More settings"), Act::Url("ms-settings:bluetooth".into()));
    a.cut_bottom(12.0);
    if !on {
        ui.empty(a, g::BLUETOOTH, tr("Bluetooth is off"), "");
    } else {
        let right = if st.net.scanning { (tr("Scanning…"), Act::None) } else { (tr("Refresh"), Act::ScanNet) };
        popup_subheader(ui, &mut a, tr("Paired"), Some(right));
        if st.net.devices.is_empty() {
            ui.empty(a, g::BLUETOOTH, tr("No paired devices"), "");
        } else {
            ui.out.body = Some((a, st.net.devices.len() as f32 * 48.0));
        }
    }
}

fn power(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    popup_header(ui, &mut a, tr("Power"), None);
    if let Some(b) = &st.battery {
        let mut r = a.cut_top(64.0);
        a.cut_top(12.0);
        glass_fill(ui, r, 20.0);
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
        ui.text(tr("Mode"), a.cut_top(26.0).inset(4.0, 0.0), 12.5, 500, c.dim);
        let items: Vec<_> = [Mode::Efficiency, Mode::Balanced, Mode::Performance].into_iter().map(|x| (mode_name(x).to_string(), x == m, Act::Mode(x))).collect();
        ui.segments(a.cut_top(40.0), &items);
        a.cut_top(12.0);
    }
    ui.text(tr("Plan"), a.cut_top(26.0).inset(4.0, 0.0), 12.5, 500, c.dim);
    let plan_count = st.plans.len();
    for (idx, p) in st.plans.iter().enumerate() {
        let r = a.cut_top(44.0);
        choice_row(ui, r, &p.name, p.active, Act::Plan(p.id), idx + 1 < plan_count);
    }
    a.cut_top(10.0);
    glass_pill_button(ui, a.cut_top(42.0), tr("More settings"), Act::Url("ms-settings:powersleep".into()));
    a.cut_top(8.0);
    let tb_lbl = if st.cfg.general.replace_taskbar { tr("Default taskbar") } else { tr("Replace the taskbar") };
    glass_pill_button(ui, a.cut_top(40.0), tb_lbl, Act::Set(Rc::new(|c| c.general.replace_taskbar ^= true)));
}

fn choice_row(ui: &mut Ui, r: Rect, label: &str, on: bool, act: Act, divider: bool) {
    let c = ui.c;
    let mut a = r.inset(4.0, 0.0);
    if on {
        ui.p.icon(g::CHECK, a.cut_right(22.0), 13.5, c.accent);
    }
    ui.text(label, a, 13.8, if on { 600 } else { 400 }, if on { c.text } else { c.text.alpha(0.88) });
    let s = ui.spot(r, label, 12.0, act);
    s.role = Role::Radio(on);
    s.glow = None;
    if divider {
        hairline(ui, r);
    }
}

pub fn body(ui: &mut Ui, q: Quick) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    match q {
        Quick::Edit => {
            let shown = enabled_tiles(st);
            let n = shown.len();
            ui.text(tr("Shown"), a.cut_top(24.0).inset(4.0, 0.0), 12.0, 600, c.dim);
            for (idx, id) in shown.iter().enumerate() {
                let mut r = a.cut_top(40.0).inset(2.0, 2.0);
                ui.p.fill(r, 11.0, c.card);
                let glyph = tile_spec(st, id).map_or(g::APPS, |t| t.0);
                let label = tile_spec(st, id).map(|t| t.1).unwrap_or_else(|| id.clone());
                r = r.inset(8.0, 0.0);
                ui.p.icon(glyph, r.cut_left(24.0), 15.0, c.text);
                r.cut_left(8.0);
                let rm = r.cut_right(28.0).center(26.0, 26.0);
                ui.icon_button(rm, g::CLOSE, tr("Remove"), Act::ToggleTile(id.clone()));
                let dn = r.cut_right(28.0).center(26.0, 26.0);
                if idx + 1 < n {
                    ui.icon_button(dn, g::DOWN, tr("Move down"), Act::MoveTile(id.clone(), 1));
                }
                let up = r.cut_right(28.0).center(26.0, 26.0);
                if idx > 0 {
                    ui.icon_button(up, g::UP, tr("Move up"), Act::MoveTile(id.clone(), -1));
                }
                ui.text(&label, r, 13.0, 500, c.text);
            }
            let hidden: Vec<&(&str, &str)> = TILE_CATALOG.iter().filter(|t| !shown.iter().any(|s| s == t.0)).collect();
            if !hidden.is_empty() {
                a.cut_top(10.0);
                ui.text(tr("Add more"), a.cut_top(24.0).inset(4.0, 0.0), 12.0, 600, c.dim);
                for (id, label_key) in hidden {
                    let mut r = a.cut_top(40.0).inset(2.0, 2.0);
                    ui.p.fill(r, 11.0, c.well);
                    let glyph = tile_spec(st, id).map_or(g::APPS, |t| t.0);
                    r = r.inset(8.0, 0.0);
                    ui.p.icon(glyph, r.cut_left(24.0), 15.0, c.dim);
                    r.cut_left(8.0);
                    let add = r.cut_right(32.0).center(28.0, 28.0);
                    ui.icon_button(add, g::ADD, tr("Add"), Act::ToggleTile((*id).into()));
                    ui.text(tr(label_key), r, 13.0, 400, c.dim);
                }
            }
        }
        Quick::Tray => {
            for i in tray(st) {
                let r = a.cut_top(46.0).inset(0.0, 2.0);
                let key = st.tray[i].pin_key.clone();
                let label = tray_label(st, i);
                let on = st.cfg.bar.tray_pins.contains(&key);
                ui.p.fill(r, 13.0, c.card);
                ui.toggle(r, 12.0, 13.0, on, &label, toggle_pin(key));
                let mut row = r.inset(12.0, 0.0);
                ui.picture(&IconRef::File(format!("tray:{i}")), row.cut_left(22.0).center(16.0, 16.0));
                row.cut_left(10.0);
                row.cut_right(54.0);
                ui.text(&label, row, 13.0, 500, c.text);
            }
        }
        Quick::Wifi => {
            let draw_net = |ui: &mut Ui, a: &mut Rect, w: &smooth_platform::net::Wifi, divider: bool| {
                let row = a.cut_top(46.0);
                let ask = w.secure && !w.known;
                let s = ui.spot(row, &w.ssid, 12.0, if w.connected { Act::Disconnect } else { Act::Connect(w.ssid.clone(), ask) });
                s.role = Role::Radio(w.connected);
                s.glow = None;
                let mut r = row.inset(4.0, 0.0);
                // Crisp Wi-Fi icon with tiny lock badge bottom-right (matches reference image).
                let icon_box = r.cut_left(28.0);
                let sig_col = if w.connected || w.signal >= 65 { c.text } else { c.text.alpha(0.68) };
                ui.p.icon(g::WIFI[(w.signal as usize / 25).clamp(1, 4)], icon_box, 19.0, sig_col);
                if w.secure {
                    ui.p.icon(g::LOCK, rect(icon_box.right() - 10.0, icon_box.cy() + 2.0, 10.0, 10.0), 8.5, sig_col);
                }
                r.cut_left(12.0);
                if w.connected {
                    ui.p.icon(g::CHECK, r.cut_right(20.0), 13.5, c.accent);
                    ui.text(&w.ssid, r, 14.0, 600, c.text);
                } else if st.net.failed.as_deref() == Some(&w.ssid) {
                    ui.text(&w.ssid, rect(r.x, r.y + 4.0, r.w, 20.0), 14.0, 500, c.text);
                    ui.text(tr("Could not connect"), rect(r.x, r.y + 22.0, r.w, 16.0), 11.2, 400, c.warn);
                } else {
                    ui.text(&w.ssid, r, 14.0, 500, c.text.alpha(0.92));
                }
                if divider {
                    hairline(ui, row);
                }
                if st.wifi_ask.as_deref() == Some(&w.ssid) {
                    let mut f = a.cut_top(46.0).inset(0.0, 4.0);
                    glass_pill_button(ui, f.cut_right(92.0), tr("Connect"), Act::Submit(Field::WifiPassword));
                    f.cut_right(8.0);
                    ui.field(f, Field::WifiPassword, tr("Password"), Some(g::KEY), 13.0);
                }
            };
            let conns: Vec<_> = st.net.networks.iter().filter(|w| w.connected).collect();
            let others: Vec<_> = st.net.networks.iter().filter(|w| !w.connected).collect();
            let has_conn = !conns.is_empty();
            for (idx, w) in conns.iter().enumerate() {
                draw_net(ui, &mut a, w, idx + 1 < conns.len());
            }
            if has_conn && !others.is_empty() {
                ui.text(tr("Other networks"), a.cut_top(26.0).inset(4.0, 0.0), 12.0, 500, c.dim);
            }
            for (idx, w) in others.iter().enumerate() {
                draw_net(ui, &mut a, w, idx + 1 < others.len());
            }
        }
        Quick::Bluetooth => {
            let n = st.net.devices.len();
            for (idx, d) in st.net.devices.iter().enumerate() {
                let row = a.cut_top(48.0);
                let mut r = row.inset(4.0, 0.0);
                ui.p.icon(g::BLUETOOTH, r.cut_left(24.0), 17.5, if d.connected { c.accent } else { c.text.alpha(0.75) });
                r.cut_left(12.0);
                if let Some(b) = d.battery {
                    ui.right(&format!("{b}%"), r.cut_right(44.0), 12.5, 600, c.dim);
                }
                ui.text(&d.name, rect(r.x, r.y + 4.0, r.w, 20.0), 14.0, if d.connected { 600 } else { 500 }, c.text);
                ui.text(if d.connected { tr("Connected") } else { tr("Paired") }, rect(r.x, r.y + 22.0, r.w, 16.0), 11.2, 400, c.dim);
                if idx + 1 < n {
                    hairline(ui, row);
                }
            }
        }
        Quick::Sound => {
            let n = st.sound.devices.len();
            for (idx, d) in st.sound.devices.iter().enumerate() {
                let r = a.cut_top(44.0);
                choice_row(ui, r, &d.name, d.id == st.sound.device, Act::Output(d.id.clone()), idx + 1 < n);
            }
            a.cut_top(12.0);
            ui.text(tr("Apps"), a.cut_top(26.0).inset(4.0, 0.0), 12.5, 500, c.dim);
            a.cut_top(4.0);
            sessions(ui, a);
        }
        Quick::Main if st.mixer => sessions(ui, a),
        Quick::Main => main_right_body(ui, a),
        _ => {}
    }
}

#[cfg(test)]
fn session_height(st: &State) -> f32 {
    st.sound.sessions.len().max(1) as f32 * 56.0
}

fn sessions(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixer_keeps_volume_and_tray_in_place() {
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, polish: false, accent: None };
        let mut st = State::new(Default::default(), look);
        let ctx = Ctx { apps: 10, monitor: 1, w: 1920.0, h: 1080.0 };
        let closed = size(&st, ctx, Quick::Main);
        st.mixer = true;
        assert_eq!(size(&st, ctx, Quick::Main), closed);
        assert_eq!(session_height(&st), 56.0);
        st.sound.sessions = vec![smooth_platform::audio::Session { exe: String::new(), volume: 0.5, muted: false, playing: true }; 10];
        assert_eq!(size(&st, ctx, Quick::Main), closed);
        assert_eq!(session_height(&st), 560.0);
    }
}
