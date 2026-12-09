//! Keys, scale degrees, roman-numeral chords. Music is stored in degrees of
//! the section's key, so a key change moves every pitched layer together.

use serde::{Deserialize, Serialize};

use crate::legacy::theme::{key_pc, MAJOR, MINOR, NAMES};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub tonic: String,
    /// "major" | "minor" (open string; unknown modes read as major).
    pub mode: String,
}

impl Key {
    pub fn new(tonic: &str, mode: &str) -> Self {
        Key {
            tonic: tonic.into(),
            mode: mode.into(),
        }
    }
    /// A pitch class named as this key spells it: flats in the flat keys
    /// (F, Bb, Eb, Ab, Db, Gb major and their relative minors), sharps otherwise.
    pub fn spell(&self, pc: i32) -> &'static str {
        const FLATS: [&str; 12] = [
            "C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B",
        ];
        let major_pc = if self.minor() {
            (self.pc() + 3).rem_euclid(12)
        } else {
            self.pc()
        };
        let flat = self.tonic.contains('b') || [5, 10, 3, 8, 1, 6].contains(&major_pc);
        let i = pc.rem_euclid(12) as usize;
        if flat {
            FLATS[i]
        } else {
            NAMES[i]
        }
    }
    /// A scale degree with an accidental, spelled by letter: the degree's own
    /// letter plus a flat or sharp (bIII in Ab is Cb, #IV in E is A#). An
    /// accidental past one step falls back to `spell`.
    pub fn spell_degree(&self, deg: i32, acc: i32) -> String {
        const LETTERS: [(char, i32); 7] = [
            ('C', 0),
            ('D', 2),
            ('E', 4),
            ('F', 5),
            ('G', 7),
            ('A', 9),
            ('B', 11),
        ];
        let target = (self.pc() + self.degree_semis(deg) + acc).rem_euclid(12);
        let tonic_letter = self.tonic.chars().next().unwrap_or('C');
        let start = LETTERS
            .iter()
            .position(|l| l.0 == tonic_letter)
            .unwrap_or(0);
        let (letter, natural) = LETTERS[(start as i32 + deg - 1).rem_euclid(7) as usize];
        match (target - natural + 6).rem_euclid(12) - 6 {
            0 => letter.to_string(),
            -1 => format!("{letter}b"),
            1 => format!("{letter}#"),
            _ => self.spell(target).to_string(),
        }
    }
    pub fn pc(&self) -> i32 {
        key_pc(&self.tonic).unwrap_or(0) as i32
    }
    pub fn minor(&self) -> bool {
        self.mode == "minor"
    }
    pub fn scale(&self) -> [i32; 7] {
        let s = if self.minor() { MINOR } else { MAJOR };
        s.map(|x| x as i32)
    }
    pub fn label(&self) -> String {
        format!("{} {}", self.tonic, self.mode)
    }
    /// The key `semis` semitones away, same mode.
    pub fn moved(&self, semis: i32) -> Key {
        Key {
            tonic: NAMES[(self.pc() + semis).rem_euclid(12) as usize].into(),
            mode: self.mode.clone(),
        }
    }
    /// Semitones of a signed scale degree (1 = tonic, 8 = octave, 0 = the 7th below).
    pub fn degree_semis(&self, deg: i32) -> i32 {
        let (o, r) = ((deg - 1).div_euclid(7), (deg - 1).rem_euclid(7));
        12 * o + self.scale()[r as usize]
    }
    /// Nearest degree + accidental for a pitch relative to a tonic MIDI note.
    /// An out-of-scale pitch is kept as degree + accidental, never rounded away.
    pub fn to_degree(&self, semis_from_tonic: i32) -> (i32, i32) {
        let (o, r) = (
            semis_from_tonic.div_euclid(12),
            semis_from_tonic.rem_euclid(12),
        );
        let sc = self.scale();
        if let Some(i) = sc.iter().position(|&x| x == r) {
            return (7 * o + i as i32 + 1, 0);
        }
        // below the next scale tone → sharpen the lower one (raised 7th, #4)
        let i = sc.iter().rposition(|&x| x < r).unwrap_or(0);
        (7 * o + i as i32 + 1, r - sc[i])
    }
}

/// A chord as a roman numeral in the key: case = quality, `b`/`#` = altered root.
#[derive(Clone, Debug, PartialEq)]
pub struct Roman {
    pub degree: i32,
    pub acc: i32,
    pub minor: bool,
    pub dim: bool,
    /// A slash bass as a scale degree (and accidental) of the key: `I/7` is the
    /// tonic triad over the 7th, «Ab/G» in Ab. The upper voices stay the chord.
    pub bass: Option<(i32, i32)>,
}

