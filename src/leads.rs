use crate::catalog::Catalog;
use crate::dice::Dice;

/// Things worth looking for, when nothing in particular is wanted. Each is
/// typed into the catalog just as it stands here, and finds at least four
/// books of which the first few are good ones. That was so of the catalog
/// of December 2026, and the test at the foot of this file will say whether
/// it still is.
const LEADS: [&str; 88] = [
    // By water.
    "lighthouses",
    "smugglers",
    "whaling",
    "buccaneers",
    "clipper ships",
    "mutiny of the bounty",
    "house-boat",
    "mermaids",
    "buried treasure",
    // A long way off.
    "arctic",
    "antarctic",
    "tibet",
    "sahara",
    "patagonia",
    "orinoco",
    "ancient egypt",
    "mountaineering",
    "old japan",
    "pompeii",
    "stonehenge",
    "mayas",
    // Overhead.
    "balloons",
    "comets",
    "telescopes",
    "weather",
    "voyage to the moon",
    "martians",
    // Things that never were, or not yet.
    "atlantis",
    "utopias",
    "robots",
    "dragons",
    "goblins",
    "perpetual motion",
    "phrenology",
    "alchemy",
    "witchcraft",
    "fortune telling",
    // Things to be good at.
    "how to keep bees",
    "conjuring",
    "chess",
    "ciphers",
    "falconry",
    "woodcraft",
    "etiquette",
    "idleness",
    // Things to look at closely.
    "volcanoes",
    "microscope",
    "mushrooms",
    "orchids",
    "old gardens",
    "clocks",
    "stradivari",
    "signboards",
    "japanese prints",
    "illuminated manuscripts",
    // At table.
    "cheese",
    "chocolate",
    "early cookery",
    // Words.
    "slang",
    "riddles",
    "nonsense",
    "epitaphs",
    "love letters",
    "chinese poems",
    // After dark.
    "ghost stories",
    "haunted houses",
    "vampires",
    "werewolves",
    "poisons",
    "burglars",
    "highwaymen",
    "sherlock",
    "arsene lupin",
    // By the fire.
    "icelandic sagas",
    "japanese fairy tales",
    "irish fairy tales",
    "russian fairy tales",
    "african folk tales",
    "kalevala",
    "reynard the fox",
    "samurai",
    // People.
    "pepys",
    "cagliostro",
    "lafcadio hearn",
    "hermits",
    // In other words.
    "esperanto",
    "verne in french",
    "kafka in german",
];

/// How many are offered at a time, when there is room for them.
const HANDFUL: usize = 8;

/// One of them, and what there turned out to be.
pub struct Lead {
    pub words: &'static str,
    /// How many books it finds, once that is known.
    pub found: Option<usize>,
    /// The title of one of the first few of them.
    pub such_as: String,
    /// Counted in the catalog as it is now.
    counted: bool,
}

/// The whole pile, dealt a handful to a visit. Nothing comes round again
/// until the pile runs out, nor then if it was there a visit ago.
pub struct Leads {
    pile: Vec<&'static str>,
    pub hand: Vec<Lead>,
    dice: Dice,
}

impl Leads {
    pub fn new() -> Leads {
        Leads { pile: Vec::new(), hand: Vec::new(), dice: Dice::new() }
    }

    pub fn deal(&mut self) {
        let before = std::mem::take(&mut self.hand);
        while self.hand.len() < HANDFUL {
            if self.pile.is_empty() {
                let held = |w: &&str| before.iter().chain(&self.hand).any(|l| l.words == *w);
                self.pile = LEADS.iter().copied().filter(|w| !held(w)).collect();
            }
            let at = self.dice.roll(0, self.pile.len() as i32 - 1) as usize;
            let words = self.pile.swap_remove(at);
            self.hand.push(Lead { words, found: None, such_as: String::new(), counted: false });
        }
    }

    /// Counts what the next of them finds, and says whether there was one
    /// still to be counted.
    pub fn count(&mut self, cat: &Catalog) -> bool {
        let Some(lead) = self.hand.iter_mut().find(|l| !l.counted) else { return false };
        let found = cat.search(lead.words, 300);
        lead.counted = true;
        lead.found = Some(found.len());
        // A title that says no more than the lead does is no news.
        let telling: Vec<&str> =
            found.iter().take(4).map(|&i| cat.cards[i].title.as_str()).filter(|t| !t.eq_ignore_ascii_case(lead.words)).collect();
        if !telling.contains(&lead.such_as.as_str()) {
            let any = self.dice.roll(0, telling.len() as i32 - 1).max(0) as usize;
            lead.such_as = telling.get(any).copied().unwrap_or("").to_string();
        }
        true
    }

    /// The catalog has changed, so they are all to be counted again. What
    /// is known of them stands until they are.
    pub fn recount(&mut self) {
        self.hand.iter_mut().for_each(|l| l.counted = false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wants the real catalog, and says what each lead finds:
    /// FROND_HOME=... cargo test --release leads_find -- --ignored --nocapture
    #[test]
    #[ignore]
    fn leads_find_enough() {
        let cat = Catalog::load().unwrap();
        for words in LEADS {
            let found = cat.search(words, 300);
            let first: Vec<&str> = found.iter().take(4).map(|&i| cat.cards[i].title.as_str()).collect();
            println!("{words} ({}): {}", found.len(), first.join(" | "));
            assert!(found.len() >= 4, "{words} finds only {}", found.len());
        }
    }

    #[test]
    fn nothing_is_offered_twice_running() {
        let mut leads = Leads::new();
        let mut before: Vec<&str> = Vec::new();
        for _ in 0..40 {
            leads.deal();
            let mut now: Vec<&str> = leads.hand.iter().map(|l| l.words).collect();
            assert_eq!(now.len(), HANDFUL);
            assert!(now.iter().all(|w| !before.contains(w)));
            let all = now.clone();
            now.sort();
            now.dedup();
            assert_eq!(now.len(), HANDFUL);
            before = all;
        }
    }
}
