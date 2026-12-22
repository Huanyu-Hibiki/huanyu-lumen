//! Pinyin homophone / near-homophone and English phonetic / edit-distance matchers.

use pinyin::ToPinyinMulti;

use crate::calibrate::CalibrationReason;
use crate::payload::WordSpan;

fn is_all_cjk(s: &str) -> bool {
    let count = s.chars().count();
    count >= 2 && s.chars().all(is_cjk_char)
}

fn is_cjk_char(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
}

fn cjk_syllables(s: &str) -> Vec<Vec<&'static str>> {
    s.chars()
        .map(|c| {
            let mut syls = Vec::new();
            if let Some(multi) = c.to_pinyin_multi() {
                for p in multi {
                    let plain = p.plain();
                    if !syls.contains(&plain) {
                        syls.push(plain);
                    }
                }
            }
            syls
        })
        .collect()
}

fn normalize_fuzzy(syl: &str) -> String {
    let mut s = if let Some(rest) = syl.strip_prefix("zh") {
        format!("z{rest}")
    } else if let Some(rest) = syl.strip_prefix("ch") {
        format!("c{rest}")
    } else if let Some(rest) = syl.strip_prefix("sh") {
        format!("s{rest}")
    } else if let Some(rest) = syl.strip_prefix('l') {
        format!("n{rest}")
    } else if let Some(rest) = syl.strip_prefix('h') {
        format!("f{rest}")
    } else {
        syl.to_owned()
    };
    for (from, to) in [("ing", "in"), ("eng", "en"), ("ang", "an")] {
        if let Some(prefix) = s.strip_suffix(from) {
            s = format!("{prefix}{to}");
            break;
        }
    }
    s
}

fn match_cjk(word: &str, confidence: f32, terms: &[String]) -> Option<(String, CalibrationReason)> {
    let src_syls = cjk_syllables(word);
    let len = src_syls.len();
    let mut best: Option<(u8, String, CalibrationReason)> = None;
    for term in terms {
        if term == word || !is_all_cjk(term) || term.chars().count() != len {
            continue;
        }
        let dst_syls = cjk_syllables(term);
        let exact_count = src_syls
            .iter()
            .zip(&dst_syls)
            .filter(|(a, b)| a.iter().any(|s| b.contains(s)))
            .count();
        if exact_count == len {
            return Some((term.clone(), CalibrationReason::PinyinExactHomophone));
        }
        let fuzzy_ok = src_syls.iter().zip(&dst_syls).all(|(a, b)| {
            a.iter().any(|sa| {
                let na = normalize_fuzzy(sa);
                b.iter().any(|sb| normalize_fuzzy(sb) == na)
            })
        });
        if fuzzy_ok && (confidence < 0.85 || exact_count * 2 >= len) {
            let cand = (1_u8, term.clone(), CalibrationReason::PinyinNearHomophone);
            if best.as_ref().is_none_or(|b| cand.0 < b.0) {
                best = Some(cand);
            }
        }
    }
    best.map(|(_, t, r)| (t, r))
}

pub(crate) fn try_merge_cjk_pair(
    first: &WordSpan,
    second: &WordSpan,
    terms: &[String],
) -> Option<(WordSpan, CalibrationReason)> {
    if first.corrected_from.is_some() || second.corrected_from.is_some() {
        return None;
    }
    let is_one_cjk = |s: &str| {
        let mut it = s.chars();
        it.next().is_some_and(is_cjk_char) && it.next().is_none()
    };
    if !is_one_cjk(&first.word) || !is_one_cjk(&second.word) {
        return None;
    }
    let combined = format!("{}{}", first.word, second.word);
    let conf = first.confidence.min(second.confidence);
    let (replacement, reason) = match_cjk(&combined, conf, terms)?;
    Some((
        WordSpan {
            word: replacement,
            source: [first.source[0], second.source[1]],
            confidence: conf,
            corrected_from: Some(combined),
        },
        reason,
    ))
}

fn is_latin_term(s: &str) -> bool {
    s.len() >= 3
        && s.is_ascii()
        && s.chars().any(|c| c.is_ascii_alphabetic())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

fn has_distinctive_casing(term: &str) -> bool {
    let all_alpha_upper = term.chars().filter(|c| c.is_ascii_alphabetic()).count() >= 2
        && term
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .all(|c| c.is_ascii_uppercase());
    let inner_upper = term.chars().skip(1).any(|c| c.is_ascii_uppercase());
    let has_sym = term
        .chars()
        .any(|c| c.is_ascii_digit() || c == '.' || c == '-');
    all_alpha_upper || inner_upper || has_sym
}

fn phonetic_key(s: &str) -> String {
    let replaced = s
        .to_ascii_lowercase()
        .replace("ph", "f")
        .replace("ck", "k")
        .replace("qu", "k")
        .replace('c', "k")
        .replace('z', "s")
        .replace('w', "v");
    let mut out = String::new();
    for (idx, ch) in replaced.chars().enumerate() {
        let is_vowel = matches!(ch, 'a' | 'e' | 'i' | 'o' | 'u' | 'y');
        if idx > 0 && is_vowel {
            continue;
        }
        if !out.ends_with(ch) {
            out.push(ch);
        }
    }
    out
}

fn damerau_levenshtein(a: &str, b: &str) -> usize {
    let ab: Vec<char> = a.chars().collect();
    let bb: Vec<char> = b.chars().collect();
    let (m, n) = (ab.len(), bb.len());
    let mut dp = vec![vec![0_usize; n + 1]; m + 1];
    for (i, row) in dp.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, slot) in dp[0].iter_mut().enumerate() {
        *slot = j;
    }
    for i in 1..=m {
        for j in 1..=n {
            let cost = usize::from(ab[i - 1] != bb[j - 1]);
            let mut val = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && ab[i - 1] == bb[j - 2] && ab[i - 2] == bb[j - 1] {
                val = val.min(dp[i - 2][j - 2] + 1);
            }
            dp[i][j] = val;
        }
    }
    dp[m][n]
}

pub(crate) fn match_word(
    word: &str,
    confidence: f32,
    terms: &[String],
) -> Option<(String, CalibrationReason)> {
    if is_all_cjk(word) {
        return match_cjk(word, confidence, terms);
    }
    if !is_latin_term(word) {
        return None;
    }
    let w_lo = word.to_ascii_lowercase();
    let w_ph = phonetic_key(&w_lo);
    let mut best: Option<((usize, usize), String, CalibrationReason)> = None;
    for term in terms {
        if term == word || !is_latin_term(term) {
            continue;
        }
        if word.eq_ignore_ascii_case(term) {
            if has_distinctive_casing(term) || confidence < 0.80 {
                return Some((term.clone(), CalibrationReason::EnglishCaseStyle));
            }
            continue;
        }
        if (word.len() < 4 && confidence >= 0.80) || term.len() < 4 {
            continue;
        }
        let c_lo = term.to_ascii_lowercase();
        let dist = damerau_levenshtein(&w_lo, &c_lo);
        let p_dist = damerau_levenshtein(&w_ph, &phonetic_key(&c_lo));
        let accepted = (dist == 1 && p_dist <= 1)
            || (w_lo.len() >= 7 && dist <= 2 && p_dist <= 1)
            || (dist <= 2 && p_dist == 0);
        if accepted {
            let score = (dist, p_dist);
            if best.as_ref().is_none_or(|b| score < b.0) {
                best = Some((score, term.clone(), CalibrationReason::EnglishPhoneticMatch));
            }
        }
    }
    best.map(|(_, t, r)| (t, r))
}
