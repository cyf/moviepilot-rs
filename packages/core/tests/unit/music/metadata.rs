use super::*;

#[test]
fn partial_dates_keep_precision_and_obey_the_calendar() {
    for value in ["2000", "2000-02", "2000-02-29", "2026-10-26"] {
        assert!(valid_date(value), "{value}");
    }
    for value in [
        "0000",
        "1900-02-29",
        "2026-13",
        "2026-00-01",
        "2026/01/01",
        "2026-1",
        "2026-01-01Z",
        "２０２６",
    ] {
        assert!(!valid_date(value), "{value}");
    }
}

#[test]
fn isrc_requires_the_exact_native_identifier() {
    assert!(valid_isrc("USABC2600123"));
    assert!(valid_isrc("GB1AB9900001"));
    for value in [
        "usabc2600123",
        "US-ABC-26-00123",
        "1SABC2600123",
        "USABC2X00123",
        "USABC26001234",
    ] {
        assert!(!valid_isrc(value), "{value}");
    }
}
