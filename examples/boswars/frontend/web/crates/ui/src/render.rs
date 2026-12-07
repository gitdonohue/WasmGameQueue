// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! Isometric canvas renderer. The whole battlefield is drawn from typed game-view data with
//! procedural geometry; there are no image assets to download.

use std::collections::{BTreeSet, HashMap};

use boswars_model::{BuildingDef, GameView, UnitView};
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

pub const TILE_W: f64 = 64.0;
pub const TILE_H: f64 = 32.0;

const PLAYER: u32 = 0;
const ENEMY: u32 = 1;

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
}

const SPREAD_SMOOTHING_MS: f64 = 90.0;

/// Eases the per-unit offsets that separate units sharing a tile.
#[derive(Default)]
pub struct UnitSpread {
    offsets: HashMap<u32, (f64, f64)>,
    last_time: f64,
}

impl UnitSpread {
    pub fn update(
        &mut self,
        view: &GameView,
        previous: Option<&GameView>,
        alpha: f64,
        time: f64,
    ) {
        let alpha = alpha.clamp(0.0, 1.0);
        let units: Vec<(u32, (f64, f64))> = view
            .units
            .iter()
            .map(|u| {
                let tile = if alpha < 1.0 {
                    previous
                        .and_then(|prev| prev.units.iter().find(|p| p.id == u.id))
                        .map(|p| (p.x + (u.x - p.x) * alpha, p.y + (u.y - p.y) * alpha))
                        .unwrap_or((u.x, u.y))
                } else {
                    (u.x, u.y)
                };
                (u.id, tile)
            })
            .collect();
        let ids: Vec<u32> = units.iter().map(|(id, _)| *id).collect();
        let tiles: Vec<(f64, f64)> = units.iter().map(|(_, tile)| *tile).collect();
        let targets = spread_offsets(&ids, &tiles);
        let blend = if self.last_time <= 0.0 || self.offsets.is_empty() {
            1.0
        } else {
            1.0 - (-(time - self.last_time).max(0.0) / SPREAD_SMOOTHING_MS).exp()
        };
        let mut offsets = HashMap::with_capacity(units.len());
        for ((id, _), target) in units.iter().zip(targets) {
            let current = self.offsets.get(id).copied().unwrap_or((0.0, 0.0));
            offsets.insert(
                *id,
                (
                    current.0 + (target.0 - current.0) * blend,
                    current.1 + (target.1 - current.1) * blend,
                ),
            );
        }
        self.offsets = offsets;
        self.last_time = time;
    }

    pub fn offset(&self, id: u32) -> (f64, f64) {
        self.offsets.get(&id).copied().unwrap_or((0.0, 0.0))
    }
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: 1.1,
        }
    }
}

pub struct TerrainCache {
    pub canvas: HtmlCanvasElement,
    pub min_x: f64,
    pub min_y: f64,
    pub map_width: u32,
    pub map_height: u32,
    pub epoch: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DragBox {
    pub start: (f64, f64),
    pub current: (f64, f64),
}

pub struct RenderInput<'a> {
    pub view: &'a GameView,
    pub previous: Option<&'a GameView>,
    pub alpha: f64,
    pub spread: &'a UnitSpread,
    pub selection: &'a BTreeSet<u32>,
    pub camera: Camera,
    pub hover_tile: Option<(u32, u32)>,
    pub build_kind: Option<&'a str>,
    pub drag: Option<DragBox>,
    pub canvas_width: f64,
    pub canvas_height: f64,
}

pub fn tile_point(x: f64, y: f64) -> (f64, f64) {
    ((x - y) * TILE_W / 2.0, (x + y) * TILE_H / 2.0)
}

pub fn tile_center(x: u32, y: u32) -> (f64, f64) {
    tile_point(x as f64 + 0.5, y as f64 + 0.5)
}

pub fn screen_from_world(camera: Camera, canvas_w: f64, canvas_h: f64, world: (f64, f64)) -> (f64, f64) {
    (
        canvas_w / 2.0 + (world.0 - camera.x) * camera.zoom,
        canvas_h / 2.0 + (world.1 - camera.y) * camera.zoom,
    )
}

pub fn world_from_screen(camera: Camera, canvas_w: f64, canvas_h: f64, screen: (f64, f64)) -> (f64, f64) {
    (
        camera.x + (screen.0 - canvas_w / 2.0) / camera.zoom,
        camera.y + (screen.1 - canvas_h / 2.0) / camera.zoom,
    )
}

/// Fractional tile coordinates under a canvas point.
pub fn tile_from_screen(camera: Camera, canvas_w: f64, canvas_h: f64, screen: (f64, f64)) -> (f64, f64) {
    let (wx, wy) = world_from_screen(camera, canvas_w, canvas_h, screen);
    let u = wx / (TILE_W / 2.0);
    let v = wy / (TILE_H / 2.0);
    ((u + v) / 2.0, (v - u) / 2.0)
}

pub fn center_camera_on_tile(camera: &mut Camera, x: f64, y: f64) {
    let (wx, wy) = tile_point(x, y);
    camera.x = wx;
    camera.y = wy;
}

pub fn ensure_terrain_cache(
    epoch: u64,
    view: &GameView,
    existing: &mut Option<TerrainCache>,
    document: &web_sys::Document,
) -> bool {
    let needs = existing.as_ref().is_none_or(|c| {
        c.epoch != epoch || c.map_width != view.map_width || c.map_height != view.map_height
    });
    if !needs {
        return false;
    }
    let w = view.map_width;
    let h = view.map_height;
    let min_x = -(h as f64) * TILE_W / 2.0 - 2.0;
    let min_y = -2.0;
    let width = ((w + h) as f64 * TILE_W / 2.0 + 4.0).ceil().max(1.0);
    let height = ((w + h) as f64 * TILE_H / 2.0 + 4.0).ceil().max(1.0);
    let canvas = document
        .create_element("canvas")
        .ok()
        .and_then(|e| e.dyn_into::<HtmlCanvasElement>().ok());
    let Some(canvas) = canvas else {
        return false;
    };
    canvas.set_width(width as u32);
    canvas.set_height(height as u32);
    let ctx = canvas
        .get_context("2d")
        .ok()
        .flatten()
        .and_then(|c| c.dyn_into::<CanvasRenderingContext2d>().ok());
    let Some(ctx) = ctx else {
        return false;
    };
    ctx.set_transform(1.0, 0.0, 0.0, 1.0, -min_x, -min_y).ok();
    for y in 0..h {
        for x in 0..w {
            let tile = view.tiles.get((y * w + x) as usize);
            let terrain = tile.map(|t| t.terrain).unwrap_or(0);
            draw_terrain_tile(&ctx, x, y, terrain, view);
        }
    }
    *existing = Some(TerrainCache {
        canvas,
        min_x,
        min_y,
        map_width: w,
        map_height: h,
        epoch,
    });
    true
}

