//! Discord-style out-of-process transparent voice overlay (Windows).
//!
//! Renders a click-through, always-on-top `UpdateLayeredWindow` widget over
//! borderless/windowed games showing who is in the call, who is speaking,
//! mute/deafen icons, and red LIVE badges for active Go Live streams. Pressing
//! the overlay shortcut (Shift + ` by default) unlocks it for dragging and
//! quick mute/deafen/disconnect/watch actions without stealing game focus.

use crate::app::RustCord;
use discord::model::Id;
use eframe::egui;
#[cfg(not(windows))]
use std::sync::mpsc::Receiver;

#[cfg(windows)]
use crate::style::{icon, icon_font, medium, BOLD};
#[cfg(windows)]
use crate::voice_call::{HANG_UP, VOICE_GREEN};
#[cfg(windows)]
use eframe::egui::{Color32, FontFamily, FontId};
#[cfg(windows)]
use std::collections::{HashMap, HashSet};

#[cfg(windows)]
fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

#[cfg(windows)]
const WIDGET_W: f32 = 264.0;
#[cfg(windows)]
const PAD: f32 = 6.0;
#[cfg(windows)]
const HEADER_H: f32 = 32.0;
#[cfg(windows)]
const ROW_H: f32 = 32.0;
#[cfg(windows)]
const ROW_GAP: f32 = 4.0;
#[cfg(windows)]
const MAX_ROWS: usize = 10;
#[cfg(windows)]
const AVATAR_SIZE: f32 = 28.0;
#[cfg(windows)]
const DEFAULT_POS: (i32, i32) = (20, 20);

#[cfg(windows)]
const TILE_COLORS: [u32; 8] = [0x3d4f9f, 0x2e7470, 0x6d3f86, 0x8a5130, 0x2f6497, 0x5d6e2e, 0x96405f, 0x4b5470];

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayAction {
    ToggleMute,
    ToggleDeafen,
    Disconnect,
    WatchStream(Id),
    Moved(i32, i32),
    SetUnlocked(bool),
    Hover(Option<usize>),
}

#[cfg(windows)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hitbox {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub action: HitAction,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitAction {
    ToggleMute,
    ToggleDeafen,
    Disconnect,
    WatchStream(u64),
}

#[cfg(windows)]
#[derive(Clone, PartialEq, Eq, Hash)]
struct RowKey {
    id: u64,
    name: String,
    avatar: Option<String>,
    speaking: bool,
    muted: bool,
    deafened: bool,
    streaming: bool,
    is_me: bool,
}

#[cfg(windows)]
#[derive(PartialEq, Eq)]
struct RenderKey {
    rows: Vec<RowKey>,
    extra: usize,
    unlocked: bool,
    self_muted: bool,
    self_deaf: bool,
    hover: Option<usize>,
    key_label: String,
    ppp_bits: u32,
    pos: (i32, i32),
    avatar_gen: usize,
}

#[derive(Default)]
pub struct OverlayState {
    pub unlocked: bool,
    #[cfg(windows)]
    hover: Option<usize>,
    #[cfg(windows)]
    last_key: Option<RenderKey>,
    #[cfg(windows)]
    visible: bool,
    #[cfg(windows)]
    avatars: HashMap<String, Option<tiny_skia::Pixmap>>,
    #[cfg(windows)]
    avatar_gen: usize,
    #[cfg(windows)]
    requested: HashSet<String>,
    #[cfg(windows)]
    handle: Option<win::Handle>,
    #[cfg(not(windows))]
    _rx: Option<Receiver<OverlayAction>>,
}

/// Short human-readable label for the overlay lock/unlock hotkey.
pub fn shortcut_label(vk: u32) -> String {
    if vk == 0 {
        "SHIFT + `".into()
    } else {
        crate::hotkey::name(vk).to_uppercase()
    }
}

#[cfg(not(windows))]
pub fn remove() {}

#[cfg(windows)]
pub use win::remove;

impl OverlayState {
    pub fn start(ctx: &egui::Context) -> Self {
        #[cfg(windows)]
        {
            Self {
                handle: win::start(ctx.clone()),
                ..Default::default()
            }
        }
        #[cfg(not(windows))]
        {
            let _ = ctx;
            Self::default()
        }
    }
}

