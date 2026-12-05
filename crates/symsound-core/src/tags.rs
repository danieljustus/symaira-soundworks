//! Audio tags: the names engines perform, in English, and German names for them.
//!
//! Every engine that performs tags reads English, whatever language is spoken
//! (ElevenLabs v3, Seed TTS 3.0, Fish Audio Drama 3). The canonical list is the
//! one Seed TTS 3.0 documents, because it is exact: that engine drops any other
//! word in brackets without saying so. A script may use the English name or a
//! German alias; the engine always gets the English name, and the clip key
//! hashes it, so `[lacht]` and `[laughs]` give the same clip.

/// Feelings and delivery that hold until the next tag, and sounds made once.
pub const CANONICAL: &[&str] = &[
    // Emotion
    "happy",
    "excited",
    "bored",
    "sad",
    "distressed",
    "angry",
    "nervous",
    "fearful",
    "panicked",
    "surprised",
    "disgusted",
    "curious",
    "puzzled",
    "confident",
    "serious",
    "commanding",
    "pleading",
    "reassuring",
    "sarcastic",
    "laughing",
    "crying",
    "disappointed",
    "hopeless",
    "desperate",
    "frustrated",
    "worried",
    "embarrassed",
    "guilty",
    "thoughtful",
    "sympathetic",
    "indifferent",
    // Delivery
    "very low pitch",
    "low pitch",
    "high pitch",
    "very high pitch",
    "very slow",
    "slow",
    "fast",
    "very fast",
    "very quiet",
    "quiet",
    "loud",
    "very loud",
    "hurried",
    "stammering",
    "whispering",
    "soft",
    "shouting",
    "muttering",
    "weak",
    "tired",
    "in pain",
    "panting",
    "trembling",
    // Vocal sounds
    "laughs",
    "chuckles",
    "giggles",
    "whimpers",
    "cries",
    "sobs",
    "wails",
    "screams",
    "scoffs",
    "inhales",
    "inhales deeply",
    "gasps",
    "exhales",
    "exhales sharply",
    "sighs",
    "pants",
    "wheezing",
    "clears throat",
    "coughs",
    "grunts",
    "groans",
    "sniffs",
    "sneezes",
    "smacks lips",
    "clicks tongue",
    "yawns",
    "laughing hysterically",
    "swallows",
];

