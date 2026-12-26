//! A piece of glass: backdrop, tint, subtle specular sheen, rim, shadow and content that all
//! follow one shape inside the Windows GPU compositor.
//!
//! Zero main-thread capture, zero polling, zero drift: everything moves smoothly at native
//! monitor refresh rate (60/120/240 Hz) on a single `CompositionPropertySet`.
use crate::effect::Effect;
use crate::gfx::Gfx;
use smooth_motion::{Animated, Spring};
use smooth_shapes::color::{Color, Palette};
use smooth_shapes::{rect, Rect};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Foundation::{IReference, PropertyValue, TimeSpan};
use windows::Graphics::Effects::IGraphicsEffectSource;
use windows::UI::Composition::*;
use windows_numerics::{Vector2, Vector3};

pub fn ui_color(c: Color) -> windows::UI::Color {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    windows::UI::Color { A: q(c.a), R: q(c.r), G: q(c.g), B: q(c.b) }
}
pub fn single(v: f32) -> Result<IReference<f32>> {
    PropertyValue::CreateSingle(v)?.cast()
}
pub fn span(d: Duration) -> TimeSpan {
    TimeSpan { Duration: (d.as_nanos() / 100) as i64 }
}

/// How the glass is made; shared by all pieces on one screen.
#[derive(Clone)]
pub enum Backdrop {
    /// What is behind the window, blurred live by the Windows GPU compositor.
    Live,
    /// Real GPU-only 2D SDF lens refraction + dispersion via DXGI Desktop Duplication & D3D11 HLSL.
    Liquid(CompositionBrush),
    /// The wallpaper, blurred once. Placed at the origin of the overlay.
    Wallpaper(CompositionBrush),
    Solid,
}

pub struct GlassStyle {
    pub backdrop: Backdrop,
    pub shadow: CompositionNineGridBrush,
    pub shadow_reach: f32,
}

impl GlassStyle {
    pub fn new(gfx: &Rc<Gfx>, backdrop: Backdrop, scale: f32, strength: f32) -> Result<GlassStyle> {
        let (reach, corner) = ((30.0 * scale).round(), (22.0 * scale).round());
        let inset = reach + corner;
        let n = (inset * 2.0) as u32 + 2;
        let px = shadow_pixels(n, reach, corner, strength);
        let layer = gfx.layer()?;
        layer.paint(n as f32, n as f32, 1.0, |p| p.raw(n, n, &px))?;
        layer.stretch()?;
        let nine = gfx.compositor.CreateNineGridBrush()?;
        nine.SetInsets(inset)?;
        nine.SetSource(layer.brush())?;
        Ok(GlassStyle { backdrop, shadow: nine, shadow_reach: reach })
    }
}

fn shadow_pixels(n: u32, reach: f32, corner: f32, strength: f32) -> Vec<u8> {
    let half = n as f32 / 2.0;
    let edge = half - reach;
    let mut out = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (px, py) = ((x as f32 + 0.5 - half).abs(), (y as f32 + 0.5 - half).abs());
            let (qx, qy) = (px - edge + corner, py - edge + corner);
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - corner;
            // Clean soft ambient shadow plus tight grounding contact shadow.
            let soft = (1.0 - (d / reach + 0.14).clamp(0.0, 1.0)).powi(3) * 0.54;
            let tight = (1.0 - (d / (reach * 0.22)).clamp(0.0, 1.0)).powi(2) * 0.24;
            let a = ((soft + tight) * strength).clamp(0.0, 1.0);
            out.extend_from_slice(&[0, 0, 0, (a * 255.0).round() as u8]);
        }
    }
    out
}

/// Where a piece of glass is, in physical pixels of its overlay. `ax`/`ay` say which point of it
/// stays put while it grows: `(0.5, 1.0)` is the middle of the bottom edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub rect: Rect,
    pub radius: f32,
}