impl RustCord {
    /// Update the floating voice overlay each frame (Windows only; no-op elsewhere).
    pub fn overlay_tick(&mut self, ctx: &egui::Context) {
        #[cfg(not(windows))]
        {
            let _ = ctx;
        }
        #[cfg(windows)]
        {
            let mut actions = Vec::new();
            if let Some(h) = &self.overlay.handle {
                while let Ok(a) = h.rx.try_recv() {
                    actions.push(a);
                }
            }
            for act in actions {
                match act {
                    OverlayAction::ToggleMute => self.toggle_self_mute(),
                    OverlayAction::ToggleDeafen => self.toggle_self_deaf(),
                    OverlayAction::Disconnect => self.leave_voice(),
                    OverlayAction::WatchStream(uid) => {
                        if let Some(ch) = self.voice.as_ref().map(|v| v.channel) {
                            self.watch_from_list(uid, ch);
                            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                        }
                    }
                    OverlayAction::Moved(x, y) => {
                        self.voice_ui.prefs.overlay_pos = Some((x, y));
                        self.voice_ui.changed();
                    }
                    OverlayAction::SetUnlocked(u) => {
                        self.overlay.unlocked = u;
                        if !u {
                            self.overlay.hover = None;
                        }
                    }
                    OverlayAction::Hover(h) => self.overlay.hover = h,
                }
            }

            let in_call = self.voice.is_some();
            let enabled = self.voice_ui.prefs.overlay_enabled && in_call;
            if let Some(h) = &self.overlay.handle {
                h.set_hotkey(enabled, self.voice_ui.prefs.overlay_key);
            }

            let focused = crate::tray::is_foreground(self.hwnd).unwrap_or(false);
            let show = enabled && (self.overlay.unlocked || !self.voice_ui.prefs.overlay_hide_focused || !focused);
            if !show {
                if self.overlay.visible {
                    self.overlay.visible = false;
                    self.overlay.last_key = None;
                    if let Some(h) = &self.overlay.handle {
                        h.hide();
                    }
                }
                if !in_call && self.overlay.unlocked {
                    self.overlay.unlocked = false;
                    self.overlay.hover = None;
                }
                return;
            }

            let Some(v) = self.voice.as_ref() else { return };
            let channel = v.channel;
            let gid = v.guild;
            let me = self.store.me_id();
            let mut ids = self.store.voice.get(&channel).cloned().unwrap_or_default();
            if let Some(me) = me {
                ids.retain(|u| *u != me);
                ids.insert(0, me);
            }
            let total = ids.len();
            let extra = total.saturating_sub(MAX_ROWS);
            ids.truncate(MAX_ROWS);

            let ppp = ctx.pixels_per_point().max(1.0);
            let av_px = (AVATAR_SIZE * ppp).round().max(16.0) as u32;
            let mut rows = Vec::with_capacity(ids.len());
            for id in ids {
                let is_me = Some(id) == me;
                let user = if is_me { self.store.me.clone() } else { self.store.users.get(&id).cloned() };
                let nick = self.store.nick_in(gid, Some(channel), id);
                let name = nick.or_else(|| user.as_ref().map(|u| u.display_name().to_string())).unwrap_or_else(|| "Unknown".into());
                let avatar = user.as_ref().map(|u| u.avatar_or_default(64));
                if let Some(url) = &avatar {
                    self.ensure_overlay_avatar(ctx, url, av_px);
                }
                let flags = self.store.voice_flags.get(&id).copied().unwrap_or_default();
                let (muted, deafened) = if is_me { (self.self_mute || self.self_deaf, self.self_deaf) } else { (flags.muted, flags.deafened) };
                let streaming = if is_me { self.go_live.as_ref().is_some_and(|g| g.channel == channel) } else { flags.streaming };
                rows.push(RowKey {
                    id: id.0,
                    name,
                    avatar,
                    speaking: self.is_speaking(id),
                    muted,
                    deafened,
                    streaming,
                    is_me,
                });
            }

            let pos = self.voice_ui.prefs.overlay_pos.unwrap_or(DEFAULT_POS);
            let key_label = shortcut_label(self.voice_ui.prefs.overlay_key);
            let key = RenderKey {
                rows,
                extra,
                unlocked: self.overlay.unlocked,
                self_muted: self.self_mute || self.self_deaf,
                self_deaf: self.self_deaf,
                hover: self.overlay.hover,
                key_label,
                ppp_bits: ppp.to_bits(),
                pos,
                avatar_gen: self.overlay.avatar_gen,
            };

            if self.overlay.last_key.as_ref() == Some(&key) && self.overlay.visible {
                return;
            }
            if let Some((bgra, w, h, hitboxes)) = render_overlay(ctx, &key, &self.overlay.avatars, ppp) {
                self.overlay.visible = true;
                self.overlay.last_key = Some(key);
                if let Some(handle) = &self.overlay.handle {
                    handle.show(win::Surface {
                        bgra,
                        width: w,
                        height: h,
                        x: pos.0,
                        y: pos.1,
                        unlocked: self.overlay.unlocked,
                        hitboxes,
                    });
                }
            }
        }
    }

    #[cfg(windows)]
    fn ensure_overlay_avatar(&mut self, ctx: &egui::Context, url: &str, px: u32) {
        let cache_key = format!("{url}@{px}");
        if self.overlay.avatars.contains_key(&cache_key) {
            return;
        }
        if let Ok(egui::load::BytesPoll::Ready { bytes, .. }) = ctx.try_load_bytes(url) {
            let decoded = decode_circle_avatar(&bytes, px);
            if decoded.is_some() {
                self.overlay.avatar_gen = self.overlay.avatar_gen.wrapping_add(1);
            }
            self.overlay.avatars.insert(cache_key, decoded);
            if self.overlay.avatars.len() > 96 {
                self.overlay.avatars.clear();
            }
        } else if self.overlay.requested.insert(url.to_string()) {
            ctx.request_repaint();
        }
    }
}

