//! What makes the bar feel alive: coming out from under the pointer, icons that give way and hop,
//! light spreading from a click. All of it runs in the compositor. Sizes are physical pixels.
use crate::glass::{fade, go, scale, single, span, ui_color, Glass};
use crate::{Bitmap, Gfx, Painter};
use smooth_motion::Spring;
use smooth_shapes::color::Color;
use smooth_shapes::Rect;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::UI::Composition::*;
use windows_numerics::{Vector2, Vector3};

/// How far something is from its place, and how large.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Away {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

/// Takes a piece of glass over the edge of the screen and back. What the glass does by itself
/// happens inside, so neither has to know about the other.
pub struct Carrier {
    pub visual: ContainerVisual,
    /// From when on nothing of it can be seen.
    gone: Cell<Option<Instant>>,
}

impl Carrier {
    pub fn new(gfx: &Gfx, glass: &Glass) -> Result<Carrier> {
        let visual = gfx.compositor.CreateContainerVisual()?;
        visual.Children()?.InsertAtTop(&glass.root)?;
        glass.rest(&visual.cast()?)?;
        Ok(Carrier { visual, gone: Cell::new(None) })
    }
    /// Out of sight, at once.
    pub fn stow(&self) -> Result<()> {
        self.gone.set(Some(Instant::now()));
        fade(&self.visual, None, 0.0, Duration::ZERO, Duration::ZERO)
    }
    /// Come from there to where it belongs. If it has not quite left yet, it just turns around.
    pub fn enter(&self, from: Away, on: Option<Spring>, after: Duration, time: Duration) -> Result<()> {
        let hidden = self.gone.take().is_some_and(|t| Instant::now() >= t);
        let start = |v| hidden.then_some(v);
        let after = if hidden { after } else { Duration::ZERO };
        go(&self.visual, h!("Offset.X"), start(from.x), 0.0, on, after)?;
        go(&self.visual, h!("Offset.Y"), start(from.y), 0.0, on, after)?;
        scale(&self.visual, start(from.scale), 1.0, on, after)?;
        fade(&self.visual, start(0.0), 1.0, time, after)
    }
    /// Go there and disappear.
    pub fn leave(&self, to: Away, on: Option<Spring>, after: Duration, time: Duration) -> Result<()> {
        self.gone.set(Some(Instant::now() + after + time));
        go(&self.visual, h!("Offset.X"), None, to.x, on, after)?;
        go(&self.visual, h!("Offset.Y"), None, to.y, on, after)?;
        scale(&self.visual, None, to.scale, on, after)?;
        fade(&self.visual, None, 0.0, time, after)
    }
}

/// Leave the ground and land again, `up` pixels high, squashed a little on both occasions.
/// The centre point of the visual is where it stands.
pub fn hop(v: &Visual, up: f32, time: Duration) -> Result<()> {
    if time.is_zero() {
        return Ok(());
    }
    let c = v.Compositor()?;
    let rise = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.2, Y: 0.75 }, Vector2 { X: 0.45, Y: 1.0 })?;
    let fall = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.55, Y: 0.0 }, Vector2 { X: 0.8, Y: 0.25 })?;
    let move_through = |name: &HSTRING, keys: &[(f32, f32, &CubicBezierEasingFunction)]| -> Result<()> {
        let a = c.CreateScalarKeyFrameAnimation()?;
        for (t, x, e) in keys {
            a.InsertKeyFrameWithEasingFunction(*t, *x, *e)?;
        }
        a.SetDuration(span(time))?;
        v.StartAnimation(name, &a)
    };
    move_through(h!("Offset.Y"), &[(0.08, 0.0, &fall), (0.36, -up, &rise), (0.64, 0.0, &fall), (0.80, -up * 0.16, &rise), (1.0, 0.0, &fall)])?;
    move_through(h!("Scale.X"), &[(0.08, 1.08, &fall), (0.24, 0.95, &rise), (0.60, 0.98, &fall), (0.70, 1.10, &rise), (1.0, 1.0, &rise)])?;
    move_through(h!("Scale.Y"), &[(0.08, 0.88, &fall), (0.24, 1.07, &rise), (0.60, 1.02, &fall), (0.70, 0.88, &rise), (1.0, 1.0, &rise)])
}
/// Sink by about `down` pixels and come back up: what it stands for went away.
pub fn dip(v: &Visual, down: f32, on: Option<Spring>) -> Result<()> {
    let Some(s) = on else { return Ok(()) };
    let a = v.Compositor()?.CreateSpringScalarAnimation()?;
    a.SetDampingRatio(s.zeta)?;
    a.SetPeriod(span(s.period()))?;
    a.SetFinalValue(&single(0.0)?)?;
    a.SetInitialVelocity(down * s.omega * 1.7)?;
    v.StartAnimation(h!("Offset.Y"), &a)?;
    scale(v, None, 1.0, on, Duration::ZERO)
}