fn draw_terrain_tile(ctx: &CanvasRenderingContext2d, x: u32, y: u32, terrain: u32, _view: &GameView) {
    let (cx, cy) = tile_center(x, y);
    let variant = ((x as i32 * 7 + y as i32 * 13).rem_euclid(6)) as u32;
    let color = match terrain {
        1 => match variant {
            0 => "#7d6847",
            1 => "#836e4b",
            _ => "#786344",
        },
        2 => "#3b5c31",
        3 => match variant {
            0 => "#2d5870",
            1 => "#32617a",
            _ => "#285269",
        },
        4 => "#5e6158",
        _ => match variant {
            0 => "#4b6638",
            1 => "#506c3a",
            2 => "#476234",
            _ => "#4d6939",
        },
    };
    diamond(ctx, cx, cy, color);

    // Subtle top-left light for the isometric feel.
    ctx.set_fill_style_str("rgba(255,255,255,0.025)");
    ctx.begin_path();
    ctx.move_to(cx, cy - TILE_H / 2.0);
    ctx.line_to(cx + TILE_W / 2.0, cy);
    ctx.line_to(cx, cy);
    ctx.close_path();
    ctx.fill();

    match terrain {
        2 => {
            // Forest canopy.
            for (dx, dy, r) in [(-10.0, 4.0, 11.0), (8.0, 0.0, 12.0), (0.0, -9.0, 10.0), (13.0, 10.0, 8.0)] {
                ctx.set_fill_style_str("#244223");
                ctx.begin_path();
                let _ = ctx.arc(cx + dx, cy + dy, r, 0.0, std::f64::consts::TAU);
                ctx.fill();
                ctx.set_fill_style_str("#3d6b34");
                ctx.begin_path();
                let _ = ctx.arc(cx + dx - 2.0, cy + dy - 3.0, r * 0.65, 0.0, std::f64::consts::TAU);
                ctx.fill();
            }
        }
        3 => {
            ctx.set_stroke_style_str("rgba(170, 214, 224, 0.24)");
            ctx.set_line_width(1.4);
            for i in 0..3 {
                ctx.begin_path();
                ctx.move_to(cx - 16.0 + i as f64 * 12.0, cy + 2.0);
                ctx.quadratic_curve_to(cx - 8.0 + i as f64 * 12.0, cy - 5.0, cx + 2.0 + i as f64 * 12.0, cy + 1.0);
                ctx.stroke();
            }
        }
        4 => {
            ctx.set_fill_style_str("#777a6d");
            let points = [(cx - 14.0, cy + 2.0), (cx - 4.0, cy - 8.0), (cx + 9.0, cy - 5.0), (cx + 15.0, cy + 4.0), (cx + 2.0, cy + 9.0)];
            ctx.begin_path();
            ctx.move_to(points[0].0, points[0].1);
            for p in points.iter().skip(1) {
                ctx.line_to(p.0, p.1);
            }
            ctx.close_path();
            ctx.fill();
            ctx.set_fill_style_str("#8b8e80");
            ctx.begin_path();
            ctx.move_to(points[1].0, points[1].1);
            ctx.line_to(points[2].0, points[2].1);
            ctx.line_to(cx, cy);
            ctx.close_path();
            ctx.fill();
        }
        _ => {
            if variant == 0 {
                ctx.set_fill_style_str("rgba(30, 40, 22, 0.35)");
                for i in 0..6 {
                    let (sx, sy) = ((i * 11 + x as i32 * 3) as f64 % 32.0 - 16.0, (i * 7 + y as i32 * 5) as f64 % 18.0 - 9.0);
                    ctx.fill_rect(cx + sx, cy + sy, 3.0, 1.5);
                }
            }
        }
    }
    // Grid seam.
    ctx.set_stroke_style_str("rgba(12, 16, 9, 0.22)");
    ctx.set_line_width(0.7);
    diamond_path(ctx, cx, cy);
    ctx.stroke();
}

fn diamond(ctx: &CanvasRenderingContext2d, cx: f64, cy: f64, color: &str) {
    ctx.set_fill_style_str(color);
    diamond_path(ctx, cx, cy);
    ctx.fill();
}

fn diamond_path(ctx: &CanvasRenderingContext2d, cx: f64, cy: f64) {
    ctx.begin_path();
    ctx.move_to(cx, cy - TILE_H / 2.0);
    ctx.line_to(cx + TILE_W / 2.0, cy);
    ctx.line_to(cx, cy + TILE_H / 2.0);
    ctx.line_to(cx - TILE_W / 2.0, cy);
    ctx.close_path();
}

fn tile_polygon(ctx: &CanvasRenderingContext2d, x: u32, y: u32) {
    let (cx, cy) = tile_center(x, y);
    diamond_path(ctx, cx, cy);
}

pub fn render(
    ctx: &CanvasRenderingContext2d,
    input: &RenderInput,
    terrain: Option<&TerrainCache>,
) {
    let view = input.view;
    let dpr = (web_sys::window().map(|w| w.device_pixel_ratio()).unwrap_or(1.0)).max(1.0);
    // The backing store is in device pixels, so clear all of it instead of only the CSS-sized
    // viewport; otherwise the last frame stays visible around the edges on HiDPI displays.
    let (buffer_w, buffer_h) = ctx
        .canvas()
        .map(|canvas| (canvas.width() as f64, canvas.height() as f64))
        .unwrap_or((input.canvas_width, input.canvas_height));
    ctx.set_transform(1.0, 0.0, 0.0, 1.0, 0.0, 0.0).ok();
    ctx.set_fill_style_str("#0b0e08");
    ctx.fill_rect(0.0, 0.0, buffer_w, buffer_h);
    ctx.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0).ok();
    ctx.save();
    ctx.translate(input.canvas_width / 2.0, input.canvas_height / 2.0).ok();
    ctx.scale(input.camera.zoom, input.camera.zoom).ok();
    ctx.translate(-input.camera.x, -input.camera.y).ok();

    if let Some(cache) = terrain {
        ctx.draw_image_with_html_canvas_element(&cache.canvas, cache.min_x, cache.min_y).ok();
    }

    draw_fog(ctx, view, input.camera, input.canvas_width, input.canvas_height);
    draw_resources(ctx, view);
    let units = place_units(input);
    draw_harvest_lines(ctx, input, &units);
    draw_entities(ctx, input, &units);
    draw_effects(ctx, view);
    draw_build_ghost(ctx, input, view);
    draw_selection(ctx, input, &units);
    draw_hover(ctx, input);

    ctx.restore();
    ctx.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0).ok();
    if let Some(drag) = input.drag {
        let x = drag.start.0.min(drag.current.0);
        let y = drag.start.1.min(drag.current.1);
        let w = (drag.current.0 - drag.start.0).abs();
        let h = (drag.current.1 - drag.start.1).abs();
        ctx.set_fill_style_str("rgba(232, 191, 76, 0.08)");
        ctx.fill_rect(x, y, w, h);
        ctx.set_stroke_style_str("rgba(232, 191, 76, 0.85)");
        ctx.set_line_width(1.0);
        ctx.stroke_rect(x, y, w, h);
    }
}

