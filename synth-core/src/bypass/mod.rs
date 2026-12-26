//! Wet weight in 48ths. Store no samples between blocks.
pub const FRAMES: usize = 48;
#[derive(Clone, Copy)]
pub struct Fade { start: usize, off: bool }
impl Fade {
    pub(crate) fn going_dry(self) -> bool { self.off }
    pub(crate) fn active_len(self, n: usize) -> usize { if self.off { self.start.min(n) } else { n } }
    pub fn new(previous: u8, off: bool) -> Self {
        // First block after activation starts at the requested endpoint.
        let start = if previous as usize <= FRAMES { previous as usize }
            else if off { 0 } else { FRAMES };
        Self { start, off }
    }
    // A reversal walks back from the last emitted weight, even at block size 1.
    pub fn after(self, n: usize) -> u8 {
        (if self.off { self.start.saturating_sub(n) } else { (self.start + n).min(FRAMES) }) as u8
    }
    pub fn dry(self) -> bool { self.off && self.start == 0 }
    pub fn wet(self) -> bool { !self.off && self.start == FRAMES }
    #[inline]
    pub fn mix(self, i: usize, dry: f32, wet: f32) -> f32 {
        match self.after(i + 1) as usize {
            0 => dry,
            FRAMES => wet,
            _ if dry.to_bits() == wet.to_bits() => dry,
            n => dry + (n as f32 / FRAMES as f32) * (wet - dry),
        }
    }
}
