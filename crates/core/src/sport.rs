//! Table-driven mapping of each source's sport strings to a [`SportFamily`].
//!
//! Matching is on a normalised key (lowercase ASCII letters and digits only), so
//! `"TrailRun"`, `"trail run"` and `"Trail-Run"` all map the same. Exact table entries win;
//! unknown strings fall back to keyword rules, then `Other`.

use crate::model::{Source, SportFamily};

use SportFamily::*;

/// Strava `sport_type` values (see docs/sources.md for the full enum).
const STRAVA: &[(&str, SportFamily)] = &[
    ("run", Run),
    ("trailrun", Run),
    ("virtualrun", Run),
    ("ride", Ride),
    ("virtualride", Ride),
    ("gravelride", Ride),
    ("mountainbikeride", Ride),
    ("ebikeride", Ride),
    ("emountainbikeride", Ride),
    ("velomobile", Ride),
    ("handcycle", Ride),
    ("walk", Walk),
    ("hike", Walk),
    ("weighttraining", Strength),
    ("crossfit", Strength),
    ("workout", Other),
    ("swim", Swim),
];

/// WHOOP `sport_name` values (lowercase strings such as "running").
const WHOOP: &[(&str, SportFamily)] = &[
    ("running", Run),
    ("trackfield", Run),
    ("cycling", Ride),
    ("mountainbiking", Ride),
    ("spin", Ride),
    ("spinning", Ride),
    ("walking", Walk),
    ("hiking", Walk),
    ("hikingrucking", Walk),
    ("weightlifting", Strength),
    ("powerlifting", Strength),
    ("functionalfitness", Strength),
    ("strengthtrainer", Strength),
    ("swimming", Swim),
];

/// Apple Health workout names as exported by Health Auto Export (`name`).
const APPLE_HEALTH: &[(&str, SportFamily)] = &[
    ("running", Run),
    ("outdoorrun", Run),
    ("indoorrun", Run),
    ("trackandfield", Run),
    ("cycling", Ride),
    ("outdoorcycle", Ride),
    ("indoorcycle", Ride),
    ("walking", Walk),
    ("outdoorwalk", Walk),
    ("indoorwalk", Walk),
    ("hiking", Walk),
    ("traditionalstrengthtraining", Strength),
    ("functionalstrengthtraining", Strength),
    ("swimming", Swim),
    ("poolswim", Swim),
    ("openwaterswim", Swim),
    // Wheelchair pace workouts and multisport are not runs/walks.
    ("wheelchairrunpace", Other),
    ("wheelchairwalkpace", Other),
    ("swimbikerun", Other),
];

/// Keyword fallback: a *word* of the raw string must start with the keyword (so "Treadmill Running"
/// is a run but "Brunch", "Stride" or "Sidewalk" are not). Checked in order.
const KEYWORDS: &[(&str, SportFamily)] = &[
    ("run", Run),
    ("jog", Run),
    ("cycl", Ride),
    ("ride", Ride),
    ("bike", Ride),
    ("biking", Ride),
    ("walk", Walk),
    ("hike", Walk),
    ("hiking", Walk),
    ("strength", Strength),
    ("weight", Strength),
    ("lift", Strength),
    ("swim", Swim),
];

/// Lowercase words, splitting on non-alphanumerics and camelCase boundaries ("TrailRun" → trail, run).
pub fn words(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in raw.chars() {
        if !c.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_lower && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        cur.push(c.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Lowercase ASCII alphanumerics only.
pub fn normalise(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

pub fn sport_family(source: Source, raw: &str) -> SportFamily {
    let key = normalise(raw);
    let table = match source {
        Source::Strava => STRAVA,
        Source::Whoop => WHOOP,
        Source::AppleHealth => APPLE_HEALTH,
    };
    if let Some((_, f)) = table.iter().find(|(k, _)| *k == key) {
        return *f;
    }
    let ws = words(raw);
    KEYWORDS
        .iter()
        .find(|(k, _)| ws.iter().any(|w| w.starts_with(k)))
        .map(|(_, f)| *f)
        .unwrap_or(Other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strava_exact() {
        assert_eq!(sport_family(Source::Strava, "TrailRun"), Run);
        assert_eq!(sport_family(Source::Strava, "VirtualRide"), Ride);
        assert_eq!(sport_family(Source::Strava, "WeightTraining"), Strength);
        assert_eq!(sport_family(Source::Strava, "Workout"), Other);
        assert_eq!(sport_family(Source::Strava, "Yoga"), Other);
    }

    #[test]
    fn whoop_and_health() {
        assert_eq!(sport_family(Source::Whoop, "running"), Run);
        assert_eq!(sport_family(Source::Whoop, "functional fitness"), Strength);
        assert_eq!(sport_family(Source::AppleHealth, "Outdoor Run"), Run);
        assert_eq!(
            sport_family(Source::AppleHealth, "Traditional Strength Training"),
            Strength
        );
        assert_eq!(sport_family(Source::AppleHealth, "Pool Swim"), Swim);
    }

    #[test]
    fn keyword_fallback_and_unknown() {
        assert_eq!(sport_family(Source::AppleHealth, "Treadmill Running"), Run);
        assert_eq!(sport_family(Source::Whoop, "road cycling"), Ride);
        assert_eq!(sport_family(Source::Whoop, "yoga"), Other);
        assert_eq!(sport_family(Source::Strava, ""), Other);
    }

    #[test]
    fn keyword_needs_a_word_prefix() {
        for s in [
            "Brunch",
            "Trunk",
            "Crunches",
            "Stride",
            "Bridesmaid",
            "Sidewalk",
            "Overweight",
            "Uplifting",
        ] {
            assert_eq!(sport_family(Source::AppleHealth, s), Other, "{s}");
        }
        assert_eq!(
            sport_family(Source::AppleHealth, "Wheelchair Run Pace"),
            Other
        );
        assert_eq!(
            sport_family(Source::AppleHealth, "Wheelchair Walk Pace"),
            Other
        );
        assert_eq!(sport_family(Source::AppleHealth, "Swim Bike Run"), Other);
        assert_eq!(sport_family(Source::Whoop, "spinning"), Ride);
        assert_eq!(sport_family(Source::Strava, "SomeNewRunType"), Run);
        assert_eq!(sport_family(Source::AppleHealth, "Mountain Biking"), Ride);
        assert_eq!(words("TrailRun 5k"), ["trail", "run", "5k"]);
    }

    #[test]
    fn workout_is_not_matched_by_keyword() {
        // "workout" must not hit any keyword (e.g. it contains no "run"/"walk").
        assert_eq!(sport_family(Source::AppleHealth, "Workout"), Other);
    }
}