fn visible_tile_range(camera: Camera, canvas_w: f64, canvas_h: f64, view: &GameView) -> (u32, u32, u32, u32) {
    // The isometric transform rotates the screen rectangle into a diamond in tile space, so all
    // four screen corners are needed to bound the tiles that can be on screen.
    let corners = [
        tile_from_screen(camera, canvas_w, canvas_h, (0.0, 0.0)),
        tile_from_screen(camera, canvas_w, canvas_h, (canvas_w, 0.0)),
        tile_from_screen(camera, canvas_w, canvas_h, (0.0, canvas_h)),
        tile_from_screen(camera, canvas_w, canvas_h, (canvas_w, canvas_h)),
    ];
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for (x, y) in corners {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    let min_x = min_x.floor().max(0.0) as u32;
    let max_x = max_x.ceil().min(view.map_width as f64) as u32;
    let min_y = min_y.floor().max(0.0) as u32;
    let max_y = max_y.ceil().min(view.map_height as f64) as u32;
    (min_x, max_x.saturating_add(2), min_y, max_y.saturating_add(2))
}

fn draw_fog(ctx: &CanvasRenderingContext2d, view: &GameView, camera: Camera, cw: f64, ch: f64) {
    let (min_x, max_x, min_y, max_y) = visible_tile_range(camera, cw, ch, view);
    for y in min_y..max_y.min(view.map_height) {
        for x in min_x..max_x.min(view.map_width) {
            let Some(tile) = view.tiles.get((y * view.map_width + x) as usize) else { continue };
            if !tile.explored {
                tile_polygon(ctx, x, y);
                ctx.set_fill_style_str("rgba(5, 7, 4, 0.94)");
                ctx.fill();
            } else if !tile.visible {
                tile_polygon(ctx, x, y);
                ctx.set_fill_style_str("rgba(5, 7, 4, 0.46)");
                ctx.fill();
            }
        }
    }
}

fn draw_resources(ctx: &CanvasRenderingContext2d, view: &GameView) {
    for r in &view.resources {
        let (cx, cy) = tile_center(r.x, r.y);
        if r.kind == "gold" {
            ctx.set_fill_style_str("rgba(0,0,0,0.35)");
            ctx.begin_path();
            let _ = ctx.ellipse(cx, cy + 5.0, 17.0, 8.0, 0.0, 0.0, std::f64::consts::TAU);
            ctx.fill();
            let ratio = (r.amount as f64 / r.max_amount.max(1) as f64).clamp(0.25, 1.0);
            for (dx, dy, s) in [(-7.0, 1.0, 6.0), (2.0, -4.0, 7.0), (9.0, 3.0, 5.0), (-1.0, 5.0, 5.0)] {
                ctx.set_fill_style_str("#6d5523");
                mountain(ctx, cx + dx, cy + dy, s * ratio);
                ctx.set_fill_style_str("#e8bf4c");
                mountain(ctx, cx + dx - 1.0, cy + dy - 1.0, s * 0.58 * ratio);
            }
        } else {
            ctx.set_fill_style_str("#15201c");
            ctx.begin_path();
            let _ = ctx.ellipse(cx, cy + 3.0, 19.0, 9.0, 0.0, 0.0, std::f64::consts::TAU);
            ctx.fill();
            ctx.set_fill_style_str("#2f5b4b");
            ctx.begin_path();
            let _ = ctx.ellipse(cx - 2.0, cy + 1.0, 13.0, 6.0, 0.0, 0.0, std::f64::consts::TAU);
            ctx.fill();
            if r.has_derrick {
                ctx.set_fill_style_str("#7a7d68");
                ctx.fill_rect(cx - 2.0, cy - 17.0, 4.0, 16.0);
            } else {
                ctx.set_fill_style_str("#73b7a1");
                for i in 0..3 {
                    ctx.begin_path();
                    let _ = ctx.arc(cx - 6.0 + i as f64 * 6.0, cy - 2.0 - (i % 2) as f64 * 3.0, 2.0, 0.0, std::f64::consts::TAU);
                    ctx.fill();
                }
            }
        }
    }
}

fn mountain(ctx: &CanvasRenderingContext2d, x: f64, y: f64, s: f64) {
    ctx.begin_path();
    ctx.move_to(x - s, y + s * 0.7);
    ctx.line_to(x, y - s);
    ctx.line_to(x + s, y + s * 0.7);
    ctx.close_path();
    ctx.fill();
}

struct PlacedUnit<'a> {
    unit: &'a UnitView,
    tile: (f64, f64),
    screen: (f64, f64),
    depth: f64,
}

/// Screen positions of units including the eased same-tile spread used when drawing them.
pub fn unit_screen_positions<'a>(
    spread: &UnitSpread,
    camera: Camera,
    canvas_w: f64,
    canvas_h: f64,
    view: &'a GameView,
) -> Vec<(&'a UnitView, (f64, f64))> {
    view.units
        .iter()
        .map(|unit| {
            let (wx, wy) = tile_point(unit.x, unit.y);
            let (dx, dy) = spread.offset(unit.id);
            (
                unit,
                screen_from_world(camera, canvas_w, canvas_h, (wx + dx, wy + dy)),
            )
        })
        .collect()
}

/// Offsets (in world pixels) that keep units sharing a tile from hiding each other.
fn spread_offsets(ids: &[u32], tiles: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut offsets = vec![(0.0, 0.0); tiles.len()];
    let mut cells: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (index, tile) in tiles.iter().enumerate() {
        let cell = (tile.0.floor() as i64, tile.1.floor() as i64);
        cells.entry(cell).or_default().push(index);
    }
    for members in cells.values_mut() {
        if members.len() < 2 {
            continue;
        }
        members.sort_by_key(|&index| ids[index]);
        let count = members.len() as f64;
        let radius = 18.0 + (count - 2.0).max(0.0) * 1.5;
        for (slot, &index) in members.iter().enumerate() {
            let angle = std::f64::consts::TAU * slot as f64 / count;
            offsets[index] = (angle.cos() * radius, angle.sin() * radius * 0.75);
        }
    }
    offsets
}

