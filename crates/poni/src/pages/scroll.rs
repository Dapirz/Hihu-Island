//! What a scrolling list needs, for the pages that have one (Clipboard,
//! Screen time): the glide towards where the wheel put it, and the fades
//! where it's cut off.

use crate::ui::Ui;
use poni_core::geom::Rect;
use std::cell::Cell;

/// Height of the fade drawn where a list is clipped.
pub(crate) const FADE_H: f32 = 16.0;

/// One list's drawn (animated) scroll offset and when it was last drawn.
pub(crate) struct Glide(Cell<(f32, f64)>);

impl Glide {
    pub(crate) const fn new() -> Glide {
        Glide(Cell::new((0.0, f64::NEG_INFINITY)))
    }

    /// Back to the top at once, for a list that shows something else now.
    pub(crate) fn reset(&self) {
        self.0.set((0.0, f64::NEG_INFINITY));
    }

    /// Ease the drawn offset towards `target`; frames are requested only
    /// while it is still moving.
    pub(crate) fn step(&self, ui: &mut Ui, target: f32, max_scroll: f32) -> f32 {
        let now = ui.now;
        let (prev, last) = self.0.get();
        // After an idle gap (the frame clock was parked) step as if one frame passed.
        let dt = if now > last { (now - last).min(1.0 / 30.0) as f32 } else { 0.0 };
        let mut pos = prev.clamp(0.0, max_scroll);
        pos += (target - pos) * (1.0 - (-dt * 18.0).exp());
        if (target - pos).abs() < 0.5 {
            pos = target;
        } else {
            ui.request_anim();
        }
        self.0.set((pos, now));
        pos
    }
}

/// A gradient of the island's ground over `r`, so content reads as fading
/// out. Opaque-ish at the outer edge, transparent at the inner one.
pub(crate) fn fade_edge(ui: &mut Ui, r: Rect, outer_is_top: bool, strength: f32) {
    if strength <= 0.01 || r.h <= 0.0 {
        return;
    }
    const STEPS: usize = 8;
    const EDGE: f32 = 0.94;
    // Nested bands that all touch the outer edge (no seams at fractional
    // scales). Band k covers the outer (k+1)/STEPS of the fade; per-band alphas
    // make the composite fall off linearly towards the inner edge.
    let target = |j: usize| EDGE * strength * (STEPS - j) as f32 / STEPS as f32;
    for k in (0..STEPS).rev() {
        let below = if k + 1 < STEPS { target(k + 1) } else { 0.0 };
        let a = 1.0 - (1.0 - target(k)) / (1.0 - below);
        let depth = r.h * (k + 1) as f32 / STEPS as f32;
        let band = if outer_is_top { Rect::new(r.x, r.y, r.w, depth) } else { Rect::new(r.x, r.bottom() - depth, r.w, depth) };
        ui.c.fill_ground(band, a);
    }
}