#[cfg(windows)]
fn decode_circle_avatar(bytes: &[u8], size: u32) -> Option<tiny_skia::Pixmap> {
    let img = crate::net_images::decode_limited(bytes).ok()?;
    let rgba = img.resize_exact(size, size, image::imageops::FilterType::Triangle).to_rgba8();
    let mut px = tiny_skia::Pixmap::new(size, size)?;
    let r = size as f32 / 2.0;
    let cx = r;
    let cy = r;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let edge = (r - dist + 0.5).clamp(0.0, 1.0);
            if edge <= 0.0 {
                continue;
            }
            let p = rgba.get_pixel(x, y).0;
            let a = (f32::from(p[3]) / 255.0) * edge;
            let premul = [
                (f32::from(p[0]) * a).round() as u8,
                (f32::from(p[1]) * a).round() as u8,
                (f32::from(p[2]) * a).round() as u8,
                (a * 255.0).round() as u8,
            ];
            let idx = ((y * size + x) * 4) as usize;
            px.data_mut()[idx..idx + 4].copy_from_slice(&premul);
        }
    }
    Some(px)
}

#[cfg(windows)]
fn render_overlay(
    ctx: &egui::Context,
    key: &RenderKey,
    avatars: &HashMap<String, Option<tiny_skia::Pixmap>>,
    ppp: f32,
) -> Option<(Vec<u8>, i32, i32, Vec<Hitbox>)> {
    let header_space = if key.unlocked { HEADER_H + 6.0 } else { 0.0 };
    let rows_h = key.rows.len() as f32 * ROW_H + key.rows.len().saturating_sub(1) as f32 * ROW_GAP;
    let extra_h = if key.extra > 0 { 22.0 + ROW_GAP } else { 0.0 };
    let total_w = WIDGET_W + PAD * 2.0;
    let total_h = (PAD * 2.0 + header_space + rows_h + extra_h).max(44.0);

    let px_w = (total_w * ppp).ceil() as u32;
    let px_h = (total_h * ppp).ceil() as u32;
    let mut pixmap = tiny_skia::Pixmap::new(px_w, px_h)?;
    let tf = tiny_skia::Transform::from_scale(ppp, ppp);
    let mut hitboxes = Vec::new();

    // Pre-layout text/icons in egui's font manager before grabbing the font atlas.
    let mut y = PAD;
    if key.unlocked {
        let hdr_rect = (PAD, y, WIDGET_W, HEADER_H);
        fill_rounded_rect(&mut pixmap, tf, hdr_rect, 8.0, [17, 18, 20, 236]);
        stroke_rounded_rect(&mut pixmap, tf, hdr_rect, 8.0, 1.0, [88, 101, 242, 185]);

        let title = ctx.fonts(|f| f.layout_no_wrap(format!("Overlay · {}", key.key_label), medium(12.0), Color32::from_rgb(0xdb, 0xde, 0xe1)));
        let btn_size = 22.0;
        let btn_gap = 4.0;
        let mut bx = PAD + WIDGET_W - 6.0 - btn_size;
        let by = y + (HEADER_H - btn_size) / 2.0;
        let buttons = [
            (
                HitAction::Disconnect,
                HANG_UP,
                Color32::from_rgb(0xf2, 0x3f, 0x43),
                [210, 45, 57, 45],
                [210, 45, 57, 110],
            ),
            (
                HitAction::ToggleDeafen,
                if key.self_deaf { icon::DEAFENED } else { icon::HEADPHONES },
                if key.self_deaf { Color32::from_rgb(0xf2, 0x3f, 0x43) } else { Color32::WHITE },
                if key.self_deaf { [210, 45, 57, 50] } else { [255, 255, 255, 18] },
                if key.self_deaf { [210, 45, 57, 90] } else { [255, 255, 255, 42] },
            ),
            (
                HitAction::ToggleMute,
                if key.self_muted { icon::MIC_OFF } else { icon::MIC },
                if key.self_muted { Color32::from_rgb(0xf2, 0x3f, 0x43) } else { Color32::WHITE },
                if key.self_muted { [210, 45, 57, 50] } else { [255, 255, 255, 18] },
                if key.self_muted { [210, 45, 57, 90] } else { [255, 255, 255, 42] },
            ),
        ];
        let mut btn_galleys = Vec::with_capacity(buttons.len());
        for (action, glyph, fg, fill, hover_fill) in buttons {
            let idx = hitboxes.len();
            let hovered = key.hover == Some(idx);
            fill_rounded_rect(&mut pixmap, tf, (bx, by, btn_size, btn_size), 6.0, if hovered { hover_fill } else { fill });
            let g = ctx.fonts(|f| f.layout_no_wrap(glyph.into(), icon_font(12.5), fg));
            btn_galleys.push((g, bx, by, btn_size));
            hitboxes.push(Hitbox {
                x: (bx * ppp).round() as i32,
                y: (by * ppp).round() as i32,
                w: (btn_size * ppp).round() as i32,
                h: (btn_size * ppp).round() as i32,
                action,
            });
            bx -= btn_size + btn_gap;
        }
        let font_img = ctx.fonts(|f| f.image());
        draw_galley(&mut pixmap, &font_img, &title, PAD + 10.0, y + (HEADER_H - title.size().y) / 2.0, ppp, Some(PAD + WIDGET_W - 92.0));
        for (g, bx, by, bs) in btn_galleys {
            draw_galley(&mut pixmap, &font_img, &g, bx + (bs - g.size().x) / 2.0, by + (bs - g.size().y) / 2.0, ppp, None);
        }
        y += HEADER_H + 6.0;
    }

    let av_px = (AVATAR_SIZE * ppp).round().max(16.0) as u32;
    let mut row_texts = Vec::with_capacity(key.rows.len());
    for row in &key.rows {
        let av_cx = PAD + AVATAR_SIZE / 2.0;
        let av_cy = y + ROW_H / 2.0;
        let r = AVATAR_SIZE / 2.0;
        if row.speaking {
            fill_circle(&mut pixmap, tf, av_cx, av_cy, r + 3.5, [VOICE_GREEN.r(), VOICE_GREEN.g(), VOICE_GREEN.b(), 64]);
        }
        let mut drew_avatar = false;
        if let Some(url) = &row.avatar {
            let cache_key = format!("{url}@{av_px}");
            if let Some(Some(av_pix)) = avatars.get(&cache_key) {
                pixmap.draw_pixmap(
                    ((av_cx - r) * ppp).round() as i32,
                    ((av_cy - r) * ppp).round() as i32,
                    av_pix.as_ref(),
                    &tiny_skia::PixmapPaint::default(),
                    tiny_skia::Transform::identity(),
                    None,
                );
                drew_avatar = true;
            }
        }
        let mut initial_galley = None;
        if !drew_avatar {
            let c = TILE_COLORS[(row.id >> 22) as usize % TILE_COLORS.len()];
            fill_circle(&mut pixmap, tf, av_cx, av_cy, r, [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]);
            let ch = row.name.chars().next().unwrap_or('?').to_uppercase().to_string();
            initial_galley = Some((ctx.fonts(|f| f.layout_no_wrap(ch, bold(13.0), Color32::WHITE)), av_cx, av_cy));
        }
        if row.speaking {
            stroke_circle(&mut pixmap, tf, av_cx, av_cy, r + 1.0, 2.0, [VOICE_GREEN.r(), VOICE_GREEN.g(), VOICE_GREEN.b(), 255]);
        }

        let pill_x = PAD + AVATAR_SIZE + 6.0;
        let pill_w = WIDGET_W - AVATAR_SIZE - 6.0;
        let pill_y = y + 2.0;
        let pill_h = ROW_H - 4.0;
        let pill_rect = (pill_x, pill_y, pill_w, pill_h);
        let fill = if row.speaking { [20, 22, 26, 230] } else { [17, 18, 20, 196] };
        let edge = if row.speaking { [VOICE_GREEN.r(), VOICE_GREEN.g(), VOICE_GREEN.b(), 155] } else { [255, 255, 255, 24] };
        fill_rounded_rect(&mut pixmap, tf, pill_rect, 8.0, fill);
        stroke_rounded_rect(&mut pixmap, tf, pill_rect, 8.0, 1.0, edge);

        let mut right = pill_x + pill_w - 8.0;
        let mut live_galley = None;
        if row.streaming {
            let g = ctx.fonts(|f| f.layout_no_wrap("LIVE".into(), bold(9.5), Color32::WHITE));
            let lw = g.size().x + 10.0;
            let lh = g.size().y + 3.0;
            let lx = right - lw;
            let ly = pill_y + (pill_h - lh) / 2.0;
            let watch_hover = if key.unlocked && !row.is_me {
                let idx = hitboxes.len();
                let h = key.hover == Some(idx);
                hitboxes.push(Hitbox {
                    x: (lx * ppp).round() as i32,
                    y: (ly * ppp).round() as i32,
                    w: (lw * ppp).round() as i32,
                    h: (lh * ppp).round() as i32,
                    action: HitAction::WatchStream(row.id),
                });
                h
            } else {
                false
            };
            fill_rounded_rect(&mut pixmap, tf, (lx, ly, lw, lh), 4.0, if watch_hover { [255, 92, 95, 255] } else { [237, 66, 69, 255] });
            live_galley = Some((g, lx + 5.0, ly + 1.5));
            right = lx - 6.0;
        }
        let mut status_galley = None;
        if row.deafened || row.muted {
            let glyph = if row.deafened { icon::DEAFENED } else { icon::MIC_OFF };
            let g = ctx.fonts(|f| f.layout_no_wrap(glyph.into(), icon_font(12.5), Color32::from_rgb(0xf2, 0x3f, 0x43)));
            let gx = right - g.size().x;
            let gy = pill_y + (pill_h - g.size().y) / 2.0;
            status_galley = Some((g, gx, gy));
            right = gx - 5.0;
        }

        let name_color = if row.speaking { Color32::WHITE } else { Color32::from_rgb(0xb5, 0xba, 0xc1) };
        let name_galley = ctx.fonts(|f| f.layout_no_wrap(row.name.clone(), medium(13.0), name_color));
        row_texts.push((initial_galley, live_galley, status_galley, name_galley, pill_x + 9.0, pill_y, pill_h, right));
        y += ROW_H + ROW_GAP;
    }

    let extra_galley = if key.extra > 0 {
        let label = format!("+{} more in voice", key.extra);
        let pill_x = PAD + AVATAR_SIZE + 6.0;
        let pill_w = WIDGET_W - AVATAR_SIZE - 6.0;
        fill_rounded_rect(&mut pixmap, tf, (pill_x, y, pill_w, 22.0), 7.0, [17, 18, 20, 178]);
        Some((ctx.fonts(|f| f.layout_no_wrap(label, medium(11.5), Color32::from_rgb(0x94, 0x9b, 0xa4))), pill_x + 9.0, y))
    } else {
        None
    };

    let font_img = ctx.fonts(|f| f.image());
    for (initial, live, status, name, nx, py, ph, max_x) in row_texts {
        if let Some((g, cx, cy)) = initial {
            draw_galley(&mut pixmap, &font_img, &g, cx - g.size().x / 2.0, cy - g.size().y / 2.0, ppp, None);
        }
        draw_galley(&mut pixmap, &font_img, &name, nx, py + (ph - name.size().y) / 2.0, ppp, Some(max_x));
        if let Some((g, sx, sy)) = status {
            draw_galley(&mut pixmap, &font_img, &g, sx, sy, ppp, None);
        }
        if let Some((g, lx, ly)) = live {
            draw_galley(&mut pixmap, &font_img, &g, lx, ly, ppp, None);
        }
    }
    if let Some((g, ex, ey)) = extra_galley {
        draw_galley(&mut pixmap, &font_img, &g, ex, ey + (22.0 - g.size().y) / 2.0, ppp, None);
    }

    // tiny-skia is premultiplied RGBA; UpdateLayeredWindow wants premultiplied BGRA.
    let mut bgra = pixmap.take();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Some((bgra, px_w as i32, px_h as i32, hitboxes))
}