/// Builds the per-frame unit layout, spreading units that share a tile so stacked units stay
/// distinguishable.
fn place_units<'a>(input: &RenderInput<'a>) -> Vec<PlacedUnit<'a>> {
    let alpha = input.alpha.clamp(0.0, 1.0);
    let mut placed: Vec<PlacedUnit<'_>> = Vec::with_capacity(input.view.units.len());
    for u in &input.view.units {
        let tile = if alpha < 1.0 {
            input
                .previous
                .and_then(|prev| prev.units.iter().find(|p| p.id == u.id))
                .map(|p| (p.x + (u.x - p.x) * alpha, p.y + (u.y - p.y) * alpha))
                .unwrap_or((u.x, u.y))
        } else {
            (u.x, u.y)
        };
        let (screen_x, screen_y) = tile_point(tile.0, tile.1);
        let (dx, dy) = input.spread.offset(u.id);
        placed.push(PlacedUnit {
            unit: u,
            tile,
            screen: (screen_x + dx, screen_y + dy),
            depth: tile.0 + tile.1,
        });
    }
    placed
}

fn draw_harvest_lines(ctx: &CanvasRenderingContext2d, input: &RenderInput, units: &[PlacedUnit]) {
    for placed in units {
        let unit = placed.unit;
        if unit.state != "harvesting" {
            continue;
        }
        let kind = if unit.carrying_kind == "oil" { "oil" } else { "gold" };
        let target = input
            .view
            .resources
            .iter()
            .filter(|r| r.kind == kind)
            .min_by(|a, b| {
                let da = distance_squared(a.x as f64, a.y as f64, placed.tile.0, placed.tile.1);
                let db = distance_squared(b.x as f64, b.y as f64, placed.tile.0, placed.tile.1);
                da.total_cmp(&db)
            });
        let Some(target) = target else { continue };
        let (rx, ry) = tile_center(target.x, target.y);
        ctx.set_stroke_style_str("rgba(12, 10, 4, 0.45)");
        ctx.set_line_width(3.0);
        dashed_line(ctx, placed.screen, (rx, ry));
        ctx.set_stroke_style_str(if kind == "oil" {
            "rgba(115, 183, 161, 0.65)"
        } else {
            "rgba(232, 191, 76, 0.65)"
        });
        ctx.set_line_width(1.3);
        dashed_line(ctx, placed.screen, (rx, ry));
    }
}

fn dashed_line(ctx: &CanvasRenderingContext2d, from: (f64, f64), to: (f64, f64)) {
    let (x1, y1) = from;
    let (x2, y2) = to;
    let length = (x2 - x1).hypot(y2 - y1);
    if length < 0.01 {
        return;
    }
    let (ux, uy) = ((x2 - x1) / length, (y2 - y1) / length);
    let (dash, gap) = (7.0, 5.0);
    ctx.begin_path();
    let mut offset = 0.0;
    while offset < length {
        let end = (offset + dash).min(length);
        ctx.move_to(x1 + ux * offset, y1 + uy * offset);
        ctx.line_to(x1 + ux * end, y1 + uy * end);
        offset += dash + gap;
    }
    ctx.stroke();
}

fn distance_squared(x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    let dx = x1 - x2;
    let dy = y1 - y2;
    dx * dx + dy * dy
}

fn draw_entities(ctx: &CanvasRenderingContext2d, input: &RenderInput, units: &[PlacedUnit]) {
    let view = input.view;

    let mut buildings: Vec<(f64, &boswars_model::BuildingView)> = view
        .buildings
        .iter()
        .map(|b| (b.x as f64 + b.y as f64 + b.width as f64 + b.height as f64, b))
        .collect();
    buildings.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));

    let mut draw_order: Vec<DrawItem> = Vec::new();
    for (depth, b) in buildings {
        draw_order.push(DrawItem::Building(depth, b));
    }
    for placed in units {
        draw_order.push(DrawItem::Unit(placed.depth + 0.1, placed.unit, placed.screen));
    }
    draw_order.sort_by(|a, b| {
        a.depth().total_cmp(&b.depth()).then_with(|| a.id().cmp(&b.id()))
    });

    for item in draw_order {
        match item {
            DrawItem::Building(_, b) => draw_building(ctx, input, b),
            DrawItem::Unit(_, u, screen) => draw_unit(ctx, input, u, screen),
        }
    }
}

enum DrawItem<'a> {
    Building(f64, &'a boswars_model::BuildingView),
    Unit(f64, &'a UnitView, (f64, f64)),
}

impl DrawItem<'_> {
    fn depth(&self) -> f64 {
        match self {
            Self::Building(d, _) | Self::Unit(d, _, _) => *d,
        }
    }
    fn id(&self) -> u32 {
        match self {
            Self::Building(_, b) => b.id,
            Self::Unit(_, u, _) => u.id,
        }
    }
}

fn team(owner: u32) -> (&'static str, &'static str, &'static str) {
    if owner == PLAYER {
        ("#82b9df", "#4f86ad", "#29485f")
    } else if owner == ENEMY {
        ("#e89080", "#b55a4c", "#5b2a24")
    } else {
        ("#c7c4a8", "#8d8a70", "#4e4b39")
    }
}

fn shadow(ctx: &CanvasRenderingContext2d, cx: f64, cy: f64, rx: f64, ry: f64) {
    ctx.set_fill_style_str("rgba(0,0,0,0.34)");
    ctx.begin_path();
    let _ = ctx.ellipse(cx, cy + 6.0, rx, ry, 0.0, 0.0, std::f64::consts::TAU);
    ctx.fill();
}