/// Smooth compositor transition when a window opens, minimizes, or closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinMove {
    Open,
    Minimize,
    Close,
}

/// A lightweight frosted-glass card gliding smoothly in the GPU compositor between a window's
/// screen bounds and its dock icon (zero CPU capture, zero stutter).
pub fn window_ghost(gfx: &Rc<Gfx>, win_r: Rect, icon_r: Rect, dark: bool, kind: WinMove, time: Duration) -> Result<ContainerVisual> {
    let c = &gfx.compositor;
    let card = c.CreateSpriteVisual()?;
    let geo = c.CreateRoundedRectangleGeometry()?;
    let (w, h) = (win_r.w.max(20.0), win_r.h.max(20.0));
    geo.SetSize(Vector2 { X: w, Y: h })?;
    let r = (18.0_f32).min(w.min(h) * 0.12);
    geo.SetCornerRadius(Vector2 { X: r, Y: r })?;
    let clip = c.CreateGeometricClipWithGeometry(&geo)?;
    card.SetSize(Vector2 { X: w, Y: h })?;
    card.SetClip(&clip)?;
    let fill = if dark { Color::WHITE.alpha(0.14) } else { Color::WHITE.alpha(0.40) };
    card.SetBrush(&c.CreateColorBrushWithColor(ui_color(fill))?)?;
    // Subtle luminous border around the ghost card so the motion reads crisply.
    let rim_v = c.CreateShapeVisual()?;
    rim_v.SetSize(Vector2 { X: w, Y: h })?;
    let rim_geo = c.CreateRoundedRectangleGeometry()?;
    rim_geo.SetSize(Vector2 { X: (w - 1.5).max(1.0), Y: (h - 1.5).max(1.0) })?;
    rim_geo.SetOffset(Vector2 { X: 0.75, Y: 0.75 })?;
    rim_geo.SetCornerRadius(Vector2 { X: r, Y: r })?;
    let shape = c.CreateSpriteShapeWithGeometry(&rim_geo)?;
    shape.SetStrokeThickness(1.5)?;
    shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(Color::WHITE.alpha(if dark { 0.34 } else { 0.70 })))?)?;
    rim_v.Shapes()?.Append(&shape)?;
    card.Children()?.InsertAtTop(&rim_v)?;

    let root = c.CreateContainerVisual()?;
    root.Children()?.InsertAtTop(&card)?;
    card.SetCenterPoint(Vector3 { X: w * 0.5, Y: h * 0.5, Z: 0.0 })?;

    let ease_out = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.16, Y: 1.0 }, Vector2 { X: 0.3, Y: 1.0 })?;
    let ease_in = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.4, Y: 0.0 }, Vector2 { X: 0.85, Y: 0.45 })?;
    let icon_sx = (icon_r.w / w).clamp(0.03, 0.25);
    let icon_sy = (icon_r.h / h).clamp(0.03, 0.25);
    let ix = icon_r.cx() - w * 0.5;
    let iy = icon_r.cy() - h * 0.5;

    let anim = |target: &Visual, prop: &HSTRING, from: f32, to: f32, ease: &CubicBezierEasingFunction| -> Result<()> {
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0.0, from)?;
        a.InsertKeyFrameWithEasingFunction(1.0, to, ease)?;
        a.SetDuration(span(time))?;
        target.StartAnimation(prop, &a)
    };
    let fade_kf = |target: &Visual, keys: &[(f32, f32)]| -> Result<()> {
        let a = c.CreateScalarKeyFrameAnimation()?;
        for &(t, val) in keys {
            a.InsertKeyFrameWithEasingFunction(t, val, &ease_out)?;
        }
        a.SetDuration(span(time))?;
        target.StartAnimation(h!("Opacity"), &a)
    };

    let cv: Visual = card.cast()?;
    match kind {
        WinMove::Open => {
            anim(&cv, h!("Offset.X"), ix, win_r.x, &ease_out)?;
            anim(&cv, h!("Offset.Y"), iy, win_r.y, &ease_out)?;
            anim(&cv, h!("Scale.X"), icon_sx, 1.0, &ease_out)?;
            anim(&cv, h!("Scale.Y"), icon_sy, 1.0, &ease_out)?;
            fade_kf(&cv, &[(0.0, 0.0), (0.28, 0.72), (1.0, 0.0)])?;
        }
        WinMove::Minimize => {
            anim(&cv, h!("Offset.X"), win_r.x, ix, &ease_in)?;
            anim(&cv, h!("Offset.Y"), win_r.y, iy, &ease_in)?;
            anim(&cv, h!("Scale.X"), 1.0, icon_sx, &ease_in)?;
            anim(&cv, h!("Scale.Y"), 1.0, icon_sy, &ease_in)?;
            fade_kf(&cv, &[(0.0, 0.65), (0.65, 0.45), (1.0, 0.0)])?;
        }
        WinMove::Close => {
            card.SetOffset(Vector3 { X: win_r.x, Y: win_r.y, Z: 0.0 })?;
            anim(&cv, h!("Scale.X"), 1.0, 0.88, &ease_in)?;
            anim(&cv, h!("Scale.Y"), 1.0, 0.88, &ease_in)?;
            fade_kf(&cv, &[(0.0, 0.58), (1.0, 0.0)])?;
        }
    }
    Ok(root)
}