/// German name, English name.
const GERMAN: &[(&str, &str)] = &[
    // Emotion
    ("fröhlich", "happy"),
    ("glücklich", "happy"),
    ("aufgeregt", "excited"),
    ("begeistert", "excited"),
    ("gelangweilt", "bored"),
    ("traurig", "sad"),
    ("bedrückt", "distressed"),
    ("wütend", "angry"),
    ("verärgert", "angry"),
    ("nervös", "nervous"),
    ("ängstlich", "fearful"),
    ("panisch", "panicked"),
    ("überrascht", "surprised"),
    ("angewidert", "disgusted"),
    ("neugierig", "curious"),
    ("verwirrt", "puzzled"),
    ("ratlos", "puzzled"),
    ("selbstbewusst", "confident"),
    ("selbstsicher", "confident"),
    ("ernst", "serious"),
    ("befehlend", "commanding"),
    ("flehend", "pleading"),
    ("beruhigend", "reassuring"),
    ("sarkastisch", "sarcastic"),
    ("lachend", "laughing"),
    ("weinend", "crying"),
    ("enttäuscht", "disappointed"),
    ("hoffnungslos", "hopeless"),
    ("verzweifelt", "desperate"),
    ("frustriert", "frustrated"),
    ("besorgt", "worried"),
    ("verlegen", "embarrassed"),
    ("schuldbewusst", "guilty"),
    ("nachdenklich", "thoughtful"),
    ("mitfühlend", "sympathetic"),
    ("gleichgültig", "indifferent"),
    // Delivery
    ("sehr tief", "very low pitch"),
    ("tief", "low pitch"),
    ("hoch", "high pitch"),
    ("sehr hoch", "very high pitch"),
    ("sehr langsam", "very slow"),
    ("langsam", "slow"),
    ("schnell", "fast"),
    ("sehr schnell", "very fast"),
    ("sehr leise", "very quiet"),
    ("leise", "quiet"),
    ("laut", "loud"),
    ("sehr laut", "very loud"),
    ("hastig", "hurried"),
    ("stotternd", "stammering"),
    ("stottert", "stammering"),
    ("flüsternd", "whispering"),
    ("flüstert", "whispering"),
    ("sanft", "soft"),
    ("brüllend", "shouting"),
    ("brüllt", "shouting"),
    ("murmelnd", "muttering"),
    ("murmelt", "muttering"),
    ("schwach", "weak"),
    ("müde", "tired"),
    ("unter schmerzen", "in pain"),
    ("keuchend", "panting"),
    ("zitternd", "trembling"),
    // Vocal sounds
    ("lacht", "laughs"),
    ("lacht leise", "chuckles"),
    ("schmunzelt", "chuckles"),
    ("kichert", "giggles"),
    ("wimmert", "whimpers"),
    ("weint", "cries"),
    ("schluchzt", "sobs"),
    ("heult", "wails"),
    ("schreit", "screams"),
    ("schnaubt", "scoffs"),
    ("atmet ein", "inhales"),
    ("atmet tief ein", "inhales deeply"),
    ("schnappt nach luft", "gasps"),
    ("atmet aus", "exhales"),
    ("atmet scharf aus", "exhales sharply"),
    ("seufzt", "sighs"),
    ("keucht", "pants"),
    ("hechelt", "pants"),
    ("röchelt", "wheezing"),
    ("räuspert sich", "clears throat"),
    ("hustet", "coughs"),
    ("grunzt", "grunts"),
    ("stöhnt", "groans"),
    ("schnieft", "sniffs"),
    ("niest", "sneezes"),
    ("schmatzt", "smacks lips"),
    ("schnalzt", "clicks tongue"),
    ("gähnt", "yawns"),
    ("lacht hysterisch", "laughing hysterically"),
    ("schluckt", "swallows"),
];

/// The English name of a tag written in English or German, or `None` when it
/// is in neither list. Case and spacing do not matter.
#[must_use]
pub fn canonical(tag: &str) -> Option<&'static str> {
    let tag = tag
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    CANONICAL
        .iter()
        .copied()
        .find(|name| *name == tag)
        .or_else(|| {
            GERMAN
                .iter()
                .find(|(german, _)| *german == tag)
                .map(|(_, english)| *english)
        })
}

/// Maps known German tag names inside a comma-separated `{direction}` to their
/// canonical English names while leaving unrecognized free-text parts as written.
#[must_use]
pub fn normalize_direction(style: &str) -> String {
    style
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| canonical(part).unwrap_or(part))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_german_and_unknown() {
        assert_eq!(canonical("laughs"), Some("laughs"));
        assert_eq!(canonical("Clears  Throat"), Some("clears throat"));
        assert_eq!(canonical("lacht"), Some("laughs"));
        assert_eq!(canonical("Räuspert sich"), Some("clears throat"));
        assert_eq!(canonical("strong French accent"), None);
    }

    #[test]
    fn direction_maps_known_german_tags_and_keeps_free_text() {
        assert_eq!(normalize_direction("flüsternd"), "whispering");
        assert_eq!(normalize_direction("leise, besorgt"), "quiet, worried");
        assert_eq!(
            normalize_direction("leise, mit warmem Unterton"),
            "quiet, mit warmem Unterton"
        );
    }

    #[test]
    fn lists_are_consistent() {
        assert_eq!(CANONICAL.len(), 82, "Seed TTS 3.0 documents 82 tags");
        for (german, english) in GERMAN {
            assert!(CANONICAL.contains(english), "{german} -> {english}");
            assert_eq!(*german, german.to_lowercase());
            assert!(!CANONICAL.contains(german), "{german} is also English");
        }
        let mut seen = std::collections::HashSet::new();
        for name in CANONICAL.iter().chain(GERMAN.iter().map(|(g, _)| g)) {
            assert!(seen.insert(*name), "{name} twice");
        }
    }
}