#[cfg(windows)]
fn draw_galley(px: &mut tiny_skia::Pixmap, atlas: &egui::FontImage, galley: &egui::Galley, ox: f32, oy: f32, ppp: f32, max_x: Option<f32>) {
    let [fw, fh] = atlas.size;
    let [pw, ph] = [px.width() as i32, px.height() as i32];
    let clip_x = max_x.map(|m| (m * ppp).floor() as i32).unwrap_or(pw).min(pw);
    let data = px.data_mut();
    for row in &galley.rows {
        let range = row.visuals.glyph_vertex_range.clone();
        let verts = &row.visuals.mesh.vertices;
        if range.end > verts.len() {
            continue;
        }
        for quad in verts[range].chunks_exact(4) {
            let (v0, v2) = (&quad[0], &quad[2]);
            let (u0, u1) = (v0.uv.x, v2.uv.x);
            // RustCord's epaint marks icon glyphs with negative v coordinates.
            let (uv_y0, uv_y1) = (v0.uv.y.abs(), v2.uv.y.abs());
            let x0 = ((ox + v0.pos.x) * ppp).round() as i32;
            let y0 = ((oy + v0.pos.y) * ppp).round() as i32;
            let x1 = ((ox + v2.pos.x) * ppp).round() as i32;
            let y1 = ((oy + v2.pos.y) * ppp).round() as i32;
            let (qw, qh) = ((x1 - x0).max(1), (y1 - y0).max(1));
            let [sr, sg, sb, sa] = v0.color.to_srgba_unmultiplied();
            let sa = sa as u32;
            for dy in 0..qh {
                let py = y0 + dy;
                if py < 0 || py >= ph {
                    continue;
                }
                let ty = ((uv_y0 + (dy as f32 + 0.5) / qh as f32 * (uv_y1 - uv_y0)).floor() as isize).clamp(0, fh as isize - 1) as usize;
                for dx in 0..qw {
                    let px_x = x0 + dx;
                    if px_x < 0 || px_x >= clip_x {
                        continue;
                    }
                    let tx = ((u0 + (dx as f32 + 0.5) / qw as f32 * (u1 - u0)).floor() as isize).clamp(0, fw as isize - 1) as usize;
                    let cov = atlas.pixels[ty * fw + tx] as u32;
                    if cov == 0 {
                        continue;
                    }
                    let a = (sa * cov + 127) / 255;
                    let inv = 255 - a;
                    let idx = ((py * pw + px_x) * 4) as usize;
                    data[idx] = ((sr as u32 * a + 127) / 255 + (data[idx] as u32 * inv + 127) / 255).min(255) as u8;
                    data[idx + 1] = ((sg as u32 * a + 127) / 255 + (data[idx + 1] as u32 * inv + 127) / 255).min(255) as u8;
                    data[idx + 2] = ((sb as u32 * a + 127) / 255 + (data[idx + 2] as u32 * inv + 127) / 255).min(255) as u8;
                    data[idx + 3] = (a + (data[idx + 3] as u32 * inv + 127) / 255).min(255) as u8;
                }
            }
        }
    }
}