pub struct Glass {
    gfx: Rc<Gfx>,
    pub root: ContainerVisual,
    props: CompositionPropertySet,
    backdrop: SpriteVisual,
    tint: SpriteVisual,
    /// Understated ambient tint (e.g., Spotify album art colour on the pill).
    ambient: SpriteVisual,
    /// Quiet diagonal optical sheen across the glass surface.
    sheen: SpriteVisual,
    /// Subtle cursor-following radial highlight (low-glow, premium sapphire feel).
    shine: SpriteVisual,
    shadow: SpriteVisual,
    rim: ShapeVisual,
    /// Clipped to the shape; its origin is the overlay's origin.
    pub content: ContainerVisual,
    /// Not clipped; its origin is the overlay's origin too.
    pub above: ContainerVisual,
    anchor: Cell<(f32, f32)>,
    values: RefCell<[Animated; 5]>,
    visible: Cell<bool>,
    pressed: Cell<bool>,
    lifted: Cell<f32>,
    shining: Cell<bool>,
    ambient_color: Cell<Option<Color>>,
    fade_until: Cell<Option<Instant>>,
    /// Blurs what other glass of the same window shows underneath.
    frost: RefCell<Option<SpriteVisual>>,
}

const NAMES: [&HSTRING; 5] = [h!("px"), h!("py"), h!("w"), h!("h"), h!("r")];

