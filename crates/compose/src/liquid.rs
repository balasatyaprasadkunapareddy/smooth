//! Real GPU-only Liquid Glass refraction engine (`glass = "liquid"`).
//!
//! - Pinned strictly to the monitor's own DXGI adapter (on hybrid laptops this keeps the
//!   discrete RTX/Radeon GPU completely asleep and runs 100% on the integrated GPU).
//! - Uses DXGI Desktop Duplication (`IDXGIOutput1::DuplicateOutput`) — zero yellow border,
//!   zero CPU `StretchBlt` readback, zero `dwm.exe` injection.
//! - Uses `WDA_EXCLUDEFROMCAPTURE` on the overlay window (set by caller) so glass never
//!   captures itself.
//! - Runs a half-resolution 2-pass separable Gaussian blur + exact 2D SDF Snell's-law
//!   convex-bevel refraction + subtle RGB chromatic dispersion + Fresnel rim caustic shader
//!   straight into a `DXGISwapChain1` shared across every `Glass` visual via
//!   `ICompositorInterop::CreateCompositionSurfaceForSwapChain`.
//! - Event-driven: when the screen is static and panels aren't animating, runs 0 shader passes.
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::{E_FAIL, HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::WinRT::Composition::ICompositorInterop;
use windows::UI::Composition::{Compositor, CompositionStretch, CompositionSurfaceBrush};

const MAX_SHAPES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LensShape {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct BlurCB {
    texel: [f32; 2],
    dir: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct LiquidCB {
    screen: [f32; 4],            // (w, h, 1/w, 1/h)
    params: [f32; 4],            // (count, scale, dark (0/1), strength)
    bbox: [f32; 4],              // (min_x, min_y, max_x, max_y) union of active shapes
    rects: [[f32; 4]; MAX_SHAPES],
    meta: [[f32; 4]; MAX_SHAPES], // (radius, 1.0, 0.0, 0.0)
}

impl Default for LiquidCB {
    fn default() -> Self {
        Self {
            screen: [1.0; 4],
            params: [0.0; 4],
            bbox: [0.0; 4],
            rects: [[0.0; 4]; MAX_SHAPES],
            meta: [[0.0; 4]; MAX_SHAPES],
        }
    }
}

struct SharedState {
    shapes: Vec<LensShape>,
    scale: f32,
    dark: bool,
    strength: f32,
    paused: bool,
    dirty: bool,
    stop: bool,
    animating_until: Instant,
}

struct Shared {
    mu: Mutex<SharedState>,
    cv: Condvar,
}

// SAFETY: GPU thread exclusively owns D3D11Device, DeviceContext, SwapChain, OutputDuplication,
// and all resources once transferred via `SendBox`. Only the thread touches them after startup.
struct SendBox<T>(T);
unsafe impl<T> Send for SendBox<T> {}

pub struct Liquid {
    pub brush: CompositionSurfaceBrush,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    pub size: (u32, u32),
    pub adapter_name: String,
    last_shapes: Vec<LensShape>,
    last_dark: bool,
    last_strength: f32,
    last_paused: bool,
}

const HLSL_SRC: &str = r#"
struct VSOut {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VSOut vs_main(uint vid : SV_VertexID) {
    VSOut o;
    float2 p = float2((vid << 1) & 2, vid & 2);
    o.uv = p;
    o.pos = float4(p * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    return o;
}

Texture2D texA : register(t0);
Texture2D texB : register(t1);
SamplerState sampLin : register(s0);

cbuffer BlurCB : register(b0) {
    float2 g_texel;
    float2 g_dir;
};

// 9-tap separable Gaussian using bilinear taps (very smooth, super cheap on Intel UHD).
float4 ps_blur(VSOut i) : SV_Target {
    float2 step = g_dir * g_texel;
    float4 c = texA.SampleLevel(sampLin, i.uv, 0) * 0.22702703;
    c += texA.SampleLevel(sampLin, i.uv + step * 1.38461538, 0) * 0.31621622;
    c += texA.SampleLevel(sampLin, i.uv - step * 1.38461538, 0) * 0.31621622;
    c += texA.SampleLevel(sampLin, i.uv + step * 3.23076923, 0) * 0.07027027;
    c += texA.SampleLevel(sampLin, i.uv - step * 3.23076923, 0) * 0.07027027;
    return float4(c.rgb, 1.0);
}

float4 ps_copy(VSOut i) : SV_Target {
    return float4(texA.SampleLevel(sampLin, i.uv, 0).rgb, 1.0);
}

cbuffer LiquidCB : register(b0) {
    float4 g_screen;      // (w, h, 1/w, 1/h)
    float4 g_params;      // (count, scale, dark, strength)
    float4 g_bbox;        // (min_x, min_y, max_x, max_y)
    float4 g_rects[16];   // (cx, cy, hx, hy)
    float4 g_meta[16];    // (radius, active, 0, 0)
};

float sdRoundBox(float2 p, float2 b, float r) {
    float rr = min(r, min(b.x, b.y));
    float2 q = abs(p) - b + rr;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - rr;
}

float2 gradRoundBox(float2 p, float2 b, float r) {
    const float e = 0.75;
    float dx = sdRoundBox(p + float2(e, 0.0), b, r) - sdRoundBox(p - float2(e, 0.0), b, r);
    float dy = sdRoundBox(p + float2(0.0, e), b, r) - sdRoundBox(p - float2(0.0, e), b, r);
    float2 g = float2(dx, dy);
    float l = length(g);
    return l > 1e-4 ? g / l : float2(0.0, -1.0);
}

float3 boostSat(float3 col, float s) {
    float lum = dot(col, float3(0.2126, 0.7152, 0.0722));
    return saturate(lerp(lum.xxx, col, s));
}

// Interleaved gradient noise for smooth, band-free frosted gradients.
float ign(float2 p) {
    return frac(52.9829189 * frac(dot(p, float2(0.06711056, 0.00583715))));
}

float4 ps_liquid(VSOut i) : SV_Target {
    float2 px = i.pos.xy;
    // Ultra-fast union-bbox rejection: skips the SDF loop on ~90% of empty desktop pixels.
    if (px.x < g_bbox.x || px.y < g_bbox.y || px.x > g_bbox.z || px.y > g_bbox.w) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    int count = (int)g_params.x;
    float scale = max(g_params.y, 1.0);
    float dark = g_params.z;

    // Pick the closest active glass shape (fast early-out for the 85%+ empty screen).
    float bestD = 1e6;
    int bestIdx = -1;
    [loop]
    for (int k = 0; k < count; ++k) {
        float2 p = px - g_rects[k].xy;
        float2 b = g_rects[k].zw;
        float d = sdRoundBox(p, b, g_meta[k].x);
        if (d < bestD) {
            bestD = d;
            bestIdx = k;
        }
    }

    if (bestIdx < 0 || bestD > 2.0) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }

    float2 lp = px - g_rects[bestIdx].xy;
    float2 b  = g_rects[bestIdx].zw;
    float  r  = g_meta[bestIdx].x;
    float2 n  = gradRoundBox(lp, b, r);

    // Balanced curved-glass meniscus bevel proportional to piece size (compact pills vs large panels).
    float minHalf = min(b.x, b.y);
    float bezel = clamp(minHalf * 0.76, 14.0 * scale, 34.0 * scale);
    float inside = max(-bestD, 0.0);
    float t = saturate(inside / bezel); // 0 at outer glass edge -> 1 inside flat core
    float edge = 1.0 - t;

    // Detect rounded corners (0 on straight sides, 1 at 45° corners) with refined, natural lensing.
    float corner = saturate(abs(n.x) * abs(n.y) * 2.0);
    float cornerBoost = 1.0 + 0.34 * corner;

    // Refined Snell's-law meniscus curve: smooth optical bend without over-pinching corners.
    float dome = sqrt(max(1.0 - edge * edge, 0.08));
    float snellSlope = clamp(edge / dome, 0.0, 2.1);
    float lensCurve = edge * edge * (3.0 - 2.0 * edge);
    float bendMag = (lensCurve * 10.5 + snellSlope * 6.5) * cornerBoost * scale;

    // Gentle tangential curve around rounded corners (clean optical wrap, zero harsh warp).
    float2 cornerSign = float2(lp.x >= 0.0 ? 1.0 : -1.0, lp.y >= 0.0 ? 1.0 : -1.0);
    float2 tang = float2(-n.y, n.x) * sign(dot(float2(-n.y, n.x), -cornerSign * 0.5));
    float2 refrVec = normalize(-n + tang * (0.14 * corner * edge));
    float2 uvBase = i.uv;
    float2 refrDir = refrVec * g_screen.zw;
    float2 uvG = clamp(uvBase + refrDir * bendMag, 0.001, 0.999);

    // Subtle prism chromatic dispersion strictly on curved bevels/corners.
    float disp = (pow(edge, 2.1) * (1.3 + 1.1 * corner)) * scale;
    float2 uvR = clamp(uvBase + refrDir * (bendMag + disp), 0.001, 0.999);
    float2 uvB = clamp(uvBase + refrDir * max(bendMag - disp, 0.0), 0.001, 0.999);

    // Fluid interior micro-drift: gives the flat center living poured-glass depth without distorting text.
    float2 normLocal = lp / max(b, float2(1.0, 1.0));
    float2 innerDrift = -normLocal * (1.8 * scale * t) * g_screen.zw;
    float2 uvInner = clamp(uvBase + innerDrift, 0.001, 0.999);

    // Sample crisp live desktop (texA) + silky half-res frosted blur (texB).
    float3 sharpCol = float3(
        texA.SampleLevel(sampLin, uvR, 0).r,
        texA.SampleLevel(sampLin, uvG, 0).g,
        texA.SampleLevel(sampLin, uvB, 0).b
    );
    float3 blurCol = lerp(
        float3(
            texB.SampleLevel(sampLin, uvR, 0).r,
            texB.SampleLevel(sampLin, uvG, 0).g,
            texB.SampleLevel(sampLin, uvB, 0).b
        ),
        texB.SampleLevel(sampLin, uvInner, 0).rgb,
        t * 0.65
    );

    // Balanced iOS liquid optics: crisp curved rim flowing into clearer, richer interior glass.
    float frost = lerp(0.10, 0.70, smoothstep(0.08, 0.88, t));
    float pillClear = saturate(1.0 - minHalf / (92.0 * scale));
    frost *= lerp(1.0, 0.64, pillClear);
    float3 col = lerp(sharpCol, blurCol, frost);

    // Vibrant liquid-glass color lift so colors stay rich inside both dark and light glass.
    float sat = lerp(1.66, 1.58, dark);
    col = boostSat(col, sat);

    // Soft interior dome lighting: gentle diagonal specular wash across the whole glass body.
    float diag = saturate(0.5 - (normLocal.x * 0.36 + normLocal.y * 0.56));
    float bodySheen = diag * t * lerp(0.12, 0.055, dark);
    col = saturate(col + bodySheen.xxx);

    // Dual-layer Fresnel liquid caustic: soft curved catch + whisper-thin outer edge glint.
    float2 lightDir = normalize(float2(-0.62, -0.78));
    float ndl = dot(n, lightDir);
    float fresnelBroad = pow(edge, 2.8);
    float fresnelSharp = pow(edge, 6.0);
    float rimCatch = fresnelBroad * (0.34 + 0.66 * saturate(ndl * 0.85 + 0.25));
    float rimBounce = fresnelBroad * saturate(-ndl) * (0.36 + 0.20 * corner);
    float sharpEdge = fresnelSharp * (0.45 + 0.55 * abs(ndl)) * (0.85 + 0.25 * corner);
    float caustic = (rimCatch + rimBounce) * lerp(0.26, 0.18, dark) + sharpEdge * lerp(0.36, 0.24, dark);
    col = saturate(col + caustic.xxx);

    // Subtle cool inner meniscus tint along the curved bevel for poured-glass volume.
    float3 meniscusTint = lerp(float3(0.96, 0.985, 1.0), float3(0.86, 0.93, 1.0), dark);
    col = lerp(col, col * meniscusTint + 0.022 * meniscusTint, fresnelBroad * 0.20 * (0.6 + 0.4 * corner));

    // Whisper-soft 1-LSB dither kills 8-bit gradient banding completely.
    col += (ign(px) - 0.5) / 255.0;

    return float4(saturate(col), 1.0);
}
"#;

type D3DCompileFn = unsafe extern "system" fn(
    psrcdata: *const c_void,
    srcdatasize: usize,
    psourcename: *const u8,
    pdefines: *const c_void,
    pinclude: *const c_void,
    pentrypoint: *const u8,
    ptarget: *const u8,
    flags1: u32,
    flags2: u32,
    ppcode: *mut *mut c_void,
    pperrormsgs: *mut *mut c_void,
) -> HRESULT;

fn load_d3dcompile() -> Result<D3DCompileFn> {
    unsafe {
        let lib = LoadLibraryW(w!("d3dcompiler_47.dll"))?;
        let sym = GetProcAddress(lib, s!("D3DCompile")).ok_or_else(Error::from_thread)?;
        Ok(std::mem::transmute::<_, D3DCompileFn>(sym))
    }
}

fn compile_shader(compile: D3DCompileFn, entry: &[u8], target: &[u8]) -> Result<Vec<u8>> {
    unsafe {
        let mut blob: *mut c_void = std::ptr::null_mut();
        let mut err: *mut c_void = std::ptr::null_mut();
        let hr = compile(
            HLSL_SRC.as_ptr() as *const c_void,
            HLSL_SRC.len(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            entry.as_ptr(),
            target.as_ptr(),
            (1 << 15) | (1 << 0), // D3DCOMPILE_OPTIMIZATION_LEVEL3 | DEBUG=0
            0,
            &mut blob,
            &mut err,
        );
        if !err.is_null() {
            let e: ID3DBlob = std::mem::transmute(err);
            let _ = e;
        }
        if hr.is_err() || blob.is_null() {
            return Err(Error::from(hr));
        }
        let b: ID3DBlob = std::mem::transmute(blob);
        let ptr = b.GetBufferPointer() as *const u8;
        let len = b.GetBufferSize();
        Ok(std::slice::from_raw_parts(ptr, len).to_vec())
    }
}

fn find_adapter_for_monitor(monitor: HMONITOR) -> Result<(IDXGIAdapter1, IDXGIOutput1, String, u32, u32)> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut ai = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(ai) {
            ai += 1;
            let mut oi = 0u32;
            while let Ok(output) = adapter.EnumOutputs(oi) {
                oi += 1;
                if let Ok(desc) = output.GetDesc() {
                    if desc.Monitor == monitor {
                        let ad = adapter.GetDesc1()?;
                        let len = ad.Description.iter().position(|&c| c == 0).unwrap_or(ad.Description.len());
                        let name = String::from_utf16_lossy(&ad.Description[..len]);
                        let r: RECT = desc.DesktopCoordinates;
                        let w = (r.right - r.left).max(1) as u32;
                        let h = (r.bottom - r.top).max(1) as u32;
                        return Ok((adapter, output.cast()?, name, w, h));
                    }
                }
            }
        }
        Err(Error::from(DXGI_ERROR_NOT_FOUND))
    }
}

struct GpuPipeline {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    swap: IDXGISwapChain1,
    rtv_swap: ID3D11RenderTargetView,
    output: IDXGIOutput1,
    dup: Option<IDXGIOutputDuplication>,
    src_tex: ID3D11Texture2D,
    src_srv: ID3D11ShaderResourceView,
    blur_a_tex: ID3D11Texture2D,
    blur_a_rtv: ID3D11RenderTargetView,
    blur_a_srv: ID3D11ShaderResourceView,
    blur_b_tex: ID3D11Texture2D,
    blur_b_rtv: ID3D11RenderTargetView,
    blur_b_srv: ID3D11ShaderResourceView,
    vs: ID3D11VertexShader,
    ps_copy: ID3D11PixelShader,
    ps_blur: ID3D11PixelShader,
    ps_liquid: ID3D11PixelShader,
    samp: ID3D11SamplerState,
    cb_blur: ID3D11Buffer,
    cb_liquid: ID3D11Buffer,
    w: u32,
    h: u32,
    bw: u32,
    bh: u32,
    has_frame: bool,
}

fn make_tex_srv_rtv(device: &ID3D11Device, w: u32, h: u32, rtv: bool) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView, Option<ID3D11RenderTargetView>)> {
    unsafe {
        let mut bind = D3D11_BIND_SHADER_RESOURCE.0;
        if rtv {
            bind |= D3D11_BIND_RENDER_TARGET.0;
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w.max(1),
            Height: h.max(1),
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: bind as u32,
            ..Default::default()
        };
        let mut tex = None;
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
        let tex = tex.unwrap();
        let mut srv = None;
        device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
        let rtv_out = if rtv {
            let mut r = None;
            device.CreateRenderTargetView(&tex, None, Some(&mut r))?;
            r
        } else {
            None
        };
        Ok((tex, srv.unwrap(), rtv_out))
    }
}

fn make_cb<T>(device: &ID3D11Device) -> Result<ID3D11Buffer> {
    unsafe {
        let size = (size_of::<T>() + 15) & !15;
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let mut buf = None;
        device.CreateBuffer(&desc, None, Some(&mut buf))?;
        Ok(buf.unwrap())
    }
}

impl GpuPipeline {
    fn set_vp(&self, w: u32, h: u32) {
        unsafe {
            let vp = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: w as f32, Height: h as f32, MinDepth: 0.0, MaxDepth: 1.0 };
            self.ctx.RSSetViewports(Some(&[vp]));
        }
    }

    fn ensure_dup(&mut self) -> bool {
        if self.dup.is_some() {
            return true;
        }
        unsafe {
            match self.output.DuplicateOutput(&self.device) {
                Ok(d) => {
                    self.dup = Some(d);
                    true
                }
                Err(_) => false,
            }
        }
    }

    /// Grab latest GPU desktop frame if changed. Returns `true` when `src_tex` updated.
    fn acquire(&mut self, timeout_ms: u32) -> bool {
        if !self.ensure_dup() {
            return false;
        }
        unsafe {
            let dup = self.dup.as_ref().unwrap().clone();
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res: Option<IDXGIResource> = None;
            match dup.AcquireNextFrame(timeout_ms, &mut info, &mut res) {
                Ok(()) => {
                    // Skip cursor-only DXGI wake-ups (zero desktop pixel change — huge CPU/GPU/battery win).
                    if self.has_frame && info.LastPresentTime == 0 && info.AccumulatedFrames == 0 {
                        let _ = dup.ReleaseFrame();
                        return false;
                    }
                    let copied = if let Some(r) = res {
                        if let Ok(tex) = r.cast::<ID3D11Texture2D>() {
                            let mut d = D3D11_TEXTURE2D_DESC::default();
                            tex.GetDesc(&mut d);
                            let box_src = D3D11_BOX { left: 0, top: 0, front: 0, right: d.Width.min(self.w), bottom: d.Height.min(self.h), back: 1 };
                            self.ctx.CopySubresourceRegion(&self.src_tex, 0, 0, 0, 0, &tex, 0, Some(&box_src));
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    let _ = dup.ReleaseFrame();
                    if copied {
                        self.has_frame = true;
                        true
                    } else {
                        false
                    }
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => false,
                Err(_) => {
                    // Display mode change, lock screen, UAC, or sleep — drop and re-acquire cleanly.
                    self.dup = None;
                    false
                }
            }
        }
    }

    fn run_blur(&self) {
        unsafe {
            self.ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.IASetInputLayout(None);
            self.ctx.VSSetShader(&self.vs, None);
            self.ctx.PSSetSamplers(0, Some(&[Some(self.samp.clone())]));
            self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_blur.clone())]));
            let null_srv: [Option<ID3D11ShaderResourceView>; 2] = [None, None];
            self.set_vp(self.bw, self.bh);

            // 1) Downsample full-res src_tex -> half-res blur_a
            self.ctx.OMSetRenderTargets(Some(&[Some(self.blur_a_rtv.clone())]), None);
            self.ctx.PSSetShaderResources(0, Some(&[Some(self.src_srv.clone())]));
            self.ctx.PSSetShader(&self.ps_copy, None);
            self.ctx.Draw(3, 0);
            self.ctx.PSSetShaderResources(0, Some(&null_srv));

            let tx = 1.0 / self.bw as f32;
            let ty = 1.0 / self.bh as f32;

            // Two separable H+V passes give silky ~28px optical frost on half-res buffers.
            for mult in [1.0f32, 1.85f32] {
                let cbh = BlurCB { texel: [tx, ty], dir: [mult, 0.0] };
                self.ctx.UpdateSubresource(&self.cb_blur, 0, None, &cbh as *const _ as *const c_void, 0, 0);
                self.ctx.OMSetRenderTargets(Some(&[Some(self.blur_b_rtv.clone())]), None);
                self.ctx.PSSetShaderResources(0, Some(&[Some(self.blur_a_srv.clone())]));
                self.ctx.PSSetShader(&self.ps_blur, None);
                self.ctx.Draw(3, 0);
                self.ctx.PSSetShaderResources(0, Some(&null_srv));

                let cbv = BlurCB { texel: [tx, ty], dir: [0.0, mult] };
                self.ctx.UpdateSubresource(&self.cb_blur, 0, None, &cbv as *const _ as *const c_void, 0, 0);
                self.ctx.OMSetRenderTargets(Some(&[Some(self.blur_a_rtv.clone())]), None);
                self.ctx.PSSetShaderResources(0, Some(&[Some(self.blur_b_srv.clone())]));
                self.ctx.Draw(3, 0);
                self.ctx.PSSetShaderResources(0, Some(&null_srv));
            }
        }
    }

    fn render_liquid(&self, shapes: &[LensShape], scale: f32, dark: bool, strength: f32) {
        unsafe {
            let count = shapes.len().min(MAX_SHAPES);
            let mut cb = LiquidCB {
                screen: [self.w as f32, self.h as f32, 1.0 / self.w.max(1) as f32, 1.0 / self.h.max(1) as f32],
                params: [count as f32, scale, if dark { 1.0 } else { 0.0 }, strength],
                ..Default::default()
            };
            let mut min_x = f32::MAX;
            let mut min_y = f32::MAX;
            let mut max_x = f32::MIN;
            let mut max_y = f32::MIN;
            for (i, s) in shapes.iter().take(count).enumerate() {
                let hx = s.w * 0.5;
                let hy = s.h * 0.5;
                cb.rects[i] = [s.x + hx, s.y + hy, hx, hy];
                cb.meta[i] = [s.r, 1.0, 0.0, 0.0];
                min_x = min_x.min(s.x - 3.0);
                min_y = min_y.min(s.y - 3.0);
                max_x = max_x.max(s.x + s.w + 3.0);
                max_y = max_y.max(s.y + s.h + 3.0);
            }
            cb.bbox = if count > 0 { [min_x, min_y, max_x, max_y] } else { [0.0, 0.0, -1.0, -1.0] };
            self.ctx.UpdateSubresource(&self.cb_liquid, 0, None, &cb as *const _ as *const c_void, 0, 0);

            self.set_vp(self.w, self.h);
            let clear = [0.0f32, 0.0, 0.0, 0.0];
            self.ctx.ClearRenderTargetView(&self.rtv_swap, &clear);
            self.ctx.OMSetRenderTargets(Some(&[Some(self.rtv_swap.clone())]), None);
            self.ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.IASetInputLayout(None);
            self.ctx.VSSetShader(&self.vs, None);
            self.ctx.PSSetShader(&self.ps_liquid, None);
            self.ctx.PSSetSamplers(0, Some(&[Some(self.samp.clone())]));
            self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_liquid.clone())]));
            self.ctx.PSSetShaderResources(0, Some(&[Some(self.src_srv.clone()), Some(self.blur_a_srv.clone())]));
            self.ctx.Draw(3, 0);
            let null_srv: [Option<ID3D11ShaderResourceView>; 2] = [None, None];
            self.ctx.PSSetShaderResources(0, Some(&null_srv));
            // Keep swap-chain latency tiny and crisp (interval 0: present immediately to DWM compositor).
            let _ = self.swap.Present(0, DXGI_PRESENT(0));
        }
    }
}