#[cfg(windows)]
fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let k = r * 0.552_284_8;
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

#[cfg(windows)]
fn paint_rgba(c: [u8; 4]) -> tiny_skia::Paint<'static> {
    let mut p = tiny_skia::Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], c[3]);
    p.anti_alias = true;
    p
}

#[cfg(windows)]
fn fill_rounded_rect(px: &mut tiny_skia::Pixmap, tf: tiny_skia::Transform, (x, y, w, h): (f32, f32, f32, f32), r: f32, c: [u8; 4]) {
    if let Some(path) = rounded_rect_path(x, y, w, h, r) {
        px.fill_path(&path, &paint_rgba(c), tiny_skia::FillRule::Winding, tf, None);
    }
}

#[cfg(windows)]
fn stroke_rounded_rect(px: &mut tiny_skia::Pixmap, tf: tiny_skia::Transform, (x, y, w, h): (f32, f32, f32, f32), r: f32, width: f32, c: [u8; 4]) {
    if let Some(path) = rounded_rect_path(x, y, w, h, r) {
        let stroke = tiny_skia::Stroke { width, ..Default::default() };
        px.stroke_path(&path, &paint_rgba(c), &stroke, tf, None);
    }
}

#[cfg(windows)]
fn fill_circle(px: &mut tiny_skia::Pixmap, tf: tiny_skia::Transform, cx: f32, cy: f32, r: f32, c: [u8; 4]) {
    if let Some(path) = tiny_skia::PathBuilder::from_circle(cx, cy, r) {
        px.fill_path(&path, &paint_rgba(c), tiny_skia::FillRule::Winding, tf, None);
    }
}