fn draw_unit(ctx: &CanvasRenderingContext2d, input: &RenderInput, u: &UnitView, screen: (f64, f64)) {
    let (wx, wy) = screen;
    let (_, _, dark) = team(u.owner);
    let selected = input.selection.contains(&u.id);
    shadow(ctx, wx, wy, 15.0, 6.0);
    let bob = ((u.x * 10.0 + u.y * 10.0) as i64 % 3) as f64;
    let base_y = wy - bob;
    match u.kind.as_str() {
        "worker" => {
            ctx.set_fill_style_str(dark);
            ctx.fill_rect(wx - 11.0, base_y - 10.0, 22.0, 12.0);
            ctx.set_fill_style_str(if u.owner == PLAYER { "#e0b34b" } else { "#b85e4a" });
            ctx.fill_rect(wx - 7.0, base_y - 17.0, 11.0, 8.0);
            ctx.set_fill_style_str("#20261c");
            ctx.begin_path();
            let _ = ctx.arc(wx - 7.0, base_y + 3.0, 3.0, 0.0, std::f64::consts::TAU);
            let _ = ctx.arc(wx + 7.0, base_y + 3.0, 3.0, 0.0, std::f64::consts::TAU);
            ctx.fill();
            ctx.set_stroke_style_str("#9a8b63");
            ctx.set_line_width(2.0);
            ctx.begin_path();
            ctx.move_to(wx + 8.0, base_y - 14.0);
            ctx.line_to(wx + 14.0, base_y - 24.0);
            ctx.stroke();
            if u.carrying > 0 {
                ctx.set_fill_style_str("#e8bf4c");
                ctx.begin_path();
                let _ = ctx.arc(wx + 12.0, base_y - 8.0, 3.0, 0.0, std::f64::consts::TAU);
                ctx.fill();
            }
        }
        "soldier" => {
            ctx.set_fill_style_str(dark);
            ctx.fill_rect(wx - 5.0, base_y - 9.0, 10.0, 12.0);
            ctx.set_fill_style_str(team(u.owner).0);
            ctx.begin_path();
            let _ = ctx.arc(wx, base_y - 15.0, 6.0, 0.0, std::f64::consts::TAU);
            ctx.fill();
            ctx.set_stroke_style_str("#1a1e15");
            ctx.set_line_width(2.0);
            ctx.begin_path();
            ctx.move_to(wx + 4.0, base_y - 12.0);
            ctx.line_to(wx + 15.0, base_y - 19.0);
            ctx.stroke();
            ctx.set_fill_style_str("#c8b98b");
            ctx.fill_rect(wx - 6.0, base_y - 21.0, 12.0, 3.0);
        }
        "tank" | "mammoth" => {
            let scale = if u.kind == "mammoth" { 1.35 } else { 1.0 };
            ctx.save();
            ctx.translate(wx, base_y).ok();
            ctx.scale(scale, scale).ok();
            ctx.set_fill_style_str("#252b20");
            ctx.fill_rect(-16.0, -7.0, 32.0, 13.0);
            ctx.set_fill_style_str(team(u.owner).1);
            ctx.fill_rect(-13.0, -10.0, 26.0, 10.0);
            ctx.set_fill_style_str(team(u.owner).0);
            ctx.begin_path();
            let _ = ctx.arc(0.0, -9.0, 8.0, 0.0, std::f64::consts::TAU);
            ctx.fill();
            ctx.set_stroke_style_str("#181c14");
            ctx.set_line_width(3.0);
            ctx.begin_path();
            ctx.move_to(3.0, -11.0);
            ctx.line_to(20.0, -16.0);
            ctx.stroke();
            if u.kind == "mammoth" {
                ctx.begin_path();
                ctx.move_to(-2.0, -11.0);
                ctx.line_to(-18.0, -16.0);
                ctx.stroke();
            }
            ctx.set_fill_style_str("#171b13");
            for i in 0..4 {
                ctx.fill_rect(-16.0 + i as f64 * 9.0, 2.0, 7.0, 3.0);
            }
            ctx.restore();
        }
        _ => {
            ctx.set_fill_style_str(team(u.owner).1);
            ctx.begin_path();
            let _ = ctx.arc(wx, base_y - 5.0, 9.0, 0.0, std::f64::consts::TAU);
            ctx.fill();
        }
    }
    if selected {
        ctx.set_stroke_style_str("#f4d879");
        ctx.set_line_width(1.6);
        ctx.begin_path();
        let _ = ctx.ellipse(wx, wy + 2.0, 20.0, 10.0, 0.0, 0.0, std::f64::consts::TAU);
        ctx.stroke();
    }
    if u.hp < u.max_hp || selected {
        health_bar(ctx, wx - 16.0, base_y - 28.0, 32.0, u.hp, u.max_hp, u.owner == ENEMY);
    }
    let _ = input;
}

