//! Both layouts share one spring. Geometry is a function of its current position,
//! so retargeting it preserves the velocity of every part of a project.
use super::*;

pub(in crate::ui) struct ProjectTransition {
    // Shelf paths are unique across pinned and recent projects. A row number
    // alone could point at a different project after a shelf refresh.
    origins: HashMap<String, usize>,
    pub(super) from_grid: bool,
    pub(super) other_offset: f32,
    list: f32,
    speed: f32,
}

impl ProjectTransition {
    fn advance(&mut self, target: f32, dt: f32) -> bool {
        // Closed-form critically damped spring, in seconds. Do not restart
        // the clock or zero the speed when the direction changes.
        let rate = 17.;
        let decay = (-rate * dt).exp();
        let delta = self.list - target;
        let travel = (self.speed + rate * delta) * dt;
        self.list = target + (delta + travel) * decay;
        self.speed = (self.speed - rate * travel) * decay;
        (self.list - target).abs() > 0.0001 || self.speed.abs() > 0.002
    }

    pub(super) fn origin(&self, path: &str, fallback: usize) -> usize {
        self.origins.get(path).copied().unwrap_or(fallback)
    }
}

impl Layout {
    pub(super) fn content_top(self, list: f32) -> f32 {
        self.view.1 + 27. * (list - f32::from(!self.grid))
    }

    // Anchor the visible selection, otherwise keep the leading row and
    // the fraction of it already scrolled past. Never jump to a hidden item.
    fn anchored_offset(self, next: Self, offset: f32, selected: Option<usize>) -> f32 {
        if let Some(i) = selected {
            let center = self.slot(i, offset).y();
            if (self.view.1..self.view.bottom()).contains(&center) {
                return next.slot(i, 0.).y() - center;
            }
        }
        let row = offset / self.stride;
        let first = row.floor() as usize * self.cols;
        ((first / next.cols) as f32 + row.fract()) * next.stride
    }
}

impl Ui {
    pub(super) fn switch_project_view(&mut self, list: bool) {
        if flag(&self.prefs["historyList"]) == list {
            return;
        }
        let old = Layout::new(self);
        let next = Layout::mode(self, !list);
        let order = self.ordered_projects();
        let count = order.len();
        let lobby = &mut self.lobby;
        lobby.wheel.stop();
        let offset = if let Some(active) = &mut lobby.view_transition {
            // Reverse in place, including the exact scroll position at each end.
            std::mem::replace(&mut active.other_offset, lobby.offset)
        } else {
            if self.effects && count != 0 {
                let origins = old
                    .window(lobby.offset, count)
                    .map(|pos| (strv(&lobby.entries[order[pos]]["path"]).to_owned(), pos))
                    .collect();
                lobby.view_transition = Some(ProjectTransition {
                    origins,
                    from_grid: old.grid,
                    other_offset: lobby.offset,
                    list: f32::from(!old.grid),
                    speed: 0.,
                });
            }
            let selected = lobby
                .selected
                .and_then(|i| order.iter().position(|&n| n == i));
            old.anchored_offset(next, lobby.offset, selected)
        };
        lobby.max = (next.total(count) - next.view.3).max(0.);
        lobby.offset = offset.clamp(0., lobby.max);
        lobby.history_changed = None;
        self.prefs["historyList"] = json!(list);
        // Preference writes flush to disk. Coalesce rapid toggles until rest.
        if self.lobby.view_transition.is_none() {
            self.remember();
        }
        self.pt.hover.clear();
        self.dirty = true;
    }

    pub(super) fn project_progress(&mut self, layout: Layout, empty: bool, b: &mut Board) -> f32 {
        let target = f32::from(!layout.grid);
        if self.effects
            && !empty
            && !self.search_editing()
            && let Some(active) = &mut self.lobby.view_transition
            && active.advance(target, b.dt)
        {
            b.more = true;
            return active.list;
        }
        self.finish_project_transition();
        target
    }

    pub(in crate::ui) fn finish_project_transition(&mut self) {
        if self.lobby.view_transition.take().is_some() {
            self.remember();
        }
    }
}

