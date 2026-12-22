use std::sync::OnceLock;

/// Lines that somebody wrote on a certain day of the year, a few for each
/// day, one to a row: the day, the year, the book's number at Project
/// Gutenberg, what sort of book, who wrote it, and the words.
const PAGES: &str = include_str!("days.tsv");

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort {
    Diary,
    Letter,
    Voyage,
    Novel,
}

/// A few lines written on this day of some other year.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Leaf {
    pub month: u8,
    pub day: u8,
    pub year: u16,
    pub book: u32,
    pub sort: Sort,
    pub who: &'static str,
    pub words: &'static str,
}

impl Leaf {
    fn read(row: &'static str) -> Option<Leaf> {
        let mut f = row.split('\t');
        let when = f.next()?;
        let (month, day) = (when.get(..2)?.parse().ok()?, when.get(2..)?.parse().ok()?);
        let (year, book) = (f.next()?.parse().ok()?, f.next()?.parse().ok()?);
        let sort = match f.next()? {
            "diary" => Sort::Diary,
            "letter" => Sort::Letter,
            "voyage" => Sort::Voyage,
            "novel" => Sort::Novel,
            _ => return None,
        };
        Some(Leaf { month, day, year, book, sort, who: f.next()?, words: f.next()? })
    }

    /// What may be said of it before it is opened: when, and no more. In
    /// a narrow window, not even what it is from.
    pub fn riddle(&self, room: usize) -> String {
        let whole = match self.sort {
            Sort::Diary => format!("Written on this day in {}.", self.year),
            Sort::Letter => format!("From a letter written on this day in {}.", self.year),
            Sort::Voyage => format!("Set down far from home, on this day in {}.", self.year),
            Sort::Novel => format!("From this day in a novel of {}.", self.year),
        };
        if crate::paint::width(&whole) <= room { whole } else { format!("On this day in {}.", self.year) }
    }

    /// The same, once there is nothing left to give away.
    pub fn told(&self) -> String {
        match self.sort {
            Sort::Novel => format!("{}, on this day.", self.who),
            _ => format!("{}, on this day in {}.", self.who, self.year),
        }
    }
}

impl Leaf {
    /// Whose words they are and when they were written, to stand over the
    /// page they are on.
    pub fn signed(&self) -> String {
        format!("{}. {}.", self.who, self.dated())
    }

    /// The day, and the year if it was one that really was.
    pub fn dated(&self) -> String {
        let date = Date { year: self.year as i32, month: self.month, day: self.day };
        match self.sort {
            Sort::Novel => date.name(),
            _ => format!("{} {}", date.name(), self.year),
        }
    }
}

/// The leaf that certain words in a book are, if they are one.
pub fn known(book: u32, words: &str) -> Option<&'static Leaf> {
    all().iter().find(|l| l.book == book && l.words == words)
}

pub fn all() -> &'static [Leaf] {
    static ALL: OnceLock<Vec<Leaf>> = OnceLock::new();
    ALL.get_or_init(|| PAGES.lines().filter_map(Leaf::read).collect())
}

/// A day on the calendar, where the reader is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
    "December",
];

impl Date {
    /// Today by the clock on the wall, not the one at Greenwich.
    pub fn today() -> Date {
        // Both calls only fill in what they are handed, and a clock that
        // cannot be read leaves the first day of 1970.
        let mut at: libc::tm = unsafe { std::mem::zeroed() };
        at.tm_mday = 1;
        at.tm_year = 70;
        unsafe {
            let now = libc::time(std::ptr::null_mut());
            libc::localtime_r(&now, &mut at);
        }
        Date { year: at.tm_year + 1900, month: at.tm_mon as u8 + 1, day: at.tm_mday as u8 }
    }

    pub fn name(&self) -> String {
        format!("{} {}", self.day, MONTHS[(self.month as usize).clamp(1, 12) - 1])
    }

    pub fn read(stamp: &str) -> Option<Date> {
        let mut f = stamp.split('-');
        let d = Date { year: f.next()?.parse().ok()?, month: f.next()?.parse().ok()?, day: f.next()?.parse().ok()? };
        ((1..=12).contains(&d.month) && (1..=31).contains(&d.day)).then_some(d)
    }

    /// The date in full, as it is kept on the disk.
    pub fn stamp(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// What was written on this day. A different one comes first each
    /// year, so that no two Christmases are the same.
    pub fn leaves(&self) -> Vec<Leaf> {
        let mut found: Vec<Leaf> = all().iter().filter(|l| (l.month, l.day) == (self.month, self.day)).copied().collect();
        if !found.is_empty() {
            let turn = self.year.rem_euclid(found.len() as i32) as usize;
            found.rotate_left(turn);
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_can_be_read() {
        assert_eq!(all().len(), PAGES.lines().count());
    }

    #[test]
    fn every_day_has_a_leaf() {
        const LONG: [u8; 12] = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        for (m, long) in LONG.iter().enumerate() {
            for day in 1..=*long {
                let date = Date { year: 2024, month: m as u8 + 1, day };
                assert!(!date.leaves().is_empty(), "nothing for {}", date.name());
            }
        }
    }

    #[test]
    fn the_first_leaf_changes_with_the_year() {
        let on = |year| Date { year, month: 12, day: 22 }.leaves();
        let (a, b) = (on(2026), on(2027));
        assert_eq!(a.len(), b.len());
        assert!(a.len() < 2 || a[0] != b[0]);
    }
}