fn draw_building(ctx: &CanvasRenderingContext2d, input: &RenderInput, b: &boswars_model::BuildingView) {
    let (cx, cy) = tile_point(b.x as f64 + b.width as f64 / 2.0, b.y as f64 + b.height as f64 / 2.0);
    let selected = input.selection.contains(&b.id);
    let (light, mid, dark) = team(b.owner);
    let def = input
        .view
        .building_types
        .iter()
        .find(|d| d.id == b.kind);
    shadow(ctx, cx, cy + b.width as f64 * 3.0, b.width as f64 * 15.0, 8.0 + b.height as f64 * 2.0);
    let h = match b.kind.as_str() {
        "hq" => 38.0,
        "factory" => 34.0,
        "barracks" => 26.0,
        "depot" => 22.0,
        "derrick" => 40.0,
        _ => 16.0,
    };
    if !b.complete {
        ctx.set_stroke_style_str("rgba(232, 191, 76, 0.8)");
        ctx.set_line_width(1.5);
        ctx.set_fill_style_str("rgba(232, 191, 76, 0.08)");
        for ty in b.y..b.y + b.height {
            for tx in b.x..b.x + b.width {
                tile_polygon(ctx, tx, ty);
                ctx.fill();
                ctx.stroke();
            }
        }
        ctx.set_fill_style_str("#31382a");
        ctx.fill_rect(cx - 16.0, cy + 2.0, 32.0, 12.0);
        health_bar(ctx, cx - 18.0, cy - 8.0, 36.0, b.hp, b.max_hp, b.owner == ENEMY);
        ctx.set_fill_style_str("#e8bf4c");
        ctx.fill_rect(cx - 16.0, cy + 6.0, 32.0 * b.construction_progress as f64 / 100.0, 2.0);
        return;
    }
    match b.kind.as_str() {
        "hq" => {
            iso_box(ctx, cx, cy, 30.0, 20.0, h, mid, dark, light);
            ctx.set_fill_style_str("#2c3325");
            ctx.fill_rect(cx - 9.0, cy - h - 2.0, 18.0, 12.0);
            ctx.set_fill_style_str(light);
            ctx.fill_rect(cx - 2.0, cy - h - 38.0, 3.0, 30.0);
            ctx.begin_path();
            ctx.move_to(cx + 1.0, cy - h - 38.0);
            ctx.line_to(cx + 19.0, cy - h - 33.0);
            ctx.line_to(cx + 1.0, cy - h - 28.0);
            ctx.close_path();
            ctx.fill();
        }
        "barracks" => {
            iso_box(ctx, cx, cy, 26.0, 16.0, h, mid, dark, light);
            ctx.set_fill_style_str("#3e4933");
            ctx.begin_path();
            ctx.move_to(cx - 22.0, cy - h + 2.0);
            ctx.line_to(cx, cy - h - 16.0);
            ctx.line_to(cx + 22.0, cy - h + 2.0);
            ctx.line_to(cx, cy - h + 14.0);
            ctx.close_path();
            ctx.fill();
        }
        "factory" => {
            iso_box(ctx, cx, cy, 30.0, 18.0, h, mid, dark, light);
            ctx.set_fill_style_str("#4b4a39");
            ctx.fill_rect(cx + 9.0, cy - h - 24.0, 7.0, 24.0);
            ctx.set_fill_style_str("#7d7760");
            ctx.fill_rect(cx + 8.0, cy - h - 27.0, 9.0, 4.0);
            ctx.set_fill_style_str("#31362a");
            ctx.fill_rect(cx - 18.0, cy - 4.0, 16.0, 9.0);
        }
        "depot" => {
            iso_box(ctx, cx, cy, 25.0, 15.0, h, mid, dark, light);
            ctx.set_fill_style_str("#8a774c");
            ctx.fill_rect(cx - 15.0, cy - 8.0, 11.0, 9.0);
            ctx.fill_rect(cx + 2.0, cy - 12.0, 12.0, 10.0);
            ctx.set_stroke_style_str("#3d3421");
            ctx.set_line_width(1.0);
            ctx.stroke_rect(cx + 2.0, cy - 12.0, 12.0, 10.0);
        }
        "turret" => {
            ctx.set_fill_style_str(dark);
            ctx.begin_path();
            let _ = ctx.ellipse(cx, cy - 2.0, 17.0, 9.0, 0.0, 0.0, std::f64::consts::TAU);
            ctx.fill();
            ctx.set_fill_style_str(mid);
            ctx.begin_path();
            let _ = ctx.arc(cx, cy - 12.0, 10.0, 0.0, std::f64::consts::TAU);
            ctx.fill();
            ctx.set_stroke_style_str("#1b1f16");
            ctx.set_line_width(3.0);
            ctx.begin_path();
            ctx.move_to(cx + 2.0, cy - 14.0);
            ctx.line_to(cx + 22.0, cy - 22.0);
            ctx.stroke();
            ctx.set_fill_style_str(light);
            ctx.begin_path();
            let _ = ctx.arc(cx, cy - 12.0, 4.0, 0.0, std::f64::consts::TAU);
            ctx.fill();
        }
        "derrick" => {
            ctx.set_fill_style_str(dark);
            ctx.fill_rect(cx - 13.0, cy - 3.0, 26.0, 9.0);
            ctx.set_stroke_style_str("#8b8d75");
            ctx.set_line_width(2.0);
            for i in 0..4 {
                ctx.begin_path();
                ctx.move_to(cx - 10.0 + i as f64 * 6.0, cy);
                ctx.line_to(cx - 2.0 + i as f64 * 1.0, cy - 36.0);
                ctx.stroke();
            }
            ctx.set_stroke_style_str("#5f6250");
            ctx.set_line_width(1.0);
            ctx.begin_path();
            ctx.move_to(cx - 8.0, cy - 10.0);
            ctx.line_to(cx + 8.0, cy - 10.0);
            ctx.move_to(cx - 5.0, cy - 20.0);
            ctx.line_to(cx + 5.0, cy - 20.0);
            ctx.stroke();
            ctx.set_fill_style_str("#d7a94a");
            ctx.begin_path();
            let _ = ctx.arc(cx + 1.0, cy - 36.0, 3.0, 0.0, std::f64::consts::TAU);
            ctx.fill();
        }
        _ => {
            iso_box(ctx, cx, cy, 24.0, 14.0, h.max(12.0), mid, dark, light);
        }
    }
    if selected {
        ctx.set_stroke_style_str("#f4d879");
        ctx.set_line_width(1.8);
        for ty in b.y..b.y + b.height {
            for tx in b.x..b.x + b.width {
                tile_polygon(ctx, tx, ty);
                ctx.stroke();
            }
        }
        // Rally line.
        if b.owner == PLAYER && (b.rally_x != b.x || b.rally_y != b.y) {
            let (rx, ry) = tile_point(b.rally_x as f64 + 0.5, b.rally_y as f64 + 0.5);
            ctx.set_stroke_style_str("rgba(244, 216, 121, 0.55)");
            ctx.set_line_width(1.2);
            ctx.begin_path();
            ctx.move_to(cx, cy);
            ctx.line_to(rx, ry);
            ctx.stroke();
            ctx.set_fill_style_str("#f4d879");
            ctx.begin_path();
            let _ = ctx.arc(rx, ry, 3.0, 0.0, std::f64::consts::TAU);
            ctx.fill();
        }
    }
    if b.hp < b.max_hp || selected {
        health_bar(ctx, cx - 24.0, cy - h - 54.0, 48.0, b.hp, b.max_hp, b.owner == ENEMY);
    }
    if !b.train.is_empty() {
        let slot = &b.train[0];
        ctx.set_fill_style_str("rgba(10, 12, 8, 0.75)");
        ctx.fill_rect(cx - 22.0, cy - h - 48.0, 44.0, 4.0);
        ctx.set_fill_style_str("#e8bf4c");
        ctx.fill_rect(cx - 22.0, cy - h - 48.0, 44.0 * slot.progress_percent as f64 / 100.0, 4.0);
        let _ = def;
    }
}

fn iso_box(
    ctx: &CanvasRenderingContext2d,
    cx: f64,
    cy: f64,
    half_w: f64,
    half_h: f64,
    height: f64,
    mid: &str,
    dark: &str,
    light: &str,
) {
    let top = cy - height;
    // Left face.
    ctx.set_fill_style_str(dark);
    ctx.begin_path();
    ctx.move_to(cx - half_w, top);
    ctx.line_to(cx, top + half_h);
    ctx.line_to(cx, top + half_h + height);
    ctx.line_to(cx - half_w, top + height);
    ctx.close_path();
    ctx.fill();
    // Right face.
    ctx.set_fill_style_str(mid);
    ctx.begin_path();
    ctx.move_to(cx + half_w, top);
    ctx.line_to(cx, top + half_h);
    ctx.line_to(cx, top + half_h + height);
    ctx.line_to(cx + half_w, top + height);
    ctx.close_path();
    ctx.fill();
    // Roof.
    ctx.set_fill_style_str(light);
    ctx.begin_path();
    ctx.move_to(cx, top - half_h);
    ctx.line_to(cx + half_w, top);
    ctx.line_to(cx, top + half_h);
    ctx.line_to(cx - half_w, top);
    ctx.close_path();
    ctx.fill();
}