// One geometry for rendering, accessibility, and pointer hit testing.
pub(super) struct Tile {
    pub rect: R,
    pub cover: R,
    pub radius: f32,
    pub title: R,
    pub date: R,
    pub more: R,
    pub details: f32,
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn phase(t: f32, from: f32, to: f32) -> f32 {
    let u = ((t - from) / (to - from)).clamp(0., 1.);
    u * u * (3. - 2. * u)
}

impl Tile {
    pub(super) fn new(grid: R, row: R, t: f32) -> Self {
        // Separate the rows before the columns converge. Shrinking the covers
        // slightly ahead of the horizontal motion keeps adjacent images apart.
        let shrink = 1. - (1. - t).powi(4);
        let rise = curve(t);
        let fold = phase(t, 0.5, 1.);
        let x = mix(grid.0, row.0, t * (0.05 + 0.95 * fold));
        let y = mix(grid.1, row.1, rise);
        let cover = R(
            x,
            y + 8. * shrink,
            mix(grid.2, 96., shrink),
            mix(grid.3 - CAPTION, 54., shrink),
        );
        // Move the caption around the lower-right corner of its picture.
        let left = x + (cover.2 + 13.) * phase(t, 0.06, 0.4);
        let top = mix(cover.bottom() + 4., cover.y() - 12.5, phase(t, 0.34, 0.59));
        let open = phase(t, 0.59, 1.);
        let right = mix(x + grid.2, row.right(), open);
        let more = R(right - 28., top - 1.5, 28., 28.);
        let align = phase(t, 0.79, 1.);
        let date = R(
            mix(left, row.right() - 216., open),
            top + 21. * (1. - align),
            mix((right - left).max(12.), 164., open),
            21. + 4. * align,
        );
        let title_end = mix(more.0 - 2., date.0 - 137., align).min(more.0 - 2.);
        let title = R(left, top, (title_end - left).max(12.), 25.);
        let bottom = (cover.bottom() + mix(CAPTION, 8., shrink)).max(date.bottom());
        Self {
            rect: R(x, y, right - x, bottom - y),
            cover,
            radius: mix(8., 5., shrink),
            title,
            date,
            more,
            details: phase(t, 0.88, 1.),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::raster::{Raster, isolated};

    #[test]
    fn reversal_changes_only_the_equilibrium() {
        for hz in [30, 60, 144] {
            let mut s = ProjectTransition {
                origins: HashMap::new(),
                from_grid: true,
                other_offset: 0.,
                list: 0.,
                speed: 0.,
            };
            for target in [1., 0., 1., 0.] {
                let (at, velocity) = (s.list, s.speed);
                s.advance(target, 0.);
                assert!((at - s.list).abs() < 1e-6 && s.speed == velocity);
                for _ in 0..hz / 12 {
                    assert!(s.advance(target, 1. / hz as f32));
                    assert!((0.0..=1.0).contains(&s.list));
                }
            }
            for _ in 0..hz {
                s.advance(0., 1. / hz as f32);
            }
            assert!(!s.advance(0., 1. / hz as f32));
        }
    }

    #[test]
    fn shared_project_keeps_scroll_identity_and_hits_during_reversal() {
        let mut ui = isolated("project-motion");
        ui.start_toolbar();
        ui.lobby.expanded = true;
        ui.effects = true;
        ui.resize(992, 656, 1.);
        ui.lobby.entries = (0..45)
            .map(|i| {
                json!({
                    "path":format!("fixture-{i}"),"name":"Same title","recentIndex":i,"missing":true
                })
            })
            .collect();
        let raster = Raster::new(992, 656);
        let frame = |u: &mut Ui, dt| {
            raster.draw(u, |u, b| {
                b.dt = dt;
                u.project_home(b);
            })
        };
        let hit = |u: &Ui, id: &str| {
            let mut hits = u.hits.iter().filter(|h| h.id == id);
            let r = hits.next().unwrap().r;
            assert!(hits.next().is_none());
            assert_eq!(u.hit(r.x(), r.y()).unwrap().id, id);
            r
        };
        ui.lobby.offset = 680.;
        ui.lobby.selected = Some(13);
        frame(&mut ui, 1.);
        let original = hit(&ui, "recent:13");
        ui.run_action("history_list", Value::Null);
        assert!(ui.lobby.offset > 0.);
        frame(&mut ui, 0.053);
        let moving = hit(&ui, "recent:13");
        assert_ne!(moving, original);
        let menu = hit(&ui, "more:13");
        assert_eq!(
            ui.lobby
                .view_transition
                .as_ref()
                .unwrap()
                .origin("fixture-13", 0),
            13
        );
        ui.run_action("history_grid", Value::Null);
        frame(&mut ui, 0.);
        assert_eq!(hit(&ui, "recent:13"), moving);
        assert_eq!(hit(&ui, "more:13"), menu);
        frame(&mut ui, 0.001);
        assert!(hit(&ui, "recent:13").3 < moving.3);
        frame(&mut ui, 1.);
        assert!(ui.lobby.view_transition.is_none());
        assert_eq!(ui.lobby.offset, 680.);
        assert_eq!(hit(&ui, "recent:13"), original);
        assert_eq!(ui.lobby.selected, Some(13));
        ui.shutdown();
    }
}
