use crate::dice::Dice;
use crate::paint::*;
use crate::pet;
use ratatui::buffer::Buffer;
use ratatui::style::Style;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long a leaf takes to come down, and how many rows of dots it falls.
const FALL: f32 = 4.6;
const DROP: f32 = 10.0;
/// How many leaves lie on the rule before the oldest blows away.
const LEAVES: usize = 3;

const LEAF: [[&str; 2]; 2] = [["r.", ".r"], [".r", "r."]];
const MOON: [&str; 6] = [".XXXX.", "XXXXXX", "XXXXXX", "XXXXXX", "XXXXXX", ".XXXX."];
const SUN: [&str; 7] = ["...X...", ".X...X.", "..XXX..", "X.XXX.X", "..XXX..", ".X...X.", "...X..."];

/// How far the moon is through its month, from 0 at new to 1 at the next
/// new, with full at a half.
fn moon_age() -> f32 {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    // A new moon fell on the 6th of January 2000, a little after six in
    // the evening at Greenwich.
    let days = (secs - 947_182_440.0) / 86_400.0;
    (days / 29.530_588_853).rem_euclid(1.0) as f32
}

/// The same few stars for a sky of the same width.
fn star(i: u32) -> u32 {
    let mut h = i.wrapping_mul(2_654_435_761) ^ 0x9e37_79b9;
    h ^= h >> 15;
    h = h.wrapping_mul(2_246_822_519);
    h ^ (h >> 13)
}

/// What goes on above the rule on the first screen. By day a leaf comes
/// down now and then and lies where it lands. With the lamp off there are
/// stars, and the moon as it is tonight.
pub struct Sky {
    dice: Dice,
    /// A leaf on its way down: when it let go, and how many columns back
    /// from the right-hand end it will land.
    falling: Option<(Instant, i32)>,
    /// Leaves lying on the rule, oldest first.
    fallen: Vec<i32>,
    due: Instant,
}

impl Sky {
    pub fn new() -> Sky {
        let mut sky = Sky { dice: Dice::new(), falling: None, fallen: Vec::new(), due: Instant::now() };
        sky.arrive();
        sky
    }

    /// Someone has come to the door: the next leaf waits a little.
    pub fn arrive(&mut self) {
        self.due = Instant::now() + Duration::from_secs(self.dice.roll(14, 34) as u64);
    }

    /// Lets time pass under a sky `reach` columns wide, with the cat
    /// sitting `cat` columns back and taking up `girth` of them. A leaf
    /// never comes down on the cat. Returns where one has landed, the
    /// moment it lands.
    pub fn tick(&mut self, reach: i32, cat: i32, girth: i32) -> Option<i32> {
        match self.falling {
            Some((since, back)) => {
                if since.elapsed().as_secs_f32() < FALL {
                    return None;
                }
                self.falling = None;
                self.fallen.push(back);
                if self.fallen.len() > LEAVES {
                    self.fallen.remove(0);
                }
                self.due = Instant::now() + Duration::from_secs(self.dice.roll(50, 140) as u64);
                Some(back)
            }
            None => {
                if !night() && reach > girth + 16 && Instant::now() >= self.due {
                    let clear = |back: i32| back < cat - 4 || back > cat + girth + 3;
                    let spot = (0..12).map(|_| self.dice.roll(2, reach - 3)).find(|&back| clear(back));
                    if let Some(back) = spot {
                        self.falling = Some((Instant::now(), back));
                    }
                }
                None
            }
        }
    }

    /// Where the falling leaf is: its column back from the right, and how
    /// many rows of dots it has dropped.
    fn leaf(&self) -> Option<(i32, i32, usize)> {
        let (since, back) = self.falling?;
        let at = since.elapsed().as_secs_f32().min(FALL);
        let left = 1.0 - at / FALL;
        let sway = (at * 2.3).sin() * 2.2 * left;
        Some((back + sway.round() as i32, (at / FALL * DROP) as i32, usize::from((at * 2.3).cos() < 0.0)))
    }

    /// The falling leaf as a place on the screen, for anyone watching it.
    pub fn watch(&self, right: i32, y: i32) -> Option<(i32, i32)> {
        self.leaf().map(|(back, drop, _)| (right - back, y + drop / 2))
    }

    /// Where the sun or the moon hangs in a sky between the columns left
    /// and right: its column, and how many columns and rows it takes.
    pub fn lamp(left: i32, right: i32) -> (i32, i32, i32) {
        let x = left + (right - left).max(1) / 6;
        if night() { (x, 6, 3) } else { (x, 7, 4) }
    }

    /// Draws the sky from row y down to the rule, between the columns
    /// left and right. It is as tall as the cat. `keep` is a stretch of
    /// columns to leave clear in the lower rows, where the cat is.
    pub fn draw(&self, buf: &mut Buffer, left: i32, right: i32, y: i32, t: f32, keep: (i32, i32)) {
        let p = pal();
        let rows = pet::H;
        let rubric = |c: u8| (c == b'r').then_some(p.rubric);
        let w = (right - left).max(1);
        let (mx, my) = (Sky::lamp(left, right).0, y);
        if !night() {
            dots(buf, mx, my * 2, &SUN, p.paper, |c| (c == b'X').then_some(p.groove));
        } else {
            let age = moon_age();
            let turn = (age * std::f32::consts::TAU).cos();
            // The whole disc shows faintly, and the lit part of it brightly.
            let disc: Vec<String> = (0..6)
                .map(|j| {
                    let cy = (j as f32 - 2.5) / 3.0;
                    let edge = 3.0 * turn * (1.0 - cy * cy).max(0.0).sqrt();
                    (0..6)
                        .map(|i| {
                            let cx = i as f32 - 2.5;
                            let lit = if age < 0.5 { cx > edge } else { cx < -edge };
                            match (MOON[j].as_bytes()[i] == b'X', lit) {
                                (false, _) => '.',
                                (true, true) => 'L',
                                (true, false) => 'D',
                            }
                        })
                        .collect()
                })
                .collect();
            let disc: Vec<&str> = disc.iter().map(String::as_str).collect();
            dots(buf, mx, my * 2, &disc, p.paper, |c| match c {
                b'L' => Some(p.light),
                b'D' => Some(p.band),
                _ => None,
            });
            // One star to each stretch of sky, so that they never bunch.
            let stretch = 6;
            for i in 0..(w / stretch).max(0) as u32 {
                let h = star(i + w as u32 * 31);
                let sx = left + i as i32 * stretch + (h % stretch as u32) as i32;
                let sy = y + ((h >> 9) % (rows - 2).max(1) as u32) as i32;
                let by_moon = sx >= mx - 2 && sx < mx + 8 && sy < my + 4;
                let by_cat = sx >= keep.0 - 1 && sx <= keep.1 + 1 && sy >= y + rows - 4;
                if by_moon || by_cat {
                    continue;
                }
                let every = 5.0 + (h >> 20) as f32 % 6.0;
                let bright = (t + (h >> 4) as f32 % 11.0) % every < 0.7;
                put(buf, sx, sy, "·", Style::new().fg(col(if bright { p.dim } else { p.faint })).bg(col(p.paper)));
            }
        }
        for &back in &self.fallen {
            dots(buf, right - back - 1, (y + rows) * 2 - 1, &["rr"], p.paper, rubric);
        }
        if let Some((back, drop, lie)) = self.leaf() {
            dots(buf, right - back - 1, y * 2 + drop, &LEAF[lie], p.paper, rubric);
        }
    }
}
