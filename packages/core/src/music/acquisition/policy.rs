//! Reusable audio policy evaluation over resource claims, independent of I/O.
use super::audio_types::{
    MusicAudioClaimConflict as Conflict, MusicAudioPolicy, MusicAudioPolicyEvaluation,
    MusicAudioPolicyReason as Reason, MusicAudioQuality as Quality, MusicResourceAudioFacts,
};
use crate::{AppError, Result};
use regex::{Regex, RegexBuilder};

fn invalid() -> AppError {
    AppError::new(
        "music_audio_policy",
        "Choose valid audio requirements and a format expression of at most 200 characters.",
    )
}

fn prepared(policy: &MusicAudioPolicy) -> Result<Option<Regex>> {
    if policy.qualities.len() > 3
        || [
            policy.min_bitrate_bps,
            policy.min_bit_depth,
            policy.min_sample_rate_hz,
        ]
        .contains(&Some(0))
    {
        return Err(invalid());
    }
    let Some(pattern) = &policy.format_pattern else {
        return Ok(None);
    };
    if pattern.trim().is_empty()
        || pattern.chars().count() > 200
        || pattern.chars().any(char::is_control)
    {
        return Err(invalid());
    }
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .size_limit(256 * 1024)
        .dfa_size_limit(256 * 1024)
        .nest_limit(32)
        .build()
        .map(Some)
        .map_err(|_| invalid())
}

/// Validate before contacting providers. Rust regexes do not support lookaround
/// or backreferences, and both expression length and compiled size are bounded.
pub fn validate(policy: &MusicAudioPolicy) -> Result<()> {
    prepared(policy).map(|_| ())
}

fn minimum(
    reasons: &mut Vec<Reason>,
    required: Option<u32>,
    actual: Option<u32>,
    conflicted: bool,
    outcomes: [Reason; 3],
) {
    let Some(required) = required else {
        return;
    };
    let [conflict, unknown, below] = outcomes;
    if conflicted {
        reasons.push(conflict);
    } else if let Some(actual) = actual.filter(|value| *value > 0) {
        if actual < required {
            reasons.push(below);
        }
    } else {
        reasons.push(unknown);
    }
}

/// Empty requirements deliberately allow unknown/conflicting listings for
/// human review. Each configured field fails closed on its missing/conflicting
/// evidence; accepting this policy does not establish release identity.
pub fn evaluate(
    policy: &MusicAudioPolicy,
    facts: &MusicResourceAudioFacts,
) -> MusicAudioPolicyEvaluation {
    let pattern = match prepared(policy) {
        Ok(pattern) => pattern,
        Err(_) => {
            return MusicAudioPolicyEvaluation {
                accepted: false,
                reasons: vec![Reason::InvalidPolicy],
            }
        }
    };
    let mut reasons = Vec::new();
    if !policy.qualities.is_empty() {
        if !facts.conflicts.is_empty() {
            reasons.push(Reason::QualityConflict);
        } else if let Some(quality) = facts.quality {
            if !policy.qualities.contains(&quality)
                && !(quality == Quality::Hires && policy.qualities.contains(&Quality::Lossless))
            {
                reasons.push(Reason::QualityNotAllowed);
            }
        } else {
            reasons.push(Reason::QualityUnknown);
        }
    }
    if let Some(pattern) = pattern {
        if facts.conflicts.contains(&Conflict::Format) {
            reasons.push(Reason::FormatConflict);
        } else if facts.codecs.is_empty() {
            reasons.push(Reason::FormatUnknown);
        } else if !facts.codecs.iter().any(|codec| pattern.is_match(codec)) {
            reasons.push(Reason::FormatMismatch);
        }
    }
    minimum(
        &mut reasons,
        policy.min_bitrate_bps,
        facts.bitrate_bps,
        facts.conflicts.contains(&Conflict::Bitrate),
        [
            Reason::BitrateConflict,
            Reason::BitrateUnknown,
            Reason::BitrateBelowMinimum,
        ],
    );
    minimum(
        &mut reasons,
        policy.min_bit_depth,
        facts.bit_depth,
        facts.conflicts.contains(&Conflict::BitDepth),
        [
            Reason::BitDepthConflict,
            Reason::BitDepthUnknown,
            Reason::BitDepthBelowMinimum,
        ],
    );
    minimum(
        &mut reasons,
        policy.min_sample_rate_hz,
        facts.sample_rate_hz,
        facts.conflicts.contains(&Conflict::SampleRate),
        [
            Reason::SampleRateConflict,
            Reason::SampleRateUnknown,
            Reason::SampleRateBelowMinimum,
        ],
    );
    MusicAudioPolicyEvaluation {
        accepted: reasons.is_empty(),
        reasons,
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/music/acquisition/policy.rs"]
mod tests;
