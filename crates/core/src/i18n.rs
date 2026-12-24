//! Dutch for the text sofa's own windows and the agent's messages show. The English text is
//! the key: [`tr`] gives its Dutch, or the English itself when there is none. Logs stay
//! English. The launcher has its own table (`crates/shell/src/nl.ts`), and so has the setup
//! (`crates/setup/ui/nl.js`).

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Globalization::GetUserDefaultUILanguage;

use crate::settings::Language;

const NL: &[(&str, &str)] = &[
    // Tray menu.
    ("Open sofa", "sofa openen"),
    ("Stripped mode (no launcher)", "Kale modus (geen launcher)"),
    ("Run at logon", "Starten bij aanmelden"),
    ("Sleep", "Slaapstand"),
    ("Restart", "Opnieuw opstarten"),
    ("Shut down", "Afsluiten"),
    ("Quit sofa", "sofa sluiten"),
    // Keyboard and PIN pad.
    ("Space", "Spatie"),
    ("Enter your PIN", "Voer je pincode in"),
    ("Select", "Kiezen"),
    ("Hide", "Verbergen"),
    // Messages the agent sends to the launcher.
    (
        "The TV did not allow sofa. Try again and choose Allow on the TV.",
        "De tv heeft sofa niet toegelaten. Probeer het opnieuw en kies Toestaan op de tv.",
    ),
    (
        "No answer from the TV in time. Is it on?",
        "De tv gaf niet op tijd antwoord. Staat hij aan?",
    ),
    ("sofa has no data folder", "sofa heeft geen gegevensmap"),
    (
        "SteamGridDB did not accept this key (or could not be reached)",
        "SteamGridDB accepteert deze sleutel niet (of is niet bereikbaar)",
    ),
    (
        "The key could not be saved",
        "De sleutel kon niet worden opgeslagen",
    ),
    (
        "No SteamGridDB key set",
        "Er is geen SteamGridDB-sleutel ingesteld",
    ),
    (
        "SteamGridDB not reachable",
        "SteamGridDB is niet bereikbaar",
    ),
    (
        "The setup did not start",
        "Het installatieprogramma startte niet",
    ),
    (
        "The setup closed early, see the log",
        "Het installatieprogramma stopte te vroeg, zie het logboek",
    ),
];

static DUTCH: AtomicBool = AtomicBool::new(false);

impl Language {
    /// Whether text is shown in Dutch, with Windows' display language for [`Language::Auto`].
    pub fn is_dutch(self) -> bool {
        /// `LANG_DUTCH`, the low ten bits of a language id (Netherlands and Belgium alike).
        const LANG_DUTCH: u16 = 0x13;
        match self {
            Self::Auto => {
                // SAFETY: no arguments, only returns the id.
                let id = unsafe { GetUserDefaultUILanguage() };
                id & 0x3ff == LANG_DUTCH
            }
            Self::En => false,
            Self::Nl => true,
        }
    }
}

/// The language [`tr`] gives from now on, in this process.
pub fn set_dutch(dutch: bool) {
    DUTCH.store(dutch, Ordering::Relaxed);
}

pub fn dutch() -> bool {
    DUTCH.load(Ordering::Relaxed)
}

/// `english` in the language in use. Pass a literal: the test below looks for them.
pub fn tr(english: &'static str) -> &'static str {
    if dutch() { in_dutch(english) } else { english }
}

fn in_dutch(english: &'static str) -> &'static str {
    NL.iter()
        .find(|(en, _)| *en == english)
        .map_or(english, |(_, nl)| nl)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::*;

    /// The literals passed to `tr(` in the Rust sources under `dir`.
    fn used(dir: &Path, found: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if !path.ends_with("node_modules") {
                    used(&path, found);
                }
            } else if path.extension().is_some_and(|e| e == "rs") && !path.ends_with("i18n.rs") {
                let source = std::fs::read_to_string(&path).unwrap();
                for (at, call) in source.match_indices("tr(") {
                    if source[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    if let Some(text) = source[at + call.len()..].trim_start().strip_prefix('"') {
                        found.insert(text[..text.find('"').unwrap()].to_owned());
                    }
                }
            }
        }
    }

    #[test]
    fn every_text_is_in_both_languages() {
        let mut english = BTreeSet::new();
        used(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join(".."),
            &mut english,
        );
        let dutch: BTreeSet<String> = NL.iter().map(|(en, _)| (*en).to_owned()).collect();
        let no_dutch: Vec<_> = english.difference(&dutch).collect();
        let no_english: Vec<_> = dutch.difference(&english).collect();
        assert!(no_dutch.is_empty(), "no Dutch for {no_dutch:?}");
        assert!(no_english.is_empty(), "no longer used: {no_english:?}");
        assert_eq!(dutch.len(), NL.len(), "a text is in the table twice");
        assert!(NL.iter().all(|(_, nl)| !nl.trim().is_empty()));
    }

    #[test]
    fn falls_back_to_english() {
        assert_eq!(in_dutch("Restart"), "Opnieuw opstarten");
        assert_eq!(in_dutch("Not in the table"), "Not in the table");
    }

    #[test]
    fn a_chosen_language_wins_over_windows() {
        assert!(Language::Nl.is_dutch());
        assert!(!Language::En.is_dutch());
    }
}