impl Glass {
    pub fn new(gfx: &Rc<Gfx>, overlay: (f32, f32)) -> Result<Glass> {
        let c = &gfx.compositor;
        let props = c.CreatePropertySet()?;
        for n in NAMES.iter().chain(&[h!("ax"), h!("ay")]) {
            props.InsertScalar(n, 0.0)?;
        }
        let expr = |e: &HSTRING| -> Result<ExpressionAnimation> {
            let x = c.CreateExpressionAnimationWithExpression(e)?;
            x.SetReferenceParameter(h!("g"), &props)?;
            Ok(x)
        };
        const POS: &str = "Vector2(g.px - g.w * g.ax, g.py - g.h * g.ay)";
        let pos2 = expr(&HSTRING::from(POS))?;
        let pos3 = expr(&HSTRING::from("Vector3(g.px - g.w * g.ax, g.py - g.h * g.ay, 0)"))?;
        let size = expr(h!("Vector2(g.w, g.h)"))?;
        let radius = expr(h!("Vector2(Min(g.r, g.h / 2), Min(g.r, g.h / 2))"))?;

        let geo = c.CreateRoundedRectangleGeometry()?;
        geo.StartAnimation(h!("Offset"), &pos2)?;
        geo.StartAnimation(h!("Size"), &size)?;
        geo.StartAnimation(h!("CornerRadius"), &radius)?;

        let root = c.CreateContainerVisual()?;
        let shadow = c.CreateSpriteVisual()?;
        let body = c.CreateContainerVisual()?;
        body.SetSize(Vector2 { X: overlay.0, Y: overlay.1 })?;
        body.SetClip(&c.CreateGeometricClipWithGeometry(&geo)?)?;
        let (backdrop, tint, ambient, sheen, shine) = (
            c.CreateSpriteVisual()?,
            c.CreateSpriteVisual()?,
            c.CreateSpriteVisual()?,
            c.CreateSpriteVisual()?,
            c.CreateSpriteVisual()?,
        );
        for v in [&backdrop, &tint, &ambient, &sheen] {
            v.StartAnimation(h!("Offset"), &pos3)?;
            v.StartAnimation(h!("Size"), &size)?;
            body.Children()?.InsertAtTop(v)?;
        }
        ambient.SetOpacity(0.0)?;
        let shine_d = 220.0f32;
        shine.SetSize(Vector2 { X: shine_d, Y: shine_d })?;
        shine.SetCenterPoint(Vector3 { X: shine_d / 2.0, Y: shine_d / 2.0, Z: 0.0 })?;
        shine.SetOpacity(0.0)?;
        body.Children()?.InsertAtTop(&shine)?;
        let content = c.CreateContainerVisual()?;
        body.Children()?.InsertAtTop(&content)?;
        let above = c.CreateContainerVisual()?;

        let rim = c.CreateShapeVisual()?;
        rim.SetSize(Vector2 { X: overlay.0, Y: overlay.1 })?;
        // Single crisp outer glass edge hairline.
        let line = c.CreateRoundedRectangleGeometry()?;
        line.StartAnimation(h!("Offset"), &expr(h!("Vector2(g.px - g.w * g.ax + 0.5, g.py - g.h * g.ay + 0.5)"))?)?;
        line.StartAnimation(h!("Size"), &expr(h!("Vector2(Max(g.w - 1, 0), Max(g.h - 1, 0))"))?)?;
        line.StartAnimation(h!("CornerRadius"), &expr(h!("Vector2(Max(Min(g.r, g.h / 2) - 0.5, 0), Max(Min(g.r, g.h / 2) - 0.5, 0))"))?)?;
        let shape = c.CreateSpriteShapeWithGeometry(&line)?;
        shape.SetStrokeThickness(1.0)?;
        rim.Shapes()?.Append(&shape)?;
        // Whisper-thin inner bevel catch-light for subtle physical thickness.
        let inner = c.CreateRoundedRectangleGeometry()?;
        inner.StartAnimation(h!("Offset"), &expr(h!("Vector2(g.px - g.w * g.ax + 1.5, g.py - g.h * g.ay + 1.5)"))?)?;
        inner.StartAnimation(h!("Size"), &expr(h!("Vector2(Max(g.w - 3, 0), Max(g.h - 3, 0))"))?)?;
        inner.StartAnimation(h!("CornerRadius"), &expr(h!("Vector2(Max(Min(g.r, g.h / 2) - 1.5, 0), Max(Min(g.r, g.h / 2) - 1.5, 0))"))?)?;
        let inner_shape = c.CreateSpriteShapeWithGeometry(&inner)?;
        inner_shape.SetStrokeThickness(0.75)?;
        rim.Shapes()?.Append(&inner_shape)?;

        let kids = root.Children()?;
        kids.InsertAtTop(&shadow)?;
        kids.InsertAtTop(&body)?;
        kids.InsertAtTop(&rim)?;
        kids.InsertAtTop(&above)?;
        root.SetIsVisible(false)?;
        Ok(Glass {
            gfx: gfx.clone(),
            root,
            props,
            backdrop,
            tint,
            ambient,
            sheen,
            shine,
            shadow,
            rim,
            content,
            above,
            anchor: Cell::new((0.0, 0.0)),
            values: RefCell::new([Animated::new(0.0); 5]),
            visible: Cell::new(false),
            pressed: Cell::new(false),
            lifted: Cell::new(0.0),
            shining: Cell::new(false),
            ambient_color: Cell::new(None),
            fade_until: Cell::new(None),
            frost: RefCell::new(None),
        })
    }

    /// For glass that lies on other glass. The live backdrop only knows what is behind the window, so
    /// without this the text underneath would shine through. Call it before `style`.
    pub fn over(&self) -> Result<()> {
        let v = self.gfx.compositor.CreateSpriteVisual()?;
        v.StartAnimation(h!("Offset"), &self.expr(h!("Vector3(g.px - g.w * g.ax, g.py - g.h * g.ay, 0)"))?)?;
        v.StartAnimation(h!("Size"), &self.expr(h!("Vector2(g.w, g.h)"))?)?;
        self.backdrop.Parent()?.Children()?.InsertAbove(&v, &self.backdrop)?;
        self.frost.replace(Some(v));
        Ok(())
    }
    fn expr(&self, e: &HSTRING) -> Result<ExpressionAnimation> {
        let x = self.gfx.compositor.CreateExpressionAnimationWithExpression(e)?;
        x.SetReferenceParameter(h!("g"), &self.props)?;
        Ok(x)
    }

