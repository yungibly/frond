use crate::paint::*;
use ratatui::buffer::Buffer;
use std::time::{Duration, Instant};

/// How much room the cat takes sitting down: columns, and rows of type.
pub const W: i32 = 13;
pub const H: i32 = 6;

/// Ears up, one of them twitching, and both laid back.
const EARS: [[&str; 2]; 3] = [
    ["..X.....X....", ".XXX...XXX..."],
    ["..X..........", ".XXX...XXX..."],
    [".............", ".XXX...XXX..."],
];
const FACE: &str = ".XXXXXXXXX...";
/// Its eyes, turned left, ahead and right.
const EYES: [&str; 3] = [".XoXXXoXXX...", ".XXoXXXoXX...", ".XXXoXXXoX..."];
const NECK: [&str; 2] = ["..XXXXXXX....", "...rrrrr....."];
const SEAT: [[&str; 4]; 3] = [
    ["..XXXXXXX....", "..XXXXXXXX..X", "..XXXXXXXX..X", "..XXXXXXXXXXX"],
    ["..XXXXXXX....", "..XXXXXXXX...", "..XXXXXXXX..X", "..XXXXXXXXXXX"],
    ["..XXXXXXX....", "..XXXXXXXX...", "..XXXXXXXX...", "..XXXXXXXXXXX"],
];
/// Asleep, breathing out and breathing in.
const LOAF: [[&str; 8]; 2] = [
    [
        "..X.....X....",
        ".XXX...XXX...",
        ".XXXXXXXXX...",
        ".XXXXXXXXXXX.",
        ".XssXXXssXXXX",
        ".XXXXXXXXXXXX",
        "XXXXXXXXXXXXX",
        "XXXXXXXXXXXXX",
    ],
    [
        "..X.....X....",
        ".XXX...XXX...",
        ".XXXXXXXXXXX.",
        ".XXXXXXXXXXXX",
        ".XssXXXssXXXX",
        ".XXXXXXXXXXXX",
        "XXXXXXXXXXXXX",
        "XXXXXXXXXXXXX",
    ],
];
/// One eye open, to see who it is.
const PEEK: &str = ".XssXXXsoXXXX";
/// On its way somewhere to the left, one step and the next.
const GAIT: [[&str; 8]; 2] = [
    [
        "..X...X........",
        ".XXX.XXX.....X.",
        ".XXXXXXX.....X.",
        ".XoXXXoX....XX.",
        ".XXXXXXXrXXXXX.",
        "..XXXXXXrXXXXX.",
        "....XXXXXXXXXX.",
        "....X..X..X..X.",
    ],
    [
        "..X...X........",
        ".XXX.XXX.....X.",
        ".XXXXXXX.....X.",
        ".XoXXXoX....XX.",
        ".XXXXXXXrXXXXX.",
        "..XXXXXXrXXXXX.",
        "....XXXXXXXXXX.",
        ".....XX....XX..",
    ],
];
const HEART: [&str; 3] = ["r.r", "rrr", ".r."];

/// One column of ground takes it this long.
const STEP: Duration = Duration::from_millis(130);
/// How long it shows that it liked being stroked.
const PURR: Duration = Duration::from_millis(1500);

fn within(t: f32, every: f32, from: f32, to: f32) -> bool {
    let at = t % every;
    at >= from && at < to
}

/// A blink now and then, and sometimes two together.
fn blink(t: f32) -> bool {
    within(t, 9.7, 2.0, 2.14) || within(t, 9.7, 6.1, 6.24) || within(t, 9.7, 6.44, 6.58)
}

/// How things stand with the cat at the moment.
pub struct Mood {
    pub asleep: bool,
    /// Something is about to be taken off the shelf.
    pub uneasy: bool,
    /// A place on the screen worth looking at.
    pub look: Option<(i32, i32)>,
}

struct Walk {
    from: i32,
    to: i32,
    since: Instant,
}

/// The shop cat. It lives on the rule at the top of the first screen. By
/// day it sits and keeps an eye on things, and goes to look at whatever
/// lands on its rule. Left alone for a while, or with the lamp off, it
/// sleeps.
pub struct Cat {
    /// Columns between it and the right-hand end of its run.
    back: i32,
    walk: Option<Walk>,
    stroked: Option<Instant>,
}

impl Cat {
    pub fn new() -> Cat {
        Cat { back: 0, walk: None, stroked: None }
    }

    pub fn stroke(&mut self) {
        self.stroked = Some(Instant::now());
    }

    pub fn walking(&self) -> bool {
        self.walk.is_some()
    }

    /// How many columns back from the right-hand end of its run it is.
    pub fn back(&self) -> i32 {
        self.place().0
    }

    /// Sets off for a spot so many columns back from the right-hand end.
    pub fn go(&mut self, to: i32) {
        if to != self.back {
            self.walk = Some(Walk { from: self.back, to, since: Instant::now() });
        }
    }