const NUMERALS: [&str; 7] = ["I", "II", "III", "IV", "V", "VI", "VII"];

pub fn parse_roman(s: &str) -> Result<Roman, String> {
    let (s, bass) = match s.split_once('/') {
        Some((c, b)) => {
            let b = b.trim();
            let acc = b
                .chars()
                .take_while(|c| *c == 'b' || *c == '#')
                .map(|c| if c == 'b' { -1 } else { 1 })
                .sum::<i32>();
            let d: i32 = b
                .trim_start_matches(['b', '#'])
                .parse()
                .map_err(|_| format!("slash bass «{b}» is a scale degree, «I/7»"))?;
            if !(1..=7).contains(&d) {
                return Err(format!("slash bass «{b}»: a degree 1..7"));
            }
            (c, Some((d, acc)))
        }
        None => (s, None),
    };
    let mut t = s.trim();
    let mut acc = 0;
    while let Some(c) = t.chars().next() {
        match c {
            'b' if t.len() > 1 && t[1..].starts_with(|c: char| "IViv".contains(c)) => acc -= 1,
            '#' => acc += 1,
            _ => break,
        }
        t = &t[1..];
    }
    let dim = t.ends_with('°') || t.ends_with("dim") || t.ends_with('o');
    let core: String = t.chars().take_while(|c| "IViv".contains(*c)).collect();
    if core.is_empty() {
        return Err(format!("not a roman numeral: «{s}»"));
    }
    let up = core.to_uppercase();
    let degree = NUMERALS
        .iter()
        .position(|n| *n == up)
        .ok_or_else(|| format!("not a roman numeral: «{s}»"))? as i32
        + 1;
    let minor = core.chars().all(|c| c.is_lowercase());
    Ok(Roman {
        degree,
        acc,
        minor,
        dim,
        bass,
    })
}

impl Roman {
    pub fn root_pc(&self, key: &Key) -> i32 {
        (key.pc() + key.degree_semis(self.degree) + self.acc).rem_euclid(12)
    }
    /// Pitch classes of the triad.
    pub fn pcs(&self, key: &Key) -> [i32; 3] {
        let r = self.root_pc(key);
        let third = if self.minor || self.dim { 3 } else { 4 };
        let fifth = if self.dim { 6 } else { 7 };
        [r, (r + third) % 12, (r + fifth) % 12]
    }
    pub fn name(&self, key: &Key) -> String {
        let q = if self.dim {
            "dim"
        } else if self.minor {
            "m"
        } else {
            ""
        };
        let slash = self
            .bass
            .map(|(d, a)| format!("/{}", key.spell_degree(d, a)))
            .unwrap_or_default();
        format!("{}{q}{slash}", key.spell_degree(self.degree, self.acc))
    }
    /// The lowest note as a scale degree: the slash bass, else the root.
    pub fn bass_degree(&self) -> (i32, i32) {
        self.bass.unwrap_or((self.degree, self.acc))
    }
    /// Function label for agents: tonic / subdominant / dominant / colour.
    pub fn label(&self) -> &'static str {
        match (self.degree, self.acc) {
            (1, 0) => "tonic",
            (4, 0) | (2, 0) => "subdominant",
            (5, 0) | (7, 0) => "dominant",
            (6, 0) | (3, 0) => "tonic substitute",
            _ => "borrowed",
        }
    }
    pub fn to_string_in(&self) -> String {
        let acc = if self.acc < 0 {
            "b".repeat((-self.acc) as usize)
        } else {
            "#".repeat(self.acc as usize)
        };
        let n = NUMERALS[(self.degree - 1) as usize];
        let n = if self.minor || self.dim {
            n.to_lowercase()
        } else {
            n.to_string()
        };
        let slash = match self.bass {
            Some((d, a)) => format!(
                "/{}{d}",
                if a < 0 {
                    "b".repeat((-a) as usize)
                } else {
                    "#".repeat(a as usize)
                }
            ),
            None => String::new(),
        };
        format!("{acc}{n}{}{slash}", if self.dim { "°" } else { "" })
    }
}

/// A chord name ("Dm", "A#") in a key → its roman numeral.
pub fn roman_of_name(name: &str, key: &Key) -> Result<String, String> {
    let (name, bass) = match name.split_once('/') {
        Some((c, b)) => {
            let pc = key_pc(b.trim())
                .map_err(|_| format!("slash bass «{b}» in «{name}» is not a note"))?;
            let (d, a) = key.to_degree((pc as i32 - key.pc()).rem_euclid(12));
            (c, Some(((d - 1).rem_euclid(7) + 1, a)))
        }
        None => (name, None),
    };
    let (root, minor) = crate::legacy::theme::parse_chord(name)?;
    let rel = (root as i32 - key.pc()).rem_euclid(12);
    let (deg, acc) = key.to_degree(rel);
    let deg = (deg - 1).rem_euclid(7) + 1;
    let r = Roman {
        degree: deg,
        acc,
        minor,
        dim: false,
        bass,
    };
    Ok(r.to_string_in())
}