/// Luminous expanding glass ripple centered on a toggled orb, pill, or switch (GPU compositor).
pub fn ripple(gfx: &Rc<Gfx>, cx: f32, cy: f32, radius: f32, col: Color, time: Duration) -> Result<ContainerVisual> {
    let c = &gfx.compositor;
    let d = (radius * 2.0).max(24.0);
    let disc = c.CreateSpriteVisual()?;
    disc.SetSize(Vector2 { X: d, Y: d })?;
    disc.SetCenterPoint(Vector3 { X: d * 0.5, Y: d * 0.5, Z: 0.0 })?;
    disc.SetOffset(Vector3 { X: cx - d * 0.5, Y: cy - d * 0.5, Z: 0.0 })?;
    let brush = c.CreateRadialGradientBrush()?;
    brush.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.0, ui_color(col.alpha(0.0)))?)?;
    brush.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.55, ui_color(col.alpha(0.32)))?)?;
    brush.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.84, ui_color(col.alpha(0.58)))?)?;
    brush.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(1.0, ui_color(col.alpha(0.0)))?)?;
    disc.SetBrush(&brush)?;

    let root = c.CreateContainerVisual()?;
    root.Children()?.InsertAtTop(&disc)?;

    let ease_out = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.16, Y: 1.0 }, Vector2 { X: 0.3, Y: 1.0 })?;
    let v: Visual = disc.cast()?;
    let anim = |prop: &HSTRING, from: f32, to: f32| -> Result<()> {
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0.0, from)?;
        a.InsertKeyFrameWithEasingFunction(1.0, to, &ease_out)?;
        a.SetDuration(span(time))?;
        v.StartAnimation(prop, &a)
    };
    anim(h!("Scale.X"), 0.32, 1.65)?;
    anim(h!("Scale.Y"), 0.32, 1.65)?;
    anim(h!("Opacity"), 0.90, 0.0)?;
    Ok(root)
}