#[cfg(windows)]
fn stroke_circle(px: &mut tiny_skia::Pixmap, tf: tiny_skia::Transform, cx: f32, cy: f32, r: f32, width: f32, c: [u8; 4]) {
    if let Some(path) = tiny_skia::PathBuilder::from_circle(cx, cy, r) {
        let stroke = tiny_skia::Stroke { width, ..Default::default() };
        px.stroke_path(&path, &paint_rgba(c), &stroke, tf, None);
    }
}

#[cfg(windows)]
mod win {
    use super::{HitAction, Hitbox, OverlayAction};
    use std::cell::RefCell;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::{Mutex, OnceLock};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const WM_SYNC: u32 = WM_APP + 2;
    const WM_HOTKEY_POLL: usize = 1;
    const BASE_EX_STYLE: u32 = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;

    pub struct Surface {
        pub bgra: Vec<u8>,
        pub width: i32,
        pub height: i32,
        pub x: i32,
        pub y: i32,
        pub unlocked: bool,
        pub hitboxes: Vec<Hitbox>,
    }

    enum Cmd {
        Show(Surface),
        Hide,
    }

    pub struct Handle {
        pub rx: Receiver<OverlayAction>,
        cmd_tx: Sender<Cmd>,
    }

    impl Handle {
        pub fn show(&self, surface: Surface) {
            let _ = self.cmd_tx.send(Cmd::Show(surface));
            poke();
        }

        pub fn hide(&self) {
            let _ = self.cmd_tx.send(Cmd::Hide);
            poke();
        }

        pub fn set_hotkey(&self, active: bool, key: u32) {
            let prev = HOTKEY_ACTIVE.swap(active, Ordering::AcqRel);
            HOTKEY_VK.store(key, Ordering::Release);
            if prev != active {
                poke();
            }
        }
    }

    static HWND_CELL: AtomicIsize = AtomicIsize::new(0);
    static HOTKEY_ACTIVE: AtomicBool = AtomicBool::new(false);
    static HOTKEY_VK: AtomicU32 = AtomicU32::new(0);
    static ACTION_TX: OnceLock<Mutex<Sender<OverlayAction>>> = OnceLock::new();
    static CTX: OnceLock<eframe::egui::Context> = OnceLock::new();
    static CMD_RX: OnceLock<Mutex<Receiver<Cmd>>> = OnceLock::new();

    #[derive(Default)]
    struct Drag {
        active: bool,
        start_cursor: (i32, i32),
        start_win: (i32, i32),
        win_size: (i32, i32),
    }

    struct State {
        unlocked: bool,
        visible: bool,
        hitboxes: Vec<Hitbox>,
        hover: Option<usize>,
        drag: Drag,
        hotkey_down: bool,
        topmost_ticks: u32,
        timer_on: bool,
    }

    impl Default for State {
        fn default() -> Self {
            Self {
                unlocked: false,
                visible: false,
                hitboxes: Vec::new(),
                hover: None,
                drag: Drag::default(),
                hotkey_down: false,
                topmost_ticks: 0,
                timer_on: false,
            }
        }
    }

