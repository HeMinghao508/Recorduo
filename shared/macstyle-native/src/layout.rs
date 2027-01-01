//! Shared rectangle geometry for painting, hit testing and automation.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
/// Left, top, width and height. Bounds include the left and top edges only.
pub struct R(pub f32, pub f32, pub f32, pub f32);
impl R {
    pub fn x(self) -> f32 {
        self.0 + self.2 * 0.5
    }
    pub fn y(self) -> f32 {
        self.1 + self.3 * 0.5
    }
    pub fn right(self) -> f32 {
        self.0 + self.2
    }
    pub fn bottom(self) -> f32 {
        self.1 + self.3
    }
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.0 && y >= self.1 && x < self.right() && y < self.bottom()
    }
    pub fn pad(self, d: f32) -> Self {
        Self(self.0 + d, self.1 + d, self.2 - 2. * d, self.3 - 2. * d)
    }
    pub fn abs(self) -> [f32; 4] {
        [self.0, self.1, self.right(), self.bottom()]
    }
    pub fn snap(self) -> Self {
        let x = self.0.round();
        let y = self.1.round();
        Self(x, y, self.right().round() - x, self.bottom().round() - y)
    }
    pub fn uv(self, x: f32, y: f32) -> [f32; 2] {
        [(x - self.0) / self.2, (y - self.1) / self.3]
    }
    pub fn project(self, b: [f32; 4]) -> Self {
        Self(
            self.0 + self.2 * b[0],
            self.1 + self.3 * b[1],
            self.2 * (b[2] - b[0]),
            self.3 * (b[3] - b[1]),
        )
    }
}
impl R {
    pub fn intersect(self, b: Self) -> Self {
        let x = self.0.max(b.0);
        let y = self.1.max(b.1);
        Self(
            x,
            y,
            (self.right().min(b.right()) - x).max(0.),
            (self.bottom().min(b.bottom()) - y).max(0.),
        )
    }
    pub fn center(self, w: f32, h: f32) -> Self {
        Self(self.x() - w * 0.5, self.y() - h * 0.5, w, h)
    }
    // Pick one device-pixel rectangle for hit testing, D2D clipping and DXGI.
    // Rounding the four logical edges first makes opposite borders jump at
    // different points on fractional DPI displays.
    pub fn fit_device(self, a: f32, d: f32) -> Self {
        let bw = (self.2 * d).floor().max(1.);
        let bh = (self.3 * d).floor().max(1.);
        let (w, h) = if bw >= a * bh {
            ((a * bh).round().max(1.), bh)
        } else {
            (bw, (bw / a).round().max(1.))
        };
        R(
            (self.x() * d - w * 0.5).round() / d,
            (self.y() * d - h * 0.5).round() / d,
            w / d,
            h / d,
        )
    }
    pub fn fit(self, a: f32) -> Self {
        let w = self.2.min(self.3 * a).max(1.);
        self.center(w, w / a).snap()
    }
}
