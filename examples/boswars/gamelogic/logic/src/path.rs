// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! Deterministic grid pathfinding for the BosWars simulation.
//!
//! The map is small (40x32 by default), so A* with an explicit tie-break on heuristics and tile
//! index is cheap and fully deterministic. Diagonal moves are allowed only when both orthogonal
//! neighbours are open, so units never cut through a blocked corner.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

pub const ORTH_COST: u32 = 10;
pub const DIAG_COST: u32 = 14;

#[derive(Copy, Clone, Eq, PartialEq)]
struct Open {
    f: u32,
    h: u32,
    idx: u32,
}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        // BinaryHeap is a max-heap: reverse every key so the smallest f/h/idx pops first.
        other
            .f
            .cmp(&self.f)
            .then_with(|| other.h.cmp(&self.h))
            .then_with(|| other.idx.cmp(&self.idx))
    }
}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn heuristic(idx: u32, goal: u32, width: u32) -> u32 {
    let x = idx % width;
    let y = idx / width;
    let gx = goal % width;
    let gy = goal / width;
    let dx = x.abs_diff(gx);
    let dy = y.abs_diff(gy);
    let diagonal = dx.min(dy);
    (dx - diagonal) * ORTH_COST + (dy - diagonal) * ORTH_COST + diagonal * DIAG_COST
}

/// Returns the tiles from `start` (exclusive) to `goal` (inclusive), or `None` when unreachable.
/// `blocked` holds one entry per tile. The start and goal must be open.
pub fn find_path(
    blocked: &[bool],
    width: u32,
    height: u32,
    start: u32,
    goal: u32,
) -> Option<Vec<u32>> {
    if start == goal {
        return Some(Vec::new());
    }
    let len = (width * height) as usize;
    if start as usize >= len || goal as usize >= len || blocked[start as usize] || blocked[goal as usize] {
        return None;
    }

    let mut g_score = vec![u32::MAX; len];
    let mut came = vec![u32::MAX; len];
    let mut open = BinaryHeap::new();
    g_score[start as usize] = 0;
    open.push(Open {
        f: heuristic(start, goal, width),
        h: heuristic(start, goal, width),
        idx: start,
    });

    let mut goal_found = false;
    while let Some(Open { idx, .. }) = open.pop() {
        if idx == goal {
            goal_found = true;
            break;
        }
        let x = (idx % width) as i32;
        let y = (idx / width) as i32;
        let g = g_score[idx as usize];
        for (dx, dy, cost) in [
            (0, -1, ORTH_COST),
            (1, 0, ORTH_COST),
            (0, 1, ORTH_COST),
            (-1, 0, ORTH_COST),
            (1, -1, DIAG_COST),
            (1, 1, DIAG_COST),
            (-1, 1, DIAG_COST),
            (-1, -1, DIAG_COST),
        ] {
            let nx = x + dx;
            let ny = y + dy;
            if nx < 0 || ny < 0 || nx >= width as i32 || ny >= height as i32 {
                continue;
            }
            let nidx = (ny as u32) * width + nx as u32;
            if blocked[nidx as usize] {
                continue;
            }
            if dx != 0 && dy != 0 {
                let side_a = (y as u32) * width + nx as u32;
                let side_b = (ny as u32) * width + x as u32;
                if blocked[side_a as usize] || blocked[side_b as usize] {
                    continue;
                }
            }
            let tentative = g.saturating_add(cost);
            if tentative < g_score[nidx as usize] {
                g_score[nidx as usize] = tentative;
                came[nidx as usize] = idx;
                let h = heuristic(nidx, goal, width);
                open.push(Open {
                    f: tentative.saturating_add(h),
                    h,
                    idx: nidx,
                });
            }
        }
    }

    if !goal_found {
        return None;
    }
    let mut path = Vec::new();
    let mut current = goal;
    while current != start {
        path.push(current);
        current = came[current as usize];
        if current == u32::MAX {
            return None;
        }
    }
    path.reverse();
    Some(path)
}

/// Breadth-first search for the closest open tile to `origin`, including the origin itself.
pub fn nearest_open(blocked: &[bool], width: u32, height: u32, origin: u32) -> Option<u32> {
    let len = (width * height) as usize;
    if origin as usize >= len {
        return None;
    }
    if !blocked[origin as usize] {
        return Some(origin);
    }
    let mut seen = vec![false; len];
    let mut queue = std::collections::VecDeque::new();
    seen[origin as usize] = true;
    queue.push_back(origin);
    while let Some(idx) = queue.pop_front() {
        let x = idx % width;
        let y = idx / width;
        for (dx, dy) in [(0i32, -1i32), (1, 0), (0, 1), (-1, 0)] {
            let nx = x as i32 + dx;
            let ny = y as i32 + dy;
            if nx < 0 || ny < 0 || nx >= width as i32 || ny >= height as i32 {
                continue;
            }
            let nidx = (ny as u32) * width + nx as u32;
            if seen[nidx as usize] {
                continue;
            }
            if !blocked[nidx as usize] {
                return Some(nidx);
            }
            seen[nidx as usize] = true;
            queue.push_back(nidx);
        }
    }
    None
}

/// The best open tile from which a footprint at `(fx, fy, fw, fh)` can be approached starting at
/// `start`. Ties are broken by path length, then Euclidean distance, then tile index.
pub fn approach_footprint(
    blocked: &[bool],
    width: u32,
    height: u32,
    start: u32,
    fx: u32,
    fy: u32,
    fw: u32,
    fh: u32,
) -> Option<(u32, Vec<u32>)> {
    let mut candidates = Vec::new();
    for y in fy.saturating_sub(1)..=fy + fh {
        for x in fx.saturating_sub(1)..=fx + fw {
            if x >= width || y >= height {
                continue;
            }
            // Only the ring around the footprint.
            if x >= fx && x < fx + fw && y >= fy && y < fy + fh {
                continue;
            }
            let idx = y * width + x;
            if !blocked[idx as usize] {
                let sx = start % width;
                let sy = start / width;
                let dist = (sx.abs_diff(x)).pow(2) + (sy.abs_diff(y)).pow(2);
                candidates.push((dist, idx));
            }
        }
    }
    candidates.sort_unstable();
    let mut best: Option<(usize, u32, Vec<u32>)> = None;
    for (_, idx) in candidates {
        if let Some(path) = find_path(blocked, width, height, start, idx) {
            let key = (path.len(), idx);
            if best.as_ref().is_none_or(|(len, best_idx, _)| key < (*len, *best_idx)) {
                best = Some((path.len(), idx, path));
            }
        }
    }
    best.map(|(_, idx, path)| (idx, path))
}
