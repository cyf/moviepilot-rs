//! Streaming-service names.
use std::{collections::HashMap, sync::LazyLock};

const PLATFORMS: &[(&str, &str)] = &[
    ("AMZN", "Amazon"),
    ("NF", "Netflix"),
    ("ATVP", "Apple TV+"),
    ("iT", "iTunes"),
    ("DSNP", "Disney+"),
    ("HS", "Hotstar"),
    ("APPS", "Disney+ MENA"),
    ("PMTP", "Paramount+"),
    ("HMAX", "Max"),
    ("", "Max"),
    ("HULU", "Hulu Networks"),
    ("MA", "Movies Anywhere"),
    ("BCORE", "Bravia Core"),
    ("MS", "Microsoft Store"),
    ("SHO", "Showtime"),
    ("STAN", "Stan"),
    ("PCOK", "Peacock"),
    ("SKST", "SkyShowtime"),
    ("NOW", "Now"),
    ("FXTL", "Foxtel Now"),
    ("BNGE", "Binge"),
    ("CRKL", "Crackle"),
    ("RKTN", "Rakuten TV"),
    ("ALL4", "Channel 4"),
    ("AS", "Adult Swim"),
    ("BRTB", "Brtb TV"),
    ("CNLP", "Canal+"),
    ("CRIT", "Criterion Channel"),
    ("DSCP", "Discovery+"),
    ("FOOD", "Food Network"),
    ("MUBI", "Mubi"),
    ("PLAY", "Google Play"),
    ("YT", "YouTube"),
    ("", "friDay"),
    ("", "KKTV"),
    ("", "ofiii"),
    ("", "LiTV"),
    ("", "MyVideo"),
    ("Hami", "Hami Video"),
    ("HamiVideo", "Hami Video"),
    ("MW", "meWATCH"),
    ("CATCHPLAY", "CATCHPLAY+"),
    ("CPP", "CATCHPLAY+"),
    ("LINETV", "LINE TV"),
    ("VIU", "Viu"),
    ("IQ", ""),
    ("", "WeTV"),
    ("ABMA", "Abema"),
    ("ADN", ""),
    ("AT-X", ""),
    ("Baha", ""),
    ("BG", "B-Global"),
    ("CR", "Crunchyroll"),
    ("", "DMM"),
    ("FOD", ""),
    ("FUNi", "Funimation"),
    ("HIDI", "HIDIVE"),
    ("UNXT", "U-NEXT"),
    ("FAA", "Filmarchiv Austria"),
    ("CC", "Comedy Central"),
    ("iP", "BBC iPlayer"),
    ("9NOW", "9Now"),
    ("ABC", ""),
    ("", "AMC"),
    ("", "ZEE5"),
    ("", "WAVO"),
    ("SHAHID", "Shahid"),
    ("Flixole", "FlixOlé"),
    ("TOU", "Ici TOU.TV"),
    ("ROKU", "Roku"),
    ("KNPY", "Kanopy"),
    ("SNXT", "Sun NXT"),
    ("CUR", "Curiosity Stream"),
    ("MY5", "Channel 5"),
    ("AHA", "aha"),
    ("WOWP", "WOW Presents Plus"),
    ("JC", "JioCinema"),
    ("", "Dekkoo"),
    ("FILMZIE", "Filmzie"),
    ("HoiChoi", "Hoichoi"),
    ("VIKI", "Rakuten Viki"),
    ("SF", "SF Anytime"),
    ("PLEX", "Plex"),
    ("SHDR", "Shudder"),
    ("CRAV", "Crave"),
    ("CPE", "Cineplex Entertainment"),
    ("JF HC", ""),
    ("JF", ""),
    ("JFFP", ""),
    ("VIAP", "Viaplay"),
    ("TUBI", "TubiTV"),
    ("", "PBS"),
    ("PBSK", "PBS KIDS"),
    ("LGP", "Lionsgate Play"),
    ("", "CTV"),
    ("", "Cineverse"),
    ("LN", "Love Nature"),
    ("MP", "Movistar Plus+"),
    ("RUNTIME", "Runtime"),
    ("STZ", "STARZ"),
    ("FUBO", "fuboTV"),
    ("TENK", "Tënk"),
    ("KNOW", "Knowledge Network"),
    ("TVO", "tvo"),
    ("", "OVID"),
    ("CBC", "CBC Gem"),
    ("FANDOR", "fandor"),
    ("CW", "The CW"),
    ("KNPY", "Kanopy"),
    ("FREE", "Freeform"),
    ("AE", "A&E"),
    ("LIFE", "Lifetime"),
    ("WWEN", "WWE Network"),
    ("CMAX", "Cinemax"),
    ("HLMK", "Hallmark"),
    ("BYU", "BYUtv"),
    ("", "ViX"),
    ("VICE", "Viceland"),
    ("", "TVING"),
    ("USAN", "USA Network"),
    ("FOX", ""),
    ("", "TCM"),
    ("BRAV", "BravoTV"),
    ("", "TNT"),
    ("", "ZDF"),
    ("", "IndieFlix"),
    ("", "TLC"),
    ("", "HGTV"),
    ("ANPL", "Animal Planet"),
    ("TRVL", "Travel Channel"),
    ("", "VH1"),
    ("SAINA", "Saina Play"),
    ("SP", "Saina Play"),
    ("OXGN", "Oxygen"),
    ("PSN", "PlayStation Network"),
    ("PMNT", "Paramount Network"),
    ("FAWESOME", "Fawesome"),
    ("KLASSIKI", "Klassiki"),
    ("STRP", "Star+"),
    ("NATG", "National Geographic"),
    ("REVEEL", "Reveel"),
    ("FYI", "FYI Network"),
    ("WatchiT", "WATCH IT"),
    ("ITVX", "ITV"),
    ("GAIA", "Gaia"),
    ("", "FlixLatino"),
    ("CNNP", "CNN+"),
    ("TROMA", "Troma"),
    ("IVI", "Ivi"),
    ("9NOW", "9Now"),
    ("A3P", "Atresplayer"),
    ("7PLUS", "7plus"),
    ("", "SBS"),
    ("TEN", "10Play"),
    ("AUBC", ""),
    ("DSNY", "Disney Networks"),
    ("OSN", "OSN+"),
    ("SVT", "Sveriges Television"),
    ("LACINETEK", "LaCinetek"),
    ("", "Maxdome"),
    ("RTL", "RTL+"),
    ("ARTE", "Arte"),
    ("JOYN", "Joyn"),
    ("TV2", "TV 2"),
    ("3SAT", "3sat"),
    ("FILMINGO", "filmingo"),
    ("", "WOW"),
    ("OKKO", "Okko"),
    ("", "Go3"),
    ("ARGP", "Argo"),
    ("VOYO", "Voyo"),
    ("VMAX", "vivamax"),
    ("FILMIN", "Filmin"),
    ("", "Mitele"),
    ("MY5", "Channel 5"),
    ("", "ARD"),
    ("BK", "Bentkey"),
    ("BOOM", "Boomerang"),
    ("", "CBS"),
    ("CLBI", "Club illico"),
    ("CMOR", "C More"),
    ("CMT", ""),
    ("", "CNBC"),
    ("COOK", "Cooking Channel"),
    ("CWS", "CW Seed"),
    ("DCU", "DC Universe"),
    ("DDY", "Digiturk Dilediğin Yerde"),
    ("DEST", "Destination America"),
    ("DISC", "Discovery Channel"),
    ("DW", "DailyWire+"),
    ("DLWP", "DailyWire+"),
    ("DPLY", "dplay"),
    ("DRPO", "Dropout"),
    ("EPIX", "EPIX MGM+"),
    ("ESQ", "Esquire"),
    ("ETV", "E!"),
    ("FBWatch", "Facebook Watch"),
    ("FPT", "FPT Play"),
    ("FTV", "France.tv"),
    ("GLOB", "GloboSat Play"),
    ("GLBO", "Globoplay"),
    ("GO90", "go90"),
    ("HIST", "History Channel"),
    ("HPLAY", "Hungama Play"),
    ("KS", "Kaleidescape"),
    ("", "MBC"),
    ("MMAX", "ManoramaMAX"),
    ("MNBC", "MSNBC"),
    ("MTOD", "Motor Trend OnDemand"),
    ("NBC", ""),
    ("NBLA", "Nebula"),
    ("NICK", "Nickelodeon"),
    ("ODK", "OnDemandKorea"),
    ("POGO", "PokerGO"),
    ("PUHU", "puhutv"),
    ("QIBI", "Quibi"),
    ("RTE", "RTÉ"),
    ("SESO", "Seeso"),
    ("SPIK", "Spike"),
    ("SS", "Simply South"),
    ("SYFY", "SyFy"),
    ("TIMV", "TIMvision"),
    ("TK", "Tentkotta"),
    ("", "TV4"),
    ("TVL", "TV Land"),
    ("", "TVNZ"),
    ("", "UKTV"),
    ("VLCT", "Discovery Velocity"),
    ("VMEO", "Vimeo"),
    ("VRV", "VRV Defunct"),
    ("WTCH", "Watcha"),
    ("", "NowPlayer"),
    ("HuluJP", "Hulu Networks"),
    ("Gaga", "GagaOOLala"),
    ("MyTVS", "MyTVSuper"),
    ("", "BBC"),
    ("CC", "Comedy Central"),
    ("NowE", "Now E"),
    ("WAVVE", "Wavve"),
    ("SE", ""),
    ("", "BritBox"),
    ("AOD", "Anime on Demand"),
    ("AF", ""),
    ("BCH", "Bandai Channel"),
    ("VMJ", "VideoMarket"),
    ("LFTL", "Laftel"),
    ("WAKA", "Wakanim"),
    ("WAKANIM", "Wakanim"),
    ("AO", "AnimeOnegai"),
    ("", "Lemino"),
    ("VIDIO", "Vidio"),
    ("TVER", "TVer"),
    ("", "MBS"),
    ("LFTLNET", "Laftel"),
    ("JONU", "Jonu Play"),
    ("PlutoTV", "Pluto TV"),
    ("AbemaTV", "Abema"),
    ("", "dTV"),
    ("NYMEY", "Nymey"),
    ("SMNS", "SAMANSA"),
    ("CTHP", "CATCHPLAY+"),
    ("HBOGO", "HBO GO"),
    ("HBO", "HBO"),
    ("FPTP", "FPT Play"),
    ("", "LOCIPO"),
    ("DANT", "DANET"),
    ("OV", "OceanVeil"),
];