    thread_local! {
        static STATE: RefCell<State> = RefCell::new(State::default());
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn poke() {
        let h = HWND_CELL.load(Ordering::Acquire);
        if h != 0 {
            unsafe {
                PostMessageW(h as HWND, WM_SYNC, 0, 0);
            }
        }
    }

    fn emit(act: OverlayAction) {
        if let Some(tx) = ACTION_TX.get().and_then(|m| m.lock().ok()) {
            let _ = tx.send(act);
        }
        if let Some(ctx) = CTX.get() {
            ctx.request_repaint();
        }
    }

    pub fn start(ctx: eframe::egui::Context) -> Option<Handle> {
        let (act_tx, act_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        ACTION_TX.set(Mutex::new(act_tx)).ok()?;
        CMD_RX.set(Mutex::new(cmd_rx)).ok()?;
        let _ = CTX.set(ctx);
        std::thread::Builder::new().name("rustcord-overlay".into()).spawn(|| unsafe { run() }).ok()?;
        Some(Handle { rx: act_rx, cmd_tx })
    }

    pub fn remove() {
        let h = HWND_CELL.load(Ordering::Acquire);
        if h != 0 {
            unsafe {
                PostMessageW(h as HWND, WM_CLOSE, 0, 0);
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
    }

    unsafe fn run() {
        let inst = unsafe { GetModuleHandleW(null()) };
        let cls = wide("RustCordOverlayClass");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: inst,
            hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
            lpszClassName: cls.as_ptr(),
            ..unsafe { std::mem::zeroed() }
        };
        unsafe { RegisterClassExW(&wc) };
        let title = wide("RustCord Overlay");
        let hwnd = unsafe {
            CreateWindowExW(
                BASE_EX_STYLE | WS_EX_TRANSPARENT,
                cls.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                20,
                20,
                1,
                1,
                null_mut(),
                null_mut(),
                inst,
                null(),
            )
        };
        if hwnd.is_null() {
            return;
        }
        HWND_CELL.store(hwnd as isize, Ordering::Release);
        poke();
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        HWND_CELL.store(0, Ordering::Release);
    }

    fn apply_surface(hwnd: HWND, s: Surface) {
        let unlocked = s.unlocked;
        let hitboxes = s.hitboxes;
        let cur_ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 };
        let want_ex = if unlocked { BASE_EX_STYLE } else { BASE_EX_STYLE | WS_EX_TRANSPARENT };
        if cur_ex != want_ex {
            unsafe { SetWindowLongW(hwnd, GWL_EXSTYLE, want_ex as i32) };
        }
        let (x, y) = clamp_to_screen(s.x, s.y, s.width, s.height);
        unsafe {
            let screen_dc = GetDC(null_mut());
            let mem_dc = CreateCompatibleDC(screen_dc);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: s.width,
                    biHeight: -s.height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                },
                ..std::mem::zeroed()
            };
            let mut bits: *mut core::ffi::c_void = null_mut();
            let dib = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if !dib.is_null() && !bits.is_null() {
                let len = (s.width * s.height * 4) as usize;
                if s.bgra.len() >= len {
                    std::ptr::copy_nonoverlapping(s.bgra.as_ptr(), bits as *mut u8, len);
                }
                let old = SelectObject(mem_dc, dib);
                let dst = POINT { x, y };
                let size = SIZE { cx: s.width, cy: s.height };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                UpdateLayeredWindow(hwnd, screen_dc, &dst, &size, mem_dc, &src, 0, &blend, ULW_ALPHA);
                SelectObject(mem_dc, old);
                DeleteObject(dib);
            }
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);
        }
        let was_visible = STATE.with(|st| {
            let mut st = st.borrow_mut();
            let prev = st.visible;
            st.visible = true;
            st.unlocked = unlocked;
            st.hitboxes = hitboxes;
            prev
        });
        if !was_visible {
            unsafe {
                ShowWindow(hwnd, SW_SHOWNA);
                SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
        }
    }

    fn clamp_to_screen(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(w + 1);
        let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(h + 1);
        (x.clamp(0, sw - w), y.clamp(0, sh - h))
    }

    fn hit_at(hitboxes: &[Hitbox], x: i32, y: i32) -> Option<usize> {
        hitboxes.iter().position(|b| x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h)
    }

    fn hotkey_pressed() -> bool {
        let vk = HOTKEY_VK.load(Ordering::Acquire);
        if vk == 0 {
            let shift = crate::hotkey::pressed(0xa0) || crate::hotkey::pressed(0xa1);
            shift && crate::hotkey::pressed(0xc0)
        } else {
            crate::hotkey::pressed(vk)
        }
    }