fn health_bar(ctx: &CanvasRenderingContext2d, x: f64, y: f64, w: f64, hp: u32, max: u32, enemy: bool) {
    let ratio = if max == 0 { 0.0 } else { (hp as f64 / max as f64).clamp(0.0, 1.0) };
    ctx.set_fill_style_str("rgba(8, 10, 6, 0.85)");
    ctx.fill_rect(x - 1.0, y - 1.0, w + 2.0, 5.0);
    ctx.set_fill_style_str(if enemy { "#d9614d" } else if ratio < 0.35 { "#d98b4d" } else { "#79ad59" });
    ctx.fill_rect(x, y, w * ratio, 3.0);
}

fn draw_effects(ctx: &CanvasRenderingContext2d, view: &GameView) {
    for e in &view.effects {
        match e.kind.as_str() {
            "shot" => {
                let (x1, y1) = tile_point(e.x, e.y);
                let (x2, y2) = tile_point(e.x2, e.y2);
                ctx.set_stroke_style_str("rgba(255, 222, 120, 0.9)");
                ctx.set_line_width(1.6);
                ctx.begin_path();
                ctx.move_to(x1, y1 - 8.0);
                ctx.line_to(x2, y2 - 8.0);
                ctx.stroke();
                ctx.set_fill_style_str("rgba(255, 240, 180, 0.9)");
                ctx.begin_path();
                let _ = ctx.arc(x2, y2 - 8.0, 2.4, 0.0, std::f64::consts::TAU);
                ctx.fill();
            }
            "explosion" => {
                let (x, y) = tile_point(e.x, e.y);
                ctx.set_fill_style_str("rgba(240, 160, 70, 0.6)");
                ctx.begin_path();
                let _ = ctx.arc(x, y - 8.0, 9.0, 0.0, std::f64::consts::TAU);
                ctx.fill();
            }
            _ => {}
        }
    }
}

fn draw_build_ghost(ctx: &CanvasRenderingContext2d, input: &RenderInput, view: &GameView) {
    let (Some(kind), Some((tx, ty))) = (input.build_kind, input.hover_tile) else {
        return;
    };
    let Some(def) = view.building_types.iter().find(|d| d.id == kind) else {
        return;
    };
    let blocked = footprint_blocked(view, def, tx, ty);
    let color = if blocked {
        "rgba(217, 97, 77, 0.28)"
    } else {
        "rgba(120, 169, 93, 0.30)"
    };
    let stroke = if blocked { "#d9614d" } else { "#9cc97c" };
    ctx.set_fill_style_str(color);
    ctx.set_stroke_style_str(stroke);
    ctx.set_line_width(1.4);
    for y in ty..ty + def.height.max(1) {
        for x in tx..tx + def.width.max(1) {
            if x < view.map_width && y < view.map_height {
                tile_polygon(ctx, x, y);
                ctx.fill();
                ctx.stroke();
            }
        }
    }
}

fn footprint_blocked(view: &GameView, def: &BuildingDef, tx: u32, ty: u32) -> bool {
    for y in ty..ty + def.height.max(1) {
        for x in tx..tx + def.width.max(1) {
            if x >= view.map_width || y >= view.map_height {
                return true;
            }
            let Some(tile) = view.tiles.get((y * view.map_width + x) as usize) else {
                return true;
            };
            if matches!(tile.terrain, 2 | 3 | 4) || !tile.explored {
                return true;
            }
            if view.buildings.iter().any(|b| {
                x >= b.x && x < b.x + b.width && y >= b.y && y < b.y + b.height
            }) {
                return true;
            }
        }
    }
    if def.requires_oil_patch {
        return !view
            .resources
            .iter()
            .any(|r| r.kind == "oil" && r.x >= tx && r.x < tx + def.width && r.y >= ty && r.y < ty + def.height);
    }
    false
}

fn draw_selection(ctx: &CanvasRenderingContext2d, input: &RenderInput, units: &[PlacedUnit]) {
    for placed in units {
        if !input.selection.contains(&placed.unit.id) {
            continue;
        }
        let (wx, wy) = placed.screen;
        ctx.set_stroke_style_str("rgba(244, 216, 121, 0.9)");
        ctx.set_line_width(1.4);
        ctx.begin_path();
        let _ = ctx.ellipse(wx, wy + 2.0, 21.0, 10.0, 0.0, 0.0, std::f64::consts::TAU);
        ctx.stroke();
    }
}

fn draw_hover(ctx: &CanvasRenderingContext2d, input: &RenderInput) {
    if let Some((x, y)) = input.hover_tile {
        let (cx, cy) = tile_center(x, y);
        ctx.set_stroke_style_str("rgba(244, 216, 121, 0.45)");
        ctx.set_line_width(1.0);
        diamond_path(ctx, cx, cy);
        ctx.stroke();
    }
}

#[derive(Clone, Copy)]
struct MinimapMap {
    map_w: f64,
    map_h: f64,
    scale: f64,
    center_x: f64,
    center_y: f64,
}

impl MinimapMap {
    fn new(view: &GameView, width: f64, height: f64) -> Self {
        let map_w = view.map_width.max(1) as f64;
        let map_h = view.map_height.max(1) as f64;
        // A 45-degree rotation turns the map rectangle into a diamond. Its width and height are
        // both (map_w + map_h) / sqrt(2), so fit that square inside the panel.
        let span = (map_w + map_h) * std::f64::consts::FRAC_1_SQRT_2;
        let scale = width.min(height) / span.max(f64::EPSILON);
        Self {
            map_w,
            map_h,
            scale,
            center_x: width / 2.0,
            center_y: height / 2.0,
        }
    }

    /// Sector-map point for a tile coordinate. The map is turned 45 degrees counter-clockwise
    /// from the previous 90-degree clockwise view, so its axes line up with the isometric stage.
    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        let dx = x - self.map_w / 2.0;
        let dy = y - self.map_h / 2.0;
        let cos = std::f64::consts::FRAC_1_SQRT_2;
        (
            self.center_x + (dx - dy) * cos * self.scale,
            self.center_y + (dx + dy) * cos * self.scale,
        )
    }

    /// Tile coordinate under a sector-map point.
    fn tile(&self, px: f64, py: f64) -> (f64, f64) {
        let cos = std::f64::consts::FRAC_1_SQRT_2;
        let scale = self.scale * cos;
        let u = (px - self.center_x) / scale;
        let v = (py - self.center_y) / scale;
        (
            (u + v) / 2.0 + self.map_w / 2.0,
            (v - u) / 2.0 + self.map_h / 2.0,
        )
    }

    /// Half-diagonal of one rotated tile in pixels.
    fn tile_radius(&self) -> f64 {
        self.scale * std::f64::consts::FRAC_1_SQRT_2
    }

    fn fill_tile(&self, ctx: &CanvasRenderingContext2d, x: u32, y: u32, color: &str) {
        let (cx, cy) = self.point(x as f64 + 0.5, y as f64 + 0.5);
        fill_diamond(ctx, cx, cy, self.tile_radius() + 0.35, color);
    }
}