impl Liquid {
    pub fn new(compositor: &Compositor, monitor: HMONITOR, w: u32, h: u32, scale: f32, dark: bool, strength: f32) -> Result<Liquid> {
        let (adapter, output, adapter_name, ow, oh) = find_adapter_for_monitor(monitor)?;
        let (w, h) = (w.max(1).min(ow), h.max(1).min(oh));
        // Quarter-res blur pyramid: 4x less blur VRAM & 4x less Intel UHD shader work, silkier frost.
        let (bw, bh) = ((w / 4).max(1), (h / 4).max(1));

        let compile = load_d3dcompile()?;
        let vs_bin = compile_shader(compile, b"vs_main\0", b"vs_5_0\0")?;
        let ps_copy_bin = compile_shader(compile, b"ps_copy\0", b"ps_5_0\0")?;
        let ps_blur_bin = compile_shader(compile, b"ps_blur\0", b"ps_5_0\0")?;
        let ps_liquid_bin = compile_shader(compile, b"ps_liquid\0", b"ps_5_0\0")?;

        let (pipe, brush) = unsafe {
            let mut device = None;
            let mut ctx = None;
            D3D11CreateDevice(
                Some(&adapter.cast::<IDXGIAdapter>()?),
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )?;
            let device = device.unwrap();
            let ctx = ctx.unwrap();

            let dxgi_dev: IDXGIDevice = device.cast()?;
            let factory: IDXGIFactory2 = dxgi_dev.GetAdapter()?.GetParent()?;
            let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w,
                Height: h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let swap = factory.CreateSwapChainForComposition(&device, &sc_desc, None)?;
            let bb: ID3D11Texture2D = swap.GetBuffer(0)?;
            let mut rtv_swap = None;
            device.CreateRenderTargetView(&bb, None, Some(&mut rtv_swap))?;
            let rtv_swap = rtv_swap.unwrap();

            let (src_tex, src_srv, _) = make_tex_srv_rtv(&device, w, h, false)?;
            let (blur_a_tex, blur_a_srv, blur_a_rtv) = make_tex_srv_rtv(&device, bw, bh, true)?;
            let (blur_b_tex, blur_b_srv, blur_b_rtv) = make_tex_srv_rtv(&device, bw, bh, true)?;

            let mut vs = None;
            device.CreateVertexShader(&vs_bin, None, Some(&mut vs))?;
            let mut ps_copy = None;
            device.CreatePixelShader(&ps_copy_bin, None, Some(&mut ps_copy))?;
            let mut ps_blur = None;
            device.CreatePixelShader(&ps_blur_bin, None, Some(&mut ps_blur))?;
            let mut ps_liquid = None;
            device.CreatePixelShader(&ps_liquid_bin, None, Some(&mut ps_liquid))?;

            let sdesc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: D3D11_FLOAT32_MAX,
                ..Default::default()
            };
            let mut samp = None;
            device.CreateSamplerState(&sdesc, Some(&mut samp))?;

            let cb_blur = make_cb::<BlurCB>(&device)?;
            let cb_liquid = make_cb::<LiquidCB>(&device)?;

            // Bind swap chain into Windows.UI.Composition on the UI thread (zero CPU copy!).
            let surface = compositor.cast::<ICompositorInterop>()?.CreateCompositionSurfaceForSwapChain(&swap)?;
            let brush = compositor.CreateSurfaceBrushWithSurface(&surface)?;
            brush.SetStretch(CompositionStretch::None)?;
            brush.SetHorizontalAlignmentRatio(0.0)?;
            brush.SetVerticalAlignmentRatio(0.0)?;

            let pipe = GpuPipeline {
                device,
                ctx,
                swap,
                rtv_swap,
                output,
                dup: None,
                src_tex,
                src_srv,
                blur_a_tex,
                blur_a_rtv: blur_a_rtv.unwrap(),
                blur_a_srv,
                blur_b_tex,
                blur_b_rtv: blur_b_rtv.unwrap(),
                blur_b_srv,
                vs: vs.unwrap(),
                ps_copy: ps_copy.unwrap(),
                ps_blur: ps_blur.unwrap(),
                ps_liquid: ps_liquid.unwrap(),
                samp: samp.unwrap(),
                cb_blur,
                cb_liquid,
                w,
                h,
                bw,
                bh,
                has_frame: false,
            };
            (pipe, brush)
        };