    fn sync_commands(hwnd: HWND) {
        let cmds: Vec<Cmd> = CMD_RX
            .get()
            .and_then(|m| m.lock().ok())
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        let mut latest: Option<Cmd> = None;
        for c in cmds {
            latest = Some(c);
        }
        match latest {
            Some(Cmd::Show(s)) => apply_surface(hwnd, s),
            Some(Cmd::Hide) => {
                STATE.with(|st| {
                    let mut st = st.borrow_mut();
                    st.visible = false;
                    st.hover = None;
                    st.drag.active = false;
                });
                unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            None => {}
        }
        let want_timer = HOTKEY_ACTIVE.load(Ordering::Acquire);
        STATE.with(|st| {
            let mut st = st.borrow_mut();
            if want_timer && !st.timer_on {
                st.timer_on = true;
                unsafe { SetTimer(hwnd, WM_HOTKEY_POLL, 25, None) };
            } else if !want_timer && st.timer_on {
                st.timer_on = false;
                st.hotkey_down = false;
                unsafe { KillTimer(hwnd, WM_HOTKEY_POLL) };
            }
        });
    }

    unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_SYNC => {
                sync_commands(hwnd);
                0
            }
            WM_TIMER if wp == WM_HOTKEY_POLL => {
                let down = HOTKEY_ACTIVE.load(Ordering::Acquire) && hotkey_pressed();
                let mut toggle_to: Option<bool> = None;
                let mut ensure_top = false;
                STATE.with(|st| {
                    let mut st = st.borrow_mut();
                    if down && !st.hotkey_down {
                        st.unlocked = !st.unlocked;
                        toggle_to = Some(st.unlocked);
                    }
                    st.hotkey_down = down;
                    if st.visible {
                        st.topmost_ticks = st.topmost_ticks.wrapping_add(1);
                        if st.topmost_ticks.is_multiple_of(60) {
                            ensure_top = true;
                        }
                    }
                });
                if let Some(unlocked) = toggle_to {
                    let want_ex = if unlocked { BASE_EX_STYLE } else { BASE_EX_STYLE | WS_EX_TRANSPARENT };
                    unsafe { SetWindowLongW(hwnd, GWL_EXSTYLE, want_ex as i32) };
                    emit(OverlayAction::SetUnlocked(unlocked));
                }
                if ensure_top {
                    unsafe {
                        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
                    }
                }
                0
            }
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_SETCURSOR => {
                let hand = STATE.with(|st| st.borrow().hover.is_some());
                let cur = unsafe { LoadCursorW(null_mut(), if hand { IDC_HAND } else { IDC_SIZEALL }) };
                unsafe { SetCursor(cur) };
                1
            }
            WM_MOUSEMOVE => {
                let lx = (lp & 0xffff) as i16 as i32;
                let ly = ((lp >> 16) & 0xffff) as i16 as i32;
                let dragging = STATE.with(|st| st.borrow().drag.active);
                if dragging {
                    let mut cur = POINT { x: 0, y: 0 };
                    unsafe { GetCursorPos(&mut cur) };
                    let pos = STATE.with(|st| {
                        let st = st.borrow();
                        let nx = st.drag.start_win.0 + (cur.x - st.drag.start_cursor.0);
                        let ny = st.drag.start_win.1 + (cur.y - st.drag.start_cursor.1);
                        clamp_to_screen(nx, ny, st.drag.win_size.0, st.drag.win_size.1)
                    });
                    unsafe { SetWindowPos(hwnd, null_mut(), pos.0, pos.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
                    return 0;
                }
                let hover_change = STATE.with(|st| {
                    let mut st = st.borrow_mut();
                    let hit = if st.unlocked { hit_at(&st.hitboxes, lx, ly) } else { None };
                    if hit != st.hover {
                        st.hover = hit;
                        Some(hit)
                    } else {
                        None
                    }
                });
                if let Some(h) = hover_change {
                    emit(OverlayAction::Hover(h));
                }
                0
            }
            WM_LBUTTONDOWN => {
                let lx = (lp & 0xffff) as i16 as i32;
                let ly = ((lp >> 16) & 0xffff) as i16 as i32;
                let hit_act = STATE.with(|st| {
                    let st = st.borrow();
                    hit_at(&st.hitboxes, lx, ly).map(|i| st.hitboxes[i].action)
                });
                if let Some(action) = hit_act {
                    emit(match action {
                        HitAction::ToggleMute => OverlayAction::ToggleMute,
                        HitAction::ToggleDeafen => OverlayAction::ToggleDeafen,
                        HitAction::Disconnect => OverlayAction::Disconnect,
                        HitAction::WatchStream(id) => OverlayAction::WatchStream(discord::model::Id(id)),
                    });
                } else if STATE.with(|st| st.borrow().unlocked) {
                    let mut cur = POINT { x: 0, y: 0 };
                    let mut wr: RECT = unsafe { std::mem::zeroed() };
                    unsafe {
                        GetCursorPos(&mut cur);
                        GetWindowRect(hwnd, &mut wr);
                        SetCapture(hwnd);
                    }
                    STATE.with(|st| {
                        st.borrow_mut().drag = Drag {
                            active: true,
                            start_cursor: (cur.x, cur.y),
                            start_win: (wr.left, wr.top),
                            win_size: ((wr.right - wr.left).max(1), (wr.bottom - wr.top).max(1)),
                        };
                    });
                }
                0
            }
            WM_LBUTTONUP => {
                let moved = STATE.with(|st| {
                    let mut st = st.borrow_mut();
                    if st.drag.active {
                        st.drag.active = false;
                        let mut wr: RECT = unsafe { std::mem::zeroed() };
                        unsafe {
                            ReleaseCapture();
                            GetWindowRect(hwnd, &mut wr);
                        }
                        Some((wr.left, wr.top))
                    } else {
                        None
                    }
                });
                if let Some((x, y)) = moved {
                    emit(OverlayAction::Moved(x, y));
                }
                0
            }
            WM_CLOSE => {
                STATE.with(|st| {
                    let mut st = st.borrow_mut();
                    if st.timer_on {
                        st.timer_on = false;
                        unsafe { KillTimer(hwnd, WM_HOTKEY_POLL) };
                    }
                });
                unsafe { DestroyWindow(hwnd) };
                0
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_label_uses_shift_tilde_by_default() {
        assert_eq!(shortcut_label(0), "SHIFT + `");
        assert_eq!(shortcut_label(0x78), "F9");
    }

    #[cfg(windows)]
    #[test]
    fn overlay_renders_transparent_bgra_with_hitboxes() {
        let ctx = egui::Context::default();
        crate::style::install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let key = RenderKey {
            rows: vec![
                RowKey { id: 1, name: "Alice".into(), avatar: None, speaking: true, muted: false, deafened: false, streaming: true, is_me: false },
                RowKey { id: 2, name: "Bob".into(), avatar: None, speaking: false, muted: true, deafened: false, streaming: false, is_me: true },
            ],
            extra: 1,
            unlocked: true,
            self_muted: false,
            self_deaf: false,
            hover: None,
            key_label: shortcut_label(0),
            ppp_bits: 1.0_f32.to_bits(),
            pos: (20, 20),
            avatar_gen: 0,
        };
        let avatars = HashMap::new();
        let (bgra, w, h, hitboxes) = render_overlay(&ctx, &key, &avatars, 1.0).expect("overlay surface");
        assert!(w > 200 && h > 100);
        assert_eq!(bgra.len(), (w * h * 4) as usize);
        // Corner pixel stays transparent (per-pixel alpha).
        assert_eq!(bgra[3], 0);
        // 3 header controls + 1 LIVE watch hitbox.
        assert_eq!(hitboxes.len(), 4);
    }
}