fn fill_diamond(ctx: &CanvasRenderingContext2d, cx: f64, cy: f64, radius: f64, color: &str) {
    ctx.set_fill_style_str(color);
    ctx.begin_path();
    ctx.move_to(cx, cy - radius);
    ctx.line_to(cx + radius, cy);
    ctx.line_to(cx, cy + radius);
    ctx.line_to(cx - radius, cy);
    ctx.close_path();
    ctx.fill();
}

pub fn minimap_tile_at(
    view: &GameView,
    canvas_width: f64,
    canvas_height: f64,
    point: (f64, f64),
) -> (f64, f64) {
    MinimapMap::new(view, canvas_width, canvas_height).tile(point.0, point.1)
}

pub fn render_minimap(
    canvas: &HtmlCanvasElement,
    view: &GameView,
    camera: Camera,
    stage_width: f64,
    stage_height: f64,
) {
    let ctx = canvas
        .get_context("2d")
        .ok()
        .flatten()
        .and_then(|c| c.dyn_into::<CanvasRenderingContext2d>().ok());
    let Some(ctx) = ctx else { return };
    let w = canvas.width() as f64;
    let h = canvas.height() as f64;
    let minimap = MinimapMap::new(view, w, h);
    let map_point = |x: f64, y: f64| minimap.point(x, y);
    ctx.set_fill_style_str("#0c0f09");
    ctx.fill_rect(0.0, 0.0, w, h);
    for y in 0..view.map_height {
        for x in 0..view.map_width {
            let Some(tile) = view.tiles.get((y * view.map_width + x) as usize) else { continue };
            if !tile.explored {
                continue;
            }
            let color = match tile.terrain {
                1 => "#6d5b40",
                2 => "#2d4c28",
                3 => "#24495f",
                4 => "#55584f",
                _ => if tile.visible { "#3f5830" } else { "#2b3a23" },
            };
            minimap.fill_tile(&ctx, x, y, color);
        }
    }
    for r in &view.resources {
        ctx.set_fill_style_str(if r.kind == "gold" { "#e8bf4c" } else { "#73b7a1" });
        let (px, py) = map_point(r.x as f64 + 0.5, r.y as f64 + 0.5);
        ctx.fill_rect(px - 1.5, py - 1.5, 3.0, 3.0);
    }
    for b in &view.buildings {
        let color = if b.owner == ENEMY { "#d9614d" } else { "#5c9fd6" };
        let (bx, by) = map_point(
            b.x as f64 + b.width as f64 / 2.0,
            b.y as f64 + b.height as f64 / 2.0,
        );
        let radius = ((b.width + b.height) as f64
            * 0.5
            * minimap.scale
            * std::f64::consts::FRAC_1_SQRT_2)
            .max(1.4);
        fill_diamond(&ctx, bx, by, radius, color);
    }
    for u in &view.units {
        ctx.set_fill_style_str(if u.owner == ENEMY { "#ff9a88" } else { "#b9e1ff" });
        let (px, py) = map_point(u.x, u.y);
        ctx.fill_rect(px - 1.1, py - 1.1, 2.2, 2.2);
    }
    // Camera viewport. The isometric camera maps the screen rectangle to a diamond in map space,
    // so outline the actual four-corner polygon instead of an axis-aligned bounding rectangle.
    let corners = [
        tile_from_screen(camera, stage_width, stage_height, (0.0, 0.0)),
        tile_from_screen(camera, stage_width, stage_height, (stage_width, 0.0)),
        tile_from_screen(camera, stage_width, stage_height, (stage_width, stage_height)),
        tile_from_screen(camera, stage_width, stage_height, (0.0, stage_height)),
    ];
    let mut viewport: Vec<(f64, f64)> = corners
        .iter()
        .map(|(x, y)| map_point(*x, *y))
        .collect();
    viewport = clip_polygon(&viewport, |p| p.0 >= 0.0, |a, b| vertical_crossing(a, b, 0.0));
    viewport = clip_polygon(&viewport, |p| p.0 <= w, |a, b| vertical_crossing(a, b, w));
    viewport = clip_polygon(&viewport, |p| p.1 >= 0.0, |a, b| horizontal_crossing(a, b, 0.0));
    viewport = clip_polygon(&viewport, |p| p.1 <= h, |a, b| horizontal_crossing(a, b, h));
    if viewport.len() >= 3 {
        ctx.set_stroke_style_str("rgba(244, 216, 121, 0.8)");
        ctx.set_fill_style_str("rgba(244, 216, 121, 0.07)");
        ctx.set_line_width(1.0);
        ctx.begin_path();
        ctx.move_to(viewport[0].0, viewport[0].1);
        for (x, y) in &viewport[1..] {
            ctx.line_to(*x, *y);
        }
        ctx.close_path();
        ctx.fill();
        ctx.stroke();
    }
}

fn clip_polygon<F, I>(points: &[(f64, f64)], inside: F, intersect: I) -> Vec<(f64, f64)>
where
    F: Fn((f64, f64)) -> bool,
    I: Fn((f64, f64), (f64, f64)) -> (f64, f64),
{
    if points.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(points.len() + 1);
    for i in 0..points.len() {
        let current = points[i];
        let previous = points[(i + points.len() - 1) % points.len()];
        let current_in = inside(current);
        let previous_in = inside(previous);
        if current_in {
            if !previous_in {
                out.push(intersect(previous, current));
            }
            out.push(current);
        } else if previous_in {
            out.push(intersect(previous, current));
        }
    }
    out
}

fn vertical_crossing(a: (f64, f64), b: (f64, f64), x: f64) -> (f64, f64) {
    let t = if (b.0 - a.0).abs() < f64::EPSILON {
        0.0
    } else {
        (x - a.0) / (b.0 - a.0)
    };
    (x, a.1 + (b.1 - a.1) * t)
}

fn horizontal_crossing(a: (f64, f64), b: (f64, f64), y: f64) -> (f64, f64) {
    let t = if (b.1 - a.1).abs() < f64::EPSILON {
        0.0
    } else {
        (y - a.1) / (b.1 - a.1)
    };
    (a.0 + (b.0 - a.0) * t, y)
}