    pub fn style(&self, s: &GlassStyle, p: &Palette) -> Result<()> {
        let c = &self.gfx.compositor;
        match &s.backdrop {
            Backdrop::Live => {
                if let Ok(behind) = c.CreateHostBackdropBrush() {
                    // Native GPU compositor blur + vivid optical vibrancy: zero lag, zero tearing, silky 120Hz+.
                    let sat = if p.dark { 1.62 } else { 1.68 };
                    let src = CompositionEffectSourceParameter::Create(h!("behind"))?;
                    let fx = Effect::saturation(src.cast::<IGraphicsEffectSource>()?, sat);
                    let brush = c.CreateEffectFactory(&fx)?.CreateBrush()?;
                    brush.SetSourceParameter(h!("behind"), &behind)?;
                    self.backdrop.SetBrush(&brush)?;
                } else {
                    self.backdrop.SetBrush(&c.CreateColorBrushWithColor(ui_color(p.solid))?)?;
                }
            }
            Backdrop::Wallpaper(b) | Backdrop::Liquid(b) => self.backdrop.SetBrush(b)?,
            Backdrop::Solid => self.backdrop.SetBrush(&c.CreateColorBrushWithColor(ui_color(p.solid))?)?,
        }
        if let Some(f) = &*self.frost.borrow() {
            // In Liquid mode, side-by-side pop-ups sit beside the Control Center over live desktop,
            // so keep only a gentle frost veil if overlapping (never smothering the GPU SDF refraction!).
            let live = matches!(s.backdrop, Backdrop::Live);
            if live {
                let src = CompositionEffectSourceParameter::Create(h!("below"))?;
                let brush = c.CreateEffectFactory(&Effect::blur(src.cast::<IGraphicsEffectSource>()?, s.shadow_reach * 0.75))?.CreateBrush()?;
                brush.SetSourceParameter(h!("below"), &c.CreateBackdropBrush()?)?;
                f.SetBrush(&brush)?;
            }
            f.SetIsVisible(live)?;
        }
        let expr = |e: &HSTRING| self.expr(e);
        if matches!(s.backdrop, Backdrop::Wallpaper(_) | Backdrop::Liquid(_)) {
            self.backdrop.StopAnimation(h!("Offset"))?;
            self.backdrop.StopAnimation(h!("Size"))?;
            self.backdrop.SetOffset(Vector3::default())?;
            self.backdrop.SetSize(self.rim.Size()?)?;
        } else {
            self.backdrop.StartAnimation(h!("Offset"), &expr(h!("Vector3(g.px - g.w * g.ax, g.py - g.h * g.ay, 0)"))?)?;
            self.backdrop.StartAnimation(h!("Size"), &expr(h!("Vector2(g.w, g.h)"))?)?;
        }
        // Keep Liquid Glass pop-ups crystal-translucent so real GPU 2D SDF corner bending shines through!
        let is_liquid = matches!(s.backdrop, Backdrop::Liquid(_));
        let k_tint = if is_liquid {
            if p.dark { 0.76 } else { 0.72 }
        } else if self.frost.borrow().is_some() {
            if p.dark { 1.10 } else { 1.08 }
        } else {
            1.0
        };
        let tint = c.CreateLinearGradientBrush()?;
        tint.SetStartPoint(Vector2 { X: 0.0, Y: 0.0 })?;
        tint.SetEndPoint(Vector2 { X: 0.0, Y: 1.0 })?;
        tint.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.0, ui_color(p.tint.0.alpha((p.tint.0.a * k_tint).min(0.92))))?)?;
        tint.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(1.0, ui_color(p.tint.1.alpha((p.tint.1.a * k_tint).min(0.94))))?)?;
        self.tint.SetBrush(&tint)?;

        // Soft, classes-apart curved glass sheen (quiet top-left reflection, zero glare).
        let sheen = c.CreateLinearGradientBrush()?;
        sheen.SetStartPoint(Vector2 { X: 0.0, Y: 0.0 })?;
        sheen.SetEndPoint(Vector2 { X: 0.72, Y: 1.0 })?;
        let top_a = if p.dark { 0.095 } else { 0.36 };
        let bot_a = if p.dark { 0.03 } else { 0.12 };
        sheen.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.0, ui_color(Color::WHITE.alpha(top_a)))?)?;
        sheen.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.36, ui_color(Color::WHITE.alpha(0.0)))?)?;
        sheen.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(1.0, ui_color(Color::WHITE.alpha(bot_a)))?)?;
        self.sheen.SetBrush(&sheen)?;

        // Subtle cursor-tracking radial light (silky GPU animation, never loud).
        let shine = c.CreateRadialGradientBrush()?;
        let s_peak = if p.dark { 0.085 } else { 0.28 };
        for (at, k) in [(0.0, 1.0), (0.4, 0.45), (0.78, 0.10), (1.0, 0.0)] {
            shine.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(at, ui_color(Color::WHITE.alpha(s_peak * k)))?)?;
        }
        self.shine.SetBrush(&shine)?;

        // Sculpted dual-lobe glass edge rim (bright top-left catch, clean mid, subtle bottom-right bounce).
        let rim = c.CreateLinearGradientBrush()?;
        rim.SetStartPoint(Vector2 { X: 0.0, Y: 0.0 })?;
        rim.SetEndPoint(Vector2 { X: 1.0, Y: 1.0 })?;
        rim.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.0, ui_color(p.specular()))?)?;
        rim.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.38, ui_color(p.rim.alpha(p.rim.a * if p.dark { 0.42 } else { 0.48 })))?)?;
        rim.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.70, ui_color(p.rim.alpha(p.rim.a * if p.dark { 0.22 } else { 0.30 })))?)?;
        rim.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(1.0, ui_color(p.rim.alpha(p.rim.a * if p.dark { 0.68 } else { 0.80 })))?)?;
        self.rim.Shapes()?.GetAt(0)?.cast::<CompositionSpriteShape>()?.SetStrokeBrush(&rim)?;

        // Delicate inner bevel catch-light.
        let inner = c.CreateLinearGradientBrush()?;
        inner.SetStartPoint(Vector2 { X: 0.0, Y: 0.0 })?;
        inner.SetEndPoint(Vector2 { X: 0.0, Y: 1.0 })?;
        let ir = p.inner_rim();
        inner.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.0, ui_color(ir))?)?;
        inner.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.32, ui_color(ir.alpha(0.0)))?)?;
        inner.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(1.0, ui_color(ir.alpha(ir.a * 0.25)))?)?;
        self.rim.Shapes()?.GetAt(1)?.cast::<CompositionSpriteShape>()?.SetStrokeBrush(&inner)?;

        self.shadow.SetBrush(&s.shadow)?;
        let r = s.shadow_reach;
        self.shadow.StartAnimation(h!("Offset"), &expr(&HSTRING::from(format!("Vector3(g.px - g.w * g.ax - {r}, g.py - g.h * g.ay - {r} + {}, 0)", (r * 0.18).round())))?)?;
        self.shadow.StartAnimation(h!("Size"), &expr(&HSTRING::from(format!("Vector2(g.w + {}, g.h + {})", r * 2.0, r * 2.0)))?)
    }

    pub fn resize_overlay(&self, w: f32, h: f32) -> Result<()> {
        let s = Vector2 { X: w, Y: h };
        self.rim.SetSize(s)?;
        self.content.Parent()?.cast::<Visual>()?.SetSize(s)
    }

    /// Tie content of size `w`×`h` to the resting point.
    pub fn pin(&self, v: &ContainerVisual, w: f32, h: f32) -> Result<()> {
        v.SetSize(Vector2 { X: w, Y: h })?;
        let x = self.gfx.compositor.CreateExpressionAnimationWithExpression(&HSTRING::from(format!("Vector3(g.px - {w} * g.ax, g.py - {h} * g.ay, 0)")))?;
        x.SetReferenceParameter(h!("g"), &self.props)?;
        v.StartAnimation(h!("Offset"), &x)
    }

    fn numbers(&self, s: Shape) -> [f32; 5] {
        let (ax, ay) = self.anchor.get();
        [s.rect.x + s.rect.w * ax, s.rect.y + s.rect.h * ay, s.rect.w, s.rect.h, s.radius]
    }

    /// Change the resting point without moving anything.
    pub fn set_anchor(&self, ax: f32, ay: f32) -> Result<()> {
        if self.anchor.get() == (ax, ay) {
            return Ok(());
        }
        let now = Instant::now();
        let shape = self.shape(now);
        self.anchor.set((ax, ay));
        self.props.InsertScalar(h!("ax"), ax)?;
        self.props.InsertScalar(h!("ay"), ay)?;
        self.move_to(shape, None)
    }

    /// Head for a shape. `None` jumps there.
    pub fn move_to(&self, s: Shape, spring: Option<Spring>) -> Result<()> {
        let now = Instant::now();
        let target = self.numbers(s);
        let mut vals = self.values.borrow_mut();
        for (i, a) in vals.iter_mut().enumerate() {
            if a.target() == target[i] && (spring.is_some() || a.settled(now)) {
                continue;
            }
            drive(&self.gfx.compositor, &self.props, NAMES[i], a, target[i], spring, now)?;
        }
        Ok(())
    }
    pub fn shape(&self, now: Instant) -> Shape {
        let v = self.values.borrow();
        let [px, py, w, h, r] = [0, 1, 2, 3, 4].map(|i| v[i].value(now));
        let (ax, ay) = self.anchor.get();
        Shape { rect: rect(px - w * ax, py - h * ay, w, h), radius: r }
    }
    pub fn target(&self) -> Shape {
        let v = self.values.borrow();
        let [px, py, w, h, r] = [0, 1, 2, 3, 4].map(|i| v[i].target());
        let (ax, ay) = self.anchor.get();
        Shape { rect: rect(px - w * ax, py - h * ay, w, h), radius: r }
    }
    pub fn settled(&self, now: Instant) -> bool {
        self.values.borrow().iter().all(|v| v.settled(now))
    }
    pub fn visible(&self) -> bool {
        self.visible.get()
    }
    pub fn show(&self) -> Result<()> {
        self.visible.set(true);
        self.fade_until.set(None);
        self.root.SetIsVisible(true)?;
        fade(&self.root, None, 1.0, Duration::ZERO, Duration::ZERO)?;
        scale(&self.root, None, 1.0, None, Duration::ZERO)
    }
    pub fn hide(&self) -> Result<()> {
        self.visible.set(false);
        self.fade_until.set(None);
        self.root.SetIsVisible(false)
    }
    /// Give way a little under the finger.
    pub fn press(&self, down: bool, on: Option<Spring>) -> Result<()> {
        if self.pressed.replace(down) == down {
            return Ok(());
        }
        let r = self.target().rect;
        self.root.SetCenterPoint(Vector3 { X: r.cx(), Y: r.cy(), Z: 0.0 })?;
        scale(&self.root, None, if down { 0.962 } else { 1.0 }, on, Duration::ZERO)
    }
    /// Subtle, calm lift on hover — zero jitter, native compositor speed.
    pub fn lift(&self, dy: f32, on: Option<Spring>) -> Result<()> {
        if self.lifted.replace(dy) == dy {
            return Ok(());
        }
        go(&self.root, h!("Offset.Y"), None, dy, on, Duration::ZERO)
    }
    /// Quiet cursor highlight gliding smoothly across the glass surface (overlay pixel coords).
    pub fn shine_at(&self, x: f32, y: f32, on: bool, time: Duration) -> Result<()> {
        if on {
            let sz = self.shine.Size()?;
            self.shine.SetOffset(Vector3 { X: x - sz.X / 2.0, Y: y - sz.Y / 2.0, Z: 0.0 })?;
        }
        if self.shining.replace(on) != on {
            fade(&self.shine, None, if on { 1.0 } else { 0.0 }, time, Duration::ZERO)?;
        }
        Ok(())
    }
    /// Understated ambient color tint (e.g., album art colour on Spotify Now Playing pill).
    pub fn set_ambient(&self, col: Option<Color>, time: Duration) -> Result<()> {
        if self.ambient_color.replace(col) == col {
            return Ok(());
        }
        match col {
            Some(c) => {
                let comp = &self.gfx.compositor;
                let g = comp.CreateLinearGradientBrush()?;
                g.SetStartPoint(Vector2 { X: 0.0, Y: 0.0 })?;
                g.SetEndPoint(Vector2 { X: 1.0, Y: 1.0 })?;
                g.ColorStops()?.Append(&comp.CreateColorGradientStopWithOffsetAndColor(0.0, ui_color(c.alpha(c.a)))?)?;
                g.ColorStops()?.Append(&comp.CreateColorGradientStopWithOffsetAndColor(0.6, ui_color(c.alpha(c.a * 0.35)))?)?;
                g.ColorStops()?.Append(&comp.CreateColorGradientStopWithOffsetAndColor(1.0, ui_color(c.alpha(0.0)))?)?;
                self.ambient.SetBrush(&g)?;
                fade(&self.ambient, None, 1.0, time, Duration::ZERO)
            }
            None => fade(&self.ambient, None, 0.0, time, Duration::ZERO),
        }
    }
    pub(crate) fn rest(&self, v: &Visual) -> Result<()> {
        let x = self.gfx.compositor.CreateExpressionAnimationWithExpression(h!("Vector3(g.px, g.py, 0)"))?;
        x.SetReferenceParameter(h!("g"), &self.props)?;
        v.StartAnimation(h!("CenterPoint"), &x)
    }
    pub fn anchor(&self) -> (f32, f32) {
        self.anchor.get()
    }
    /// Silky bouncy zoom-out pop-in anchored right on the edge nearest its source control.
    pub fn pop_in(&self, from: (f32, f32), time: Duration) -> Result<()> {
        self.show()?;
        if time.is_zero() {
            return Ok(());
        }
        self.root.SetCenterPoint(Vector3 { X: from.0, Y: from.1, Z: 0.0 })?;
        fade(&self.root, Some(0.0), 1.0, time.min(Duration::from_millis(180)), Duration::ZERO)?;
        // Tactile iOS Liquid Glass bounce: noticeable overshoot without jitter.
        let spring = Spring::new(15.5, 0.56);
        scale(&self.root, Some(0.72), 1.0, Some(spring), Duration::ZERO)?;
        go(&self.root, h!("Offset.X"), Some(if from.0 > 1.0 { -10.0 } else { 10.0 }), 0.0, Some(spring), Duration::ZERO)
    }
    /// Smooth zoom-in collapse back toward the clicked control.
    pub fn pop_out(&self, time: Duration) -> Result<()> {
        if time.is_zero() || !self.visible() {
            return self.hide();
        }
        let d = time.max(Duration::from_millis(180));
        self.visible.set(false);
        self.fade_until.set(Some(Instant::now() + d));
        fade(&self.root, None, 0.0, d, Duration::ZERO)?;
        zoom(&self.root, None, 0.80, d)
    }
    pub fn leaving(&self) -> bool {
        self.fade_until.get().is_some()
    }
    pub fn tick(&self, now: Instant) -> Result<Option<Instant>> {
        match self.fade_until.get() {
            Some(t) if now >= t => self.hide().map(|_| None),
            other => Ok(other),
        }
    }
}