/// Crisp compositor overlay of the actual toggled orb + glyph that pops, twists, and blooms
/// directly over the button when turned ON or OFF.
#[allow(clippy::too_many_arguments)]
pub fn toggle_symbol(
    gfx: &Rc<Gfx>,
    orb: Rect,
    glyph: char,
    icon_size: f32,
    orb_fill: Color,
    glyph_col: Color,
    on: bool,
    scale: f32,
    time: Duration,
) -> Result<ContainerVisual> {
    let c = &gfx.compositor;
    let pad = 6.0;
    let lw = orb.w + pad * 2.0;
    let lh = orb.h + pad * 2.0;
    let layer = gfx.layer()?;
    layer.paint(lw, lh, scale, |p| {
        let local = Rect { x: pad, y: pad, w: orb.w, h: orb.h };
        let rad = orb.w.min(orb.h) * 0.5;
        p.circle(local.cx(), local.cy(), rad, orb_fill);
        if on {
            p.stroke(local, rad, 1.0, Color::WHITE.alpha(0.45));
        }
        p.icon(glyph, local, icon_size, glyph_col);
    })?;
    let (pw, ph) = (lw * scale, lh * scale);
    layer.visual.SetSize(Vector2 { X: pw, Y: ph })?;
    layer.visual.SetCenterPoint(Vector3 { X: pw * 0.5, Y: ph * 0.5, Z: 0.0 })?;
    layer.visual.SetOffset(Vector3 { X: orb.cx() * scale - pw * 0.5, Y: orb.cy() * scale - ph * 0.5, Z: 0.0 })?;

    let root = c.CreateContainerVisual()?;
    root.Children()?.InsertAtTop(&layer.visual)?;

    let v: Visual = layer.visual.cast()?;
    let ease_out = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.16, Y: 1.0 }, Vector2 { X: 0.3, Y: 1.0 })?;
    let ease_pop = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.22, Y: 1.35 }, Vector2 { X: 0.36, Y: 1.0 })?;
    let kf = |prop: &HSTRING, keys: &[(f32, f32)], ease: &CubicBezierEasingFunction| -> Result<()> {
        let a = c.CreateScalarKeyFrameAnimation()?;
        for (i, &(t, val)) in keys.iter().enumerate() {
            if i == 0 {
                a.InsertKeyFrame(t, val)?;
            } else {
                a.InsertKeyFrameWithEasingFunction(t, val, ease)?;
            }
        }
        a.SetDuration(span(time))?;
        v.StartAnimation(prop, &a)
    };
    if on {
        kf(h!("Scale.X"), &[(0.0, 0.56), (0.42, 1.18), (0.72, 0.96), (1.0, 1.0)], &ease_pop)?;
        kf(h!("Scale.Y"), &[(0.0, 0.56), (0.42, 1.18), (0.72, 0.96), (1.0, 1.0)], &ease_pop)?;
        kf(h!("RotationAngleInDegrees"), &[(0.0, -20.0), (0.50, 5.0), (1.0, 0.0)], &ease_out)?;
        kf(h!("Opacity"), &[(0.0, 1.0), (0.64, 1.0), (1.0, 0.0)], &ease_out)?;
    } else {
        kf(h!("Scale.X"), &[(0.0, 1.05), (0.42, 0.78), (1.0, 1.0)], &ease_out)?;
        kf(h!("Scale.Y"), &[(0.0, 1.05), (0.42, 0.78), (1.0, 1.0)], &ease_out)?;
        kf(h!("RotationAngleInDegrees"), &[(0.0, 12.0), (1.0, 0.0)], &ease_out)?;
        kf(h!("Opacity"), &[(0.0, 0.95), (1.0, 0.0)], &ease_out)?;
    }
    Ok(root)
}

/// Smooth horizontal glide on a panel's inner layer (never touches `glass.pin()` on `root`).
pub fn slide_in(v: &Visual, dx: f32, time: Duration) -> Result<()> {
    if time.is_zero() {
        return Ok(());
    }
    let c = v.Compositor()?;
    let ease_out = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.16, Y: 1.0 }, Vector2 { X: 0.3, Y: 1.0 })?;
    let anim = |prop: &HSTRING, from: f32, to: f32, dur: Duration| -> Result<()> {
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0.0, from)?;
        a.InsertKeyFrameWithEasingFunction(1.0, to, &ease_out)?;
        a.SetDuration(span(dur))?;
        v.StartAnimation(prop, &a)
    };
    anim(h!("Offset.X"), dx, 0.0, time)?;
    anim(h!("Scale.X"), 0.965, 1.0, time)?;
    anim(h!("Scale.Y"), 0.965, 1.0, time)?;
    anim(h!("Opacity"), 0.35, 1.0, time.mul_f32(0.76))
}

/// Round light, fading towards its rim.
fn light(c: &Compositor, col: Color) -> Result<CompositionRadialGradientBrush> {
    let b = c.CreateRadialGradientBrush()?;
    for (at, k) in [(0.0, 1.0), (0.35, 0.62), (0.7, 0.18), (1.0, 0.0)] {
        b.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(at, ui_color(col.alpha(col.a * k)))?)?;
    }
    Ok(b)
}

