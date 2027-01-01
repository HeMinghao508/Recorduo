pub const CONFIG: [u8; 4] = [40, 45, 50, 255];
#[derive(Default)]
pub struct Error {
    pub abs: u64,
    pub maximum: u8,
    pub region: u64,
    pub large: u64,
    pub different: u64,
    pub exact: u64,
    pub cases: u64,
}
impl Error {
    pub fn collect(&mut self, out: &[u8], reference: &[u8]) {
        let mut same = true;
        for (q, p) in out.chunks_exact(4).zip(reference.chunks_exact(4)) {
            assert_eq!(q[3], 255);
            if p == CONFIG && q == CONFIG {
                continue;
            }
            self.region += 3;
            for channel in 0..3 {
                let err = q[channel].abs_diff(p[channel]);
                self.abs += err as u64;
                self.large += (err > 8) as u64;
                self.maximum = self.maximum.max(err);
                self.different += (err != 0) as u64;
                same &= err == 0;
            }
        }
        self.cases += 1;
        self.exact += same as u64;
    }
    pub fn mae(&self) -> f64 {
        self.abs as f64 / self.region.max(1) as f64
    }
    pub fn print(&self, label: &str) {
        println!(
            "{label:28} {:2}/{:2} exact, footprint {:7}, MAE {:7.4}, max {:3}, >8 {:5}, diff {:6}",
            self.exact,
            self.cases,
            self.region,
            self.mae(),
            self.maximum,
            self.large,
            self.different
        );
    }
}