    /// Where it is now, and how many steps into a walk.
    fn place(&self) -> (i32, u32) {
        match &self.walk {
            Some(w) => {
                let steps = (w.since.elapsed().as_millis() / STEP.as_millis()) as i32;
                let far = (w.to - w.from).abs();
                (w.from + (w.to - w.from).signum() * steps.min(far), steps as u32)
            }
            None => (self.back, 0),
        }
    }

    /// Sits down when it has got where it was going, and stays inside a
    /// run that may have grown shorter.
    pub fn settle(&mut self, run: i32) {
        if let Some(w) = &self.walk {
            let (at, _) = self.place();
            if at == w.to {
                self.back = at;
                self.walk = None;
            }
        }
        if self.walk.is_none() {
            self.back = self.back.clamp(0, run.max(0));
        }
    }

    /// The column it is at, when x is the right-hand end of its run.
    pub fn column(&self, x: i32) -> i32 {
        x - self.place().0
    }

    /// Draws the cat in a box H rows tall whose top is row y, standing as
    /// far back from x as it has walked.
    pub fn draw(&self, buf: &mut Buffer, x: i32, y: i32, t: f32, mood: &Mood) {
        let p = pal();
        let ink = |c: u8| match c {
            b'X' => Some(p.ink),
            b'o' => Some(p.paper),
            b'r' => Some(p.rubric),
            b's' => Some(p.faint),
            _ => None,
        };
        let (back, steps) = self.place();
        let x = x - back;
        let (top, floor) = (y * 2, (y + H) * 2);
        let purring = self.stroked.is_some_and(|at| at.elapsed() < PURR);
        if purring && self.walk.is_none() {
            let rise = self.stroked.map_or(0, |at| at.elapsed().as_millis() as i32 / 300).min(4);
            dots(buf, x + 10, top + 5 - rise, &HEART, p.paper, ink);
        }
        if let Some(w) = &self.walk {
            let step = GAIT[(steps % 2) as usize];
            if w.to > w.from {
                dots(buf, x + 1, floor - 8, &step, p.paper, ink);
            } else {
                let turned: Vec<String> = step.iter().map(|row| row.chars().rev().collect()).collect();
                let turned: Vec<&str> = turned.iter().map(String::as_str).collect();
                dots(buf, x - 5, floor - 8, &turned, p.paper, ink);
            }
            return;
        }
        if mood.asleep {
            let mut art = LOAF[usize::from(within(t, 3.8, 1.9, 3.8))];
            if mood.look.is_some() || purring {
                art[4] = PEEK;
            }
            dots(buf, x, floor - 8, &art, p.paper, ink);
            return;
        }
        let ears = if mood.uneasy {
            EARS[2]
        } else {
            EARS[usize::from(within(t, 23.0, 14.0, 14.15))]
        };
        // Its eyes follow what there is to look at: to one side when that
        // is well to the side of its head, and up when it is overhead.
        let (side, up) = match mood.look {
            Some((lx, ly)) => (((lx - (x + 5)) / 5).clamp(-1, 1), ly < y + 2),
            None => (0, false),
        };
        let eyes = if purring || (mood.look.is_none() && blink(t)) { FACE } else { EYES[(side + 1) as usize] };
        let (high, low) = if up { (eyes, FACE) } else { (FACE, eyes) };
        let flick = t % 13.3;
        let seat = SEAT[match flick {
            f if (4.0..4.2).contains(&f) || (4.6..4.8).contains(&f) => 1,
            f if (4.2..4.6).contains(&f) => 2,
            f if (9.5..9.75).contains(&f) => 1,
            _ => 0,
        }];
        let art =
            [ears[0], ears[1], FACE, FACE, high, low, NECK[0], NECK[1], seat[0], seat[1], seat[2], seat[3]];
        dots(buf, x, top, &art, p.paper, ink);
    }
}

/// The cat's head and nothing else, looking over the top of a line: for
/// rooms where it has no rule of its own to sit on. `py` is the row of
/// dots its ears reach. `side` turns its eyes, `flat` lays its ears back,
/// and it is drawn in one colour on another.
pub fn head(buf: &mut Buffer, x: i32, py: i32, t: f32, side: i32, flat: bool, (fur, bg): (Rgb, Rgb)) {
    let ears = EARS[if flat { 2 } else { 0 }];
    let eyes = if blink(t) { FACE } else { EYES[(side.clamp(-1, 1) + 1) as usize] };
    let art = [&ears[0][..11], &ears[1][..11], &FACE[..11], &eyes[..11], &FACE[..11]];
    dots(buf, x, py, &art, bg, |c| match c {
        b'X' => Some(fur),
        b'o' => Some(bg),
        _ => None,
    });
}

/// The cat asleep, for the foot of a last page. Its top is at row y.
pub fn asleep(buf: &mut Buffer, x: i32, y: i32, fur: Rgb, lids: Rgb, bg: Rgb) {
    dots(buf, x, y * 2, &LOAF[0], bg, |c| match c {
        b'X' => Some(fur),
        b's' => Some(lids),
        _ => None,
    });
}