/// Something in the air above everything else, with its shadow. `w` and `h` as they are on the screen.
fn afloat(gfx: &Rc<Gfx>, w: f32, h: f32, k: f32, draw: impl Fn(&mut Painter)) -> Result<ContainerVisual> {
    let c = &gfx.compositor;
    let l = gfx.layer()?;
    l.paint(w / k, h / k, k, draw)?;
    let shadow = c.CreateDropShadow()?;
    shadow.SetMask(l.brush())?;
    shadow.SetBlurRadius(26.0 * k)?;
    shadow.SetOffset(Vector3 { X: 0.0, Y: 8.0 * k, Z: 0.0 })?;
    shadow.SetOpacity(0.45)?;
    l.visual.SetShadow(&shadow)?;
    let v = c.CreateContainerVisual()?;
    v.Children()?.InsertAtTop(&l.visual)?;
    Ok(v)
}

/// What hangs on the pointer while it is dragged. It leans back from the way it goes.
pub struct Held {
    /// Its origin is the pointer.
    pub root: ContainerVisual,
    body: ContainerVisual,
}
impl Held {
    /// `grip` is the place in the picture the pointer has it by.
    pub fn new(gfx: &Rc<Gfx>, b: &Bitmap, (w, h): (f32, f32), grip: (f32, f32), k: f32, spring: Option<Spring>) -> Result<Held> {
        let body = afloat(gfx, w, h, k, |p| p.image(b, p.area(), 0.0, 1.0))?;
        body.SetCenterPoint(Vector3 { X: grip.0, Y: grip.1, Z: 0.0 })?;
        body.SetOffset(Vector3 { X: -grip.0, Y: -grip.1, Z: 0.0 })?;
        // The place below it can still be made out.
        body.SetOpacity(0.92)?;
        if spring.is_some() {
            scale(&body, Some(1.18), 1.0, spring, Duration::ZERO)?;
        }
        let root = gfx.compositor.CreateContainerVisual()?;
        root.Children()?.InsertAtTop(&body)?;
        Ok(Held { root, body })
    }
    pub fn at(&self, x: f32, y: f32) -> Result<()> {
        self.root.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })
    }
    pub fn lean(&self, degrees: f32, spring: Option<Spring>) -> Result<()> {
        go(&self.body, h!("RotationAngleInDegrees"), None, degrees, spring, Duration::ZERO)
    }
    /// It goes into what it was dropped on.
    pub fn leave(&self, spring: Option<Spring>, time: Duration) -> Result<()> {
        scale(&self.body, None, 0.35, spring, Duration::ZERO)?;
        fade(&self.body, None, 0.0, time, Duration::ZERO)
    }
}

/// A picture that flies from one place to another and shrinks on the way. `from` and `to` have the
/// same shape. A `fresh` one pops up where it starts. It is gone when `time` is over.
#[allow(clippy::too_many_arguments)]
pub fn fly(gfx: &Rc<Gfx>, b: &Bitmap, k: f32, from: Rect, to: Rect, radius: f32, fresh: bool, time: Duration) -> Result<ContainerVisual> {
    let c = &gfx.compositor;
    // It lands with the corners of the place it lands on.
    let q = radius * from.w / to.w.max(1.0);
    let v = afloat(gfx, from.w, from.h, k, |p| {
        let a = p.area();
        p.image(b, a, q / k, 1.0);
        p.stroke(a, q / k, 1.0, Color::WHITE.alpha(0.28));
    })?;
    // The way starts slowly and ends fast on one axis, the other way round on the other: a curve.
    let ease = |a: (f32, f32), b: (f32, f32)| c.CreateCubicBezierEasingFunction(Vector2 { X: a.0, Y: a.1 }, Vector2 { X: b.0, Y: b.1 });
    let (pop, side, down) = (ease((0.2, 0.9), (0.3, 1.0))?, ease((0.5, 0.0), (0.3, 1.0))?, ease((0.6, -0.12), (0.45, 1.0))?);
    let small = to.w / from.w.max(1.0);
    let keys = |name: &HSTRING, start: f32, there: f32, end: f32, on: &CubicBezierEasingFunction| -> Result<()> {
        let a = c.CreateScalarKeyFrameAnimation()?;
        if fresh {
            a.InsertKeyFrame(0.0, start)?;
            a.InsertKeyFrameWithEasingFunction(0.24, there, &pop)?;
        } else {
            a.InsertKeyFrame(0.0, there)?;
        }
        a.InsertKeyFrameWithEasingFunction(1.0, end, on)?;
        a.SetDuration(span(time))?;
        v.StartAnimation(name, &a)
    };
    let (x, y) = (from.cx() - from.w * 0.35, from.cy() - from.h * 0.35);
    keys(h!("Offset.X"), x, from.x, to.x, &side)?;
    keys(h!("Offset.Y"), y, from.y, to.y, &down)?;
    keys(h!("Scale.X"), 0.7, 1.0, small, &side)?;
    keys(h!("Scale.Y"), 0.7, 1.0, small, &side)?;
    if fresh {
        let a = c.CreateScalarKeyFrameAnimation()?;
        [(0.0, 0.0), (0.12, 1.0), (1.0, 1.0)].iter().try_for_each(|(t, o)| a.InsertKeyFrame(*t, *o))?;
        a.SetDuration(span(time))?;
        v.StartAnimation(h!("Opacity"), &a)?;
    }
    Ok(v)
}

