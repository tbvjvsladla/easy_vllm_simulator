//! Lowercase used when comparing existing model and measurement labels.

pub fn is_new_case_boundary(character: char) -> bool {
    // S2 delegate/167/tmp/case-diff.log gives the new mappings, and S5 character-diff.log records their sigma boundaries.
    matches!(
        character,
        '\u{1c89}'..='\u{1c8a}'
            | '\u{a7cb}'..='\u{a7cf}'
            | '\u{a7d2}'
            | '\u{a7d4}'
            | '\u{a7da}'..='\u{a7dc}'
            | '\u{a7f1}'
            | '\u{10d50}'..='\u{10d65}'
            | '\u{10d70}'..='\u{10d85}'
            | '\u{16ea0}'..='\u{16eb8}'
            | '\u{16ebb}'..='\u{16ed3}'
    )
}

/// Retain newly assigned case characters as boundaries when lowercasing a published label.
pub fn lowercase_label(label: &str) -> String {
    let mut lowered = String::with_capacity(label.len());
    let mut start = 0;
    for (index, letter) in label.match_indices(is_new_case_boundary) {
        lowered.push_str(&label[start..index].to_lowercase());
        lowered.push_str(letter);
        start = index + letter.len();
    }
    lowered.push_str(&label[start..].to_lowercase());
    lowered
}