/// Run one number on a spring in the compositor, starting from where it is and how fast it moves.
pub fn drive(c: &Compositor, props: &CompositionPropertySet, name: &HSTRING, a: &mut Animated, target: f32, spring: Option<Spring>, now: Instant) -> Result<()> {
    let from = a.value(now);
    let v = a.go(now, target, spring);
    match spring {
        Some(s) if !a.settled(now) => {
            let x = c.CreateSpringScalarAnimation()?;
            x.SetDampingRatio(s.zeta)?;
            x.SetPeriod(span(s.period()))?;
            x.SetInitialValue(&single(from)?)?;
            x.SetInitialVelocity(v)?;
            x.SetFinalValue(&single(target)?)?;
            props.StartAnimation(name, &x)
        }
        _ => {
            props.InsertScalar(name, target)?;
            put(props, name, target)
        }
    }
}

pub fn fade(v: &impl Interface, from: Option<f32>, to: f32, time: Duration, delay: Duration) -> Result<()> {
    let v: Visual = v.cast()?;
    if time.is_zero() {
        v.SetOpacity(to)?;
        return put(&v, h!("Opacity"), to);
    }
    let c = v.Compositor()?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    if let Some(f) = from {
        a.InsertKeyFrame(0.0, f)?;
    }
    a.InsertKeyFrameWithEasingFunction(1.0, to, &ease(&c)?)?;
    a.SetDuration(span(time))?;
    if !delay.is_zero() {
        a.SetDelayTime(span(delay))?;
        a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    v.StartAnimation(h!("Opacity"), &a)
}

const SIDES: [&HSTRING; 2] = [h!("Scale.X"), h!("Scale.Y")];

pub fn zoom(v: &impl Interface, from: Option<f32>, to: f32, time: Duration) -> Result<()> {
    let v: Visual = v.cast()?;
    let c = v.Compositor()?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    if let Some(f) = from {
        a.InsertKeyFrame(0.0, f)?;
    }
    a.InsertKeyFrameWithEasingFunction(1.0, to, &ease(&c)?)?;
    a.SetDuration(span(time.max(Duration::from_millis(1))))?;
    SIDES.iter().try_for_each(|n| v.StartAnimation(n, &a))
}

pub fn put(o: &impl Interface, name: &HSTRING, v: f32) -> Result<()> {
    let o: CompositionObject = o.cast()?;
    let a = o.Compositor()?.CreateScalarKeyFrameAnimation()?;
    a.InsertKeyFrame(0.0, v)?;
    a.InsertKeyFrame(1.0, v)?;
    a.SetDuration(span(Duration::from_millis(1)))?;
    o.StartAnimation(name, &a)
}

pub fn go(o: &impl Interface, name: &HSTRING, from: Option<f32>, to: f32, on: Option<Spring>, after: Duration) -> Result<()> {
    let o: CompositionObject = o.cast()?;
    let c = o.Compositor()?;
    let Some(s) = on.filter(|_| from != Some(to)) else {
        return put(&o, name, to);
    };
    let a = c.CreateSpringScalarAnimation()?;
    a.SetDampingRatio(s.zeta)?;
    a.SetPeriod(span(s.period()))?;
    a.SetFinalValue(&single(to)?)?;
    if let Some(f) = from {
        a.SetInitialValue(&single(f)?)?;
    }
    if !after.is_zero() {
        a.SetDelayTime(span(after))?;
        a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    o.StartAnimation(name, &a)
}
pub fn scale(v: &impl Interface, from: Option<f32>, to: f32, on: Option<Spring>, after: Duration) -> Result<()> {
    SIDES.iter().try_for_each(|n| go(v, n, from, to, on, after))
}

/// Quick start, smooth soft landing.
pub fn ease(c: &Compositor) -> Result<CubicBezierEasingFunction> {
    c.CreateCubicBezierEasingFunction(Vector2 { X: 0.16, Y: 1.0 }, Vector2 { X: 0.3, Y: 1.0 })
}