/// Light that spreads from the point of a click inside a rounded place. Stays for `time`.
pub fn bloom(gfx: &Gfx, r: Rect, radius: f32, at: (f32, f32), col: Color, time: Duration) -> Result<ContainerVisual> {
    let c = &gfx.compositor;
    let spot = c.CreateContainerVisual()?;
    spot.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0.0 })?;
    spot.SetSize(Vector2 { X: r.w, Y: r.h })?;
    let geo = c.CreateRoundedRectangleGeometry()?;
    geo.SetSize(Vector2 { X: r.w, Y: r.h })?;
    let q = radius.min(r.w / 2.0).min(r.h / 2.0);
    geo.SetCornerRadius(Vector2 { X: q, Y: q })?;
    spot.SetClip(&c.CreateGeometricClipWithGeometry(&geo)?)?;
    let (x, y) = (at.0 - r.x, at.1 - r.y);
    // As far as the furthest corner.
    let reach = x.max(r.w - x).hypot(y.max(r.h - y)) * 1.35;
    let v = c.CreateSpriteVisual()?;
    v.SetSize(Vector2 { X: reach * 2.0, Y: reach * 2.0 })?;
    v.SetOffset(Vector3 { X: x - reach, Y: y - reach, Z: 0.0 })?;
    v.SetCenterPoint(Vector3 { X: reach, Y: reach, Z: 0.0 })?;
    v.SetBrush(&light(c, col)?)?;
    spot.Children()?.InsertAtTop(&v)?;
    crate::glass::zoom(&v, Some(0.12), 1.0, time)?;
    shine(&v, &[(0.0, 0.7), (0.15, 1.0), (0.4, 0.75), (1.0, 0.0)], time)?;
    Ok(spot)
}
/// Brightness over time.
fn shine(v: &SpriteVisual, keys: &[(f32, f32)], time: Duration) -> Result<()> {
    let a = v.Compositor()?.CreateScalarKeyFrameAnimation()?;
    keys.iter().try_for_each(|(t, k)| a.InsertKeyFrame(*t, *k))?;
    a.SetDuration(span(time))?;
    v.StartAnimation(h!("Opacity"), &a)
}

/// A glow on the edge of the screen where the pointer touches it.
pub struct Touch {
    pub visual: SpriteVisual,
    size: (f32, f32),
}
impl Touch {
    pub fn new(gfx: &Gfx, size: (f32, f32), col: Color) -> Result<Touch> {
        let c = &gfx.compositor;
        let visual = c.CreateSpriteVisual()?;
        visual.SetSize(Vector2 { X: size.0, Y: size.1 })?;
        visual.SetCenterPoint(Vector3 { X: size.0 / 2.0, Y: size.1 / 2.0, Z: 0.0 })?;
        visual.SetBrush(&light(c, col)?)?;
        visual.SetOpacity(0.0)?;
        Ok(Touch { visual, size })
    }
    /// Light up around a point and go out again.
    pub fn at(&self, x: f32, y: f32, time: Duration) -> Result<()> {
        if time.is_zero() {
            return Ok(());
        }
        self.visual.SetOffset(Vector3 { X: x - self.size.0 / 2.0, Y: y - self.size.1 / 2.0, Z: 0.0 })?;
        shine(&self.visual, &[(0.0, 0.0), (0.16, 1.0), (1.0, 0.0)], time)?;
        crate::glass::zoom(&self.visual, Some(0.35), 1.0, time)
    }
}
