use crate::models::{ReleaseMatchField, ReleaseRule};

pub fn builtins() -> Vec<ReleaseRule> {
    let mut rules: Vec<_> = [
        ("BLU", "Blu-ray disc", r"(\bBlu-?Ray\b.*\b(?:VC-?1|AVC|MPEG-?2)\b|\b(?:UHD|4K|2160p)\b(?:.*Blu-?Ray)?.*\b(?:HEVC|H\.?265)\b|\bBlu-?Ray\b.*\b(?:UHD|4K|2160p)\b.*\b(?:HEVC|H\.?265)\b|\b(?:COMPLETE|FULL)\b.*\b(?:(?:UHD|4K|2160p)\b.*)?Blu-?Ray\b|\b(BD25|BD50|BD66|BD100|BDMV|MiniBD)\b)", r"(\b[XH]\.?264\b|\b[XH]\.?265\b|\bWEB-?DL\b|\bWEB-?RIP\b|\bHDTV(?:RIP)?\b|\bREMUX\b|\bBDRip\b|\bBRRip\b|\bHDRip\b|\bENCODE\b|\b(?<!WEB-|HDTV)RIP\b)"),
        ("4K", "2160p / 4K", r"4k|2160p|x2160", ""),
        ("1080P", "1080p", r"1080[pi]|x1080", ""),
        ("720P", "720p", r"720[pi]|x720", ""),
        ("CNSUB", "Chinese subtitles", r"[中国國繁简](/|\s|\\|\|)?[繁简英粤]|[英简繁](/|\s|\\|\|)?[中繁简]|繁體|简体|[中国國][字配]|国语|國語|中文|中字|简日|繁日|简繁|繁体|([\s,.-\[])(chs|cht)(|[\s,.-\]])|(?<![a-z0-9])(?<!\d\s)(gb|big5)(?![a-z0-9])", ""),
        ("GZ", "Official release", "官方|官种|官组", ""),
        ("SPECSUB", "Special subtitles", "特效", ""),
        ("BLURAY", "Blu-ray", "Blu-?Ray", ""),
        ("UHD", "Ultra HD", "UHD|UltraHD", ""),
        ("H265", "H.265 / HEVC", "[Hx].?265|HEVC", ""),
        ("H264", "H.264 / AVC", "[Hx].?264|AVC", ""),
        ("DOLBY", "Dolby Vision", r"Dolby[\s.]+Vision|DOVI|[\s.]+DV[\s.]+|杜比视界", ""),
        ("ATMOS", "Dolby Atmos", r"Dolby[\s.+]+Atmos|Atmos|杜比全景[声聲]", ""),
        ("HDR", "HDR", r"[\s.]+HDR[\s.]+|HDR10|HDR10\+|HDRVivid", ""),
        ("SDR", "SDR", r"[\s.]+SDR[\s.]+", ""),
        ("REMUX", "Remux", "REMUX", ""),
        ("WEBDL", "WEB-DL / WEBRip", "WEB-?DL|WEB-?RIP", ""),
        ("FREE", "Freeleech", "", ""),
        ("CNVOI", "Mandarin audio", "[国國][语語]配音|[国國]配|[国國][语語]", ""),
        ("HKVOI", "Cantonese audio", "粤语配音|粤语", ""),
        ("60FPS", "60 fps", "60fps|60帧", ""),
        ("3D", "3D", "3D", ""),
        ("HIRES", "Hi-Res audio", r"\b(?:Hi[ ._-]?Res(?:olution)?|DSD(?:64|128|256|512)?)\b|高解析|(?:24|32)\s*(?:-?bit|位)", ""),
        ("LOSSLESS", "Lossless audio", r"\b(?:Lossless|FLAC|ALAC|APE|WAV|WAVE|AIFF?|PCM|DSD|DSF|DFF)\b|无损", ""),
        ("FLAC", "FLAC", r"(?<![A-Z0-9])FLAC(?![A-Z0-9])", ""),
        ("ALAC", "ALAC", r"(?<![A-Z0-9])ALAC(?![A-Z0-9])", ""),
        ("APE", "APE", r"(?<![A-Z0-9])APE(?![A-Z0-9])", ""),
        ("WAV", "WAV", r"(?<![A-Z0-9])WAV(?:E)?(?![A-Z0-9])", ""),
        ("DSD", "DSD", r"(?<![A-Z0-9])(?:DSD(?:64|128|256|512)?|DSF|DFF)(?![A-Z0-9])", ""),
        ("MP3", "MP3", r"(?<![A-Z0-9])MP3(?![A-Z0-9])", ""),
        ("AAC", "AAC / M4A", r"(?<![A-Z0-9])(?:AAC|M4A)(?![A-Z0-9])", ""),
        ("OPUS", "Opus", r"(?<![A-Z0-9])OPUS(?![A-Z0-9])", ""),
        ("BITRATE320", "320 kbps", r"(?<!\d)320\s*k(?:bps?|b(?:it)?/?s?)?(?![a-z])", ""),
        ("BITRATE256", "256 kbps", r"(?<!\d)256\s*k(?:bps?|b(?:it)?/?s?)?(?![a-z])", ""),
        ("BITRATE192", "192 kbps", r"(?<!\d)192\s*k(?:bps?|b(?:it)?/?s?)?(?![a-z])", ""),
        // Desktop convenience predicate retained for existing catalogs.
        ("PROPER", "Proper / Repack", r"\b(proper|repack)\b", ""),
    ].into_iter().map(|(id, name, required, excluded)| ReleaseRule {
        id: id.into(), name: name.into(), required: required.into(), excluded: excluded.into(),
        ..Default::default()
    }).collect();
    for rule in &mut rules {
        match rule.id.as_str() {
            "FREE" => rule.download_volume_factor = Some(0.0),
            "CNSUB" => rule.original_languages = vec!["zh".into(), "cn".into()],
            "CNVOI" => rule.original_languages = vec!["zh".into()],
            "GZ" => rule.fields = vec![ReleaseMatchField::Labels],
            _ => {}
        }
    }
    rules
}
