use super::name;
#[test]
fn upstream_names_fold_unicode_case_and_punctuation_without_erasing_accents() {
    assert_eq!(name("Straße_夜 曲"), name("STRASSE · 夜曲"));
    assert_eq!(name("ΟΣ"), name("ος"));
    assert_ne!(name("Beyoncé"), name("Beyonce"));
    assert!(name("_ - ·").is_empty());
}