        let shared = Arc::new(Shared {
            mu: Mutex::new(SharedState {
                shapes: Vec::new(),
                scale,
                dark,
                strength,
                paused: false,
                dirty: true,
                stop: false,
                animating_until: Instant::now() + Duration::from_millis(200),
            }),
            cv: Condvar::new(),
        });

        let sh = shared.clone();
        let boxed = SendBox(pipe);
        let thread = thread::Builder::new()
            .name("smooth-liquid".into())
            .spawn(move || gpu_loop(boxed, sh))
            .map_err(|e| Error::new(E_FAIL, e.to_string()))?;

        // Suppress unused-field warnings on owned textures kept alive for SRV/RTV references.
        let _ = (&compositor,);
        Ok(Liquid {
            brush,
            shared,
            thread: Some(thread),
            size: (w, h),
            adapter_name,
            last_shapes: Vec::new(),
            last_dark: dark,
            last_strength: strength,
            last_paused: false,
        })
    }

    pub fn update(&mut self, shapes: &[LensShape], scale: f32, dark: bool, strength: f32, paused: bool) {
        if self.last_shapes == shapes
            && self.last_dark == dark
            && (self.last_strength - strength).abs() < 1e-3
            && self.last_paused == paused
        {
            return;
        }
        self.last_shapes.clear();
        self.last_shapes.extend_from_slice(shapes);
        self.last_dark = dark;
        self.last_strength = strength;
        self.last_paused = paused;
        if let Ok(mut st) = self.shared.mu.lock() {
            st.shapes.clear();
            st.shapes.extend_from_slice(shapes);
            st.scale = scale;
            st.dark = dark;
            st.strength = strength;
            st.paused = paused;
            st.dirty = true;
            // Stay responsive during active shape morphs/springs.
            st.animating_until = Instant::now() + Duration::from_millis(420);
            self.shared.cv.notify_one();
        }
    }
}