static LOOKUP: LazyLock<HashMap<String, &'static str>> = LazyLock::new(|| {
    let mut map = HashMap::new();
    for (short, full) in PLATFORMS {
        let name = if full.is_empty() { *short } else { *full };
        if name.is_empty() {
            continue;
        }
        for alias in [*short, *full] {
            if !alias.is_empty() {
                map.insert(alias.to_ascii_uppercase(), name);
            }
        }
    }
    map
});

fn tokens(text: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut start = None;
    for (index, character) in text.char_indices() {
        if matches!(character, '.' | '_' | ' ' | '-' | '[' | ']' | '(' | ')') {
            if let Some(from) = start.take() {
                found.push((from, &text[from..index]));
            }
        } else if start.is_none() {
            start = Some(index);
        }
    }
    if let Some(from) = start {
        found.push((from, &text[from..]));
    }
    found
}

fn web_token(token: &str) -> bool {
    matches!(
        token.to_ascii_uppercase().as_str(),
        "WEB" | "DL" | "WEBDL" | "WEBRIP" | "WEB-DL" | "WEB-RIP"
    )
}

fn near_web(tokens: &[(usize, &str)], start: usize, end: usize) -> bool {
    tokens.iter().enumerate().any(|(index, (_, token))| {
        (index < start || index > end)
            && index.abs_diff(if index < start { start } else { end }) <= 2
            && web_token(token)
    })
}

