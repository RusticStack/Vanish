//! What thread search remembers of the opens of a thread (`recordThreadOpen`): how often it was
//! opened, weighted by age, and the queries it was picked for.

use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::is_combining_mark;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ThreadOpens, OrchestrationV2ThreadOpensPicksItem,
};

use crate::decide::text;

const DAY_MS: f64 = 86_400_000.0;
/// The weight of an open halves in this time.
const HALF_LIFE_MS: f64 = 14.0 * DAY_MS;
/// Opens closer together count once.
const DEDUPE_MS: f64 = 600_000.0;
const PICK_WINDOW_MS: f64 = 21.0 * DAY_MS;
const PICK_LIMIT: usize = 3;
/// In UTF-16 units, as clients cut the query they compare.
const PICK_MAX_LENGTH: usize = 32;

/// A letter without its case and accents, when one UTF-16 unit is left of it.
fn fold(character: char) -> char {
    if character.is_ascii() || character.len_utf16() > 1 {
        return character;
    }
    let folded: String = character
        .nfkd()
        .filter(|part| !is_combining_mark(*part))
        .collect::<String>()
        .to_lowercase();
    let mut rest = folded.chars();
    match (rest.next(), rest.next()) {
        (Some(only), None) if only.len_utf16() == 1 => match only {
            'ς' => 'σ',
            '‘' | '’' => '\'',
            'ł' => 'l',
            'ø' => 'o',
            'đ' | 'ð' => 'd',
            'ħ' => 'h',
            'ı' => 'i',
            other => other,
        },
        _ => character,
    }
}

/// A query as a pick is stored and compared: without its quotes, folded and cut.
fn picked(query: &str) -> String {
    let query = query.trim_matches(|character: char| {
        character.is_whitespace() || "\"'`“”‘’".contains(character)
    });
    let folded: String = query.nfc().map(fold).collect::<String>().to_lowercase();
    let words = text::collapse_whitespace(&folded);
    text::utf16_prefix(words.trim(), PICK_MAX_LENGTH)
        .trim()
        .to_owned()
}

/// The opens after one at `now`. `query` is what the user searched for, if they did.
pub(super) fn record(
    previous: Option<&OrchestrationV2ThreadOpens>,
    now: DateTimeUtc,
    query: &str,
) -> OrchestrationV2ThreadOpens {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a time in milliseconds is below 2^53"
    )]
    let at = now.epoch_millis() as f64;
    let pick = picked(query);
    let mut picks: Vec<OrchestrationV2ThreadOpensPicksItem> = previous
        .map(|previous| previous.picks.clone())
        .unwrap_or_default();
    picks.retain(|earlier| at - earlier.at <= PICK_WINDOW_MS);
    if !pick.is_empty() {
        picks.retain(|earlier| earlier.query != pick);
        picks.insert(0, OrchestrationV2ThreadOpensPicksItem { query: pick, at });
        picks.truncate(PICK_LIMIT);
    }
    let Some(previous) = previous else {
        return OrchestrationV2ThreadOpens {
            opened_at: at,
            scored_at: None,
            score: 1.0,
            picks,
        };
    };
    let opened_at = previous.opened_at.max(at);
    let scored_at = previous.scored_at.unwrap_or(previous.opened_at);
    let differs = |time: f64| (time.to_bits() != opened_at.to_bits()).then_some(time);
    if at - scored_at < DEDUPE_MS {
        return OrchestrationV2ThreadOpens {
            opened_at,
            scored_at: differs(scored_at).or(previous.scored_at),
            score: previous.score,
            picks,
        };
    }
    let age = (at - scored_at).max(0.0);
    OrchestrationV2ThreadOpens {
        opened_at,
        scored_at: differs(at),
        score: previous.score * (-age / HALF_LIFE_MS).exp2() + 1.0,
        picks,
    }
}

#[cfg(test)]
mod tests {
    use super::picked;

    #[test]
    fn a_pick_is_folded_and_cut_as_the_client_compares_it() {
        assert_eq!(picked("  \"Fix   Sídebar’s\" "), "fix sidebar's");
        assert_eq!(picked("ŁÓDŹ ß"), "lodz ß");
        assert_eq!(picked(&format!("{}😀b", "a".repeat(31))), "a".repeat(31));
        assert_eq!(picked("\"'"), "");
    }
}