/// The key a set of notes is most likely in (Krumhansl–Kessler profiles,
/// durations as weights). `None` when there are no pitched notes.
pub fn estimate_key(notes: &[(i32, f64)]) -> Option<Key> {
    const MAJ: [f64; 12] = [
        6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
    ];
    const MIN: [f64; 12] = [
        6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
    ];
    const NAMES: [&str; 12] = [
        "C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
    ];
    let mut h = [0.0f64; 12];
    for &(p, d) in notes {
        h[p.rem_euclid(12) as usize] += d.max(0.0);
    }
    if h.iter().sum::<f64>() <= 0.0 {
        return None;
    }
    let corr = |prof: &[f64; 12], t: usize| {
        let mx = h.iter().sum::<f64>() / 12.0;
        let my = prof.iter().sum::<f64>() / 12.0;
        let (mut n, mut a, mut b) = (0.0, 0.0, 0.0);
        for i in 0..12 {
            let x = h[(i + t) % 12] - mx;
            let y = prof[i] - my;
            n += x * y;
            a += x * x;
            b += y * y;
        }
        n / (a * b).sqrt().max(1e-12)
    };
    let mut best = (f64::MIN, 0, "major");
    for t in 0..12 {
        for (prof, mode) in [(&MAJ, "major"), (&MIN, "minor")] {
            let c = corr(prof, t);
            if c > best.0 {
                best = (c, t, mode);
            }
        }
    }
    Some(Key::new(NAMES[best.1], best.2))
}

#[cfg(test)]
mod estimate_tests {
    use super::*;
    #[test]
    fn a_minor_scale_and_triads_read_as_a_minor_and_c_major_as_c() {
        let am: Vec<(i32, f64)> = [57, 60, 64, 57, 60, 64, 69, 62, 65, 69, 64, 68, 71, 57]
            .iter()
            .map(|p| (*p, 1.0))
            .collect();
        let k = estimate_key(&am).unwrap();
        assert_eq!((k.tonic.as_str(), k.mode.as_str()), ("A", "minor"));
        let c: Vec<(i32, f64)> = [60, 64, 67, 60, 65, 69, 67, 71, 74, 60, 64, 67]
            .iter()
            .map(|p| (*p, 1.0))
            .collect();
        let k = estimate_key(&c).unwrap();
        assert_eq!((k.tonic.as_str(), k.mode.as_str()), ("C", "major"));
        assert!(estimate_key(&[]).is_none());
    }
}

#[cfg(test)]
mod slash_tests {
    use super::*;
    #[test]
    fn a_pedal_over_a_walking_bass_reads_and_writes_as_slash_chords() {
        let k = Key::new("Ab", "major");
        assert_eq!(roman_of_name("Ab/G", &k).unwrap(), "I/7");
        assert_eq!(roman_of_name("Ab/Db", &k).unwrap(), "I/4");
        let r = parse_roman("I/7").unwrap();
        assert_eq!(r.pcs(&k), parse_roman("I").unwrap().pcs(&k));
        assert_eq!(r.bass_degree(), (7, 0));
        assert_eq!(r.name(&k), "Ab/G");
        assert_eq!(parse_roman("V").unwrap().name(&Key::new("D", "minor")), "A");
        assert_eq!(
            parse_roman("VI").unwrap().name(&Key::new("D", "minor")),
            "Bb"
        );
        assert_eq!(parse_roman("V").unwrap().bass_degree(), (5, 0));
        assert!(parse_roman("I/9").is_err());
    }

    #[test]
    fn borrowed_chords_are_spelled_by_letter_in_their_key() {
        let name = |r: &str, k: &Key| parse_roman(r).unwrap().name(k);
        let ab = Key::new("Ab", "major");
        assert_eq!(name("bIII", &ab), "Cb");
        assert_eq!(name("bVI", &ab), "Fb");
        assert_eq!(name("bVII", &Key::new("F", "major")), "Eb");
        assert_eq!(name("#IV", &Key::new("E", "major")), "A#");
        assert_eq!(name("bVII", &Key::new("D", "major")), "C");
        // the spelled names read back to the same pitch class
        let (pc, _) = crate::legacy::theme::parse_chord("Cb").unwrap();
        assert_eq!(pc as i32, parse_roman("bIII").unwrap().root_pc(&ab));
    }
}