fn audio_tail(tokens: &[(usize, &str)], index: usize) -> bool {
    tokens
        .get(index)
        .is_some_and(|(_, token)| token.eq_ignore_ascii_case("MA"))
        && tokens.get(index.wrapping_sub(1)).is_some_and(|(_, token)| {
            token.eq_ignore_ascii_case("HD") || token.eq_ignore_ascii_case("DTS")
        })
}

pub(crate) fn web_source(text: &str) -> Option<(usize, String)> {
    let tokens = tokens(text);
    for index in 0..tokens.len() {
        if audio_tail(&tokens, index) {
            continue;
        }
        if let Some(name) = LOOKUP.get(&tokens[index].1.to_ascii_uppercase()) {
            if near_web(&tokens, index, index) {
                return Some((tokens[index].0, (*name).to_string()));
            }
        }
        let Some(next) = tokens.get(index + 1) else {
            continue;
        };
        let spaced = format!("{} {}", tokens[index].1, next.1);
        let joined = format!("{}-{}", tokens[index].1, next.1);
        let name = LOOKUP
            .get(&spaced.to_ascii_uppercase())
            .or_else(|| LOOKUP.get(&joined.to_ascii_uppercase()));
        if let Some(name) = name {
            if near_web(&tokens, index, index + 1) {
                return Some((tokens[index].0, (*name).to_string()));
            }
        }
    }
    None
}