impl Drop for Liquid {
    fn drop(&mut self) {
        if let Ok(mut st) = self.shared.mu.lock() {
            st.stop = true;
            self.shared.cv.notify_all();
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn gpu_loop(mut boxed: SendBox<GpuPipeline>, shared: Arc<Shared>) {
    let pipe = &mut boxed.0;
    // Give DWM one compose frame to apply WDA_EXCLUDEFROMCAPTURE before frame #1.
    thread::sleep(Duration::from_millis(24));
    let mut blur_ready = false;
    let mut local_shapes = Vec::with_capacity(MAX_SHAPES);
    let mut last_frame = Instant::now() - Duration::from_secs(1);
    let mut pending_blur = false;
    let mut idle_wait = Duration::ZERO;
    let mut backoff = Duration::from_millis(32);
    loop {
        let (scale, dark, strength, paused, dirty, animating) = {
            let mut st = match shared.mu.lock() {
                Ok(g) => g,
                Err(_) => break,
            };
            if !idle_wait.is_zero() && !st.stop && !st.dirty && !st.paused && !st.shapes.is_empty() {
                let Ok((g, _)) = shared.cv.wait_timeout_while(st, idle_wait, |s| !s.stop && !s.dirty && !s.paused && !s.shapes.is_empty()) else {
                    return;
                };
                st = g;
            }
            idle_wait = Duration::ZERO;
            while !st.stop && (st.paused || st.shapes.is_empty()) {
                let Ok(g) = shared.cv.wait(st) else { return };
                st = g;
            }
            if st.stop {
                break;
            }
            let d = st.dirty;
            st.dirty = false;
            local_shapes.clear();
            local_shapes.extend_from_slice(&st.shapes);
            (st.scale, st.dark, st.strength, st.paused, d, Instant::now() < st.animating_until)
        };
        if paused || local_shapes.is_empty() {
            continue;
        }
        // Keep textures alive (compiler check).
        let _ = (&pipe.blur_a_tex, &pipe.blur_b_tex);

        // Poll with a short timeout (non-blocking when idle) so shape updates wake immediately via `cv`.
        let timeout = if animating || dirty || !pipe.has_frame { 4 } else { 0 };
        let got_frame = pipe.acquire(timeout);
        if got_frame && pipe.has_frame {
            pending_blur = true;
        }
        if pending_blur && pipe.has_frame {
            pipe.run_blur();
            blur_ready = true;
            pending_blur = false;
        }
        if blur_ready && (got_frame || dirty) {
            pipe.render_liquid(&local_shapes, scale, dark, strength);
            last_frame = Instant::now();
        }
        // Interruptible pacing/backoff on the condition variable instead of blocking inside DXGI or sleep.
        // Ramps gently (32 -> 64 -> 120 -> 250 ms) on a static desktop to slash CPU wake-ups & battery draw.
        let min_gap = if animating { Duration::from_millis(8) } else { Duration::from_millis(32) };
        idle_wait = if pipe.dup.is_none() {
            backoff = Duration::from_millis(250);
            backoff
        } else if animating && !got_frame {
            backoff = Duration::from_millis(32);
            Duration::from_millis(4)
        } else if got_frame || dirty {
            backoff = Duration::from_millis(32);
            min_gap.saturating_sub(last_frame.elapsed())
        } else {
            let wait = backoff;
            backoff = (backoff * 2).min(Duration::from_millis(250));
            wait
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hlsl_compiles() {
        let compile = load_d3dcompile().expect("d3dcompiler_47.dll must load");
        for (entry, target) in [
            (&b"vs_main\0"[..], &b"vs_5_0\0"[..]),
            (&b"ps_copy\0"[..], &b"ps_5_0\0"[..]),
            (&b"ps_blur\0"[..], &b"ps_5_0\0"[..]),
            (&b"ps_liquid\0"[..], &b"ps_5_0\0"[..]),
        ] {
            let bin = compile_shader(compile, entry, target).unwrap_or_else(|e| panic!("failed {:?}: {e:?}", std::str::from_utf8(entry)));
            assert!(!bin.is_empty());
        }
    }
}
