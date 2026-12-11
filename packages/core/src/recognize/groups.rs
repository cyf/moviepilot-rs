//! Known release-group aliases.
use crate::{AppError, Result};
use regex::Regex;
use std::sync::LazyLock;

const PATTERNS: &[&str] = &[
    r"FF(?:(?:A|WE)B|CD|E(?:DU|B)|TV)",
    r"Audies",
    r"AD(?:Audio|E(?:book|)|Music|Web)",
    r"BeiTai",
    r"Bts(?:CHOOL|HD|PAD|TV)",
    r"Zone",
    r"CarPT",
    r"CHD(?:Bits|PAD|(?:|HK)TV|WEB|)",
    r"StBOX",
    r"OneHD",
    r"Lee",
    r"xiaopie",
    r"(?:(?:iNT|(?:HALFC|Mini(?:S|H|FH)D))-|)TLF",
    r"(?:DG|GBWE)B",
    r"Hares(?:(?:M|T)V|Web|)",
    r"HDA(?:pad|rea|TV)",
    r"EPiC",
    r"HDC(?:hina|TV|)",
    r"k9611",
    r"tudou",
    r"iHD",
    r"D(?:ream|BTV)",
    r"(?:HD|QHstudI)o",
    r"beAst(?:TV|)",
    r"HDH(?:ome|Pad|TV|WEB|)",
    r"HDPT(?:Web|)",
    r"HDS(?:ky|TV|Pad|WEB|)",
    r"AQLJ",
    r"HDZ(?:one|)",
    r"HHWEB",
    r"HTPT",
    r"FRDS",
    r"Yumi",
    r"cXcY",
    r"L(?:eague(?:(?:C|H)D|(?:M|T)V|NF|WEB)|HD)",
    r"i18n",
    r"CiNT",
    r"MTeam(?:TV|)",
    r"MPAD",
    r"MWeb",
    r"Our(?:Bits|TV)",
    r"FLTTH",
    r"Ao",
    r"PbK",
    r"MGs",
    r"iLove(?:HD|TV)",
    r"Panda",
    r"AilMWeb",
    r"PiGo(?:NF|(?:H|WE)B)",
    r"PTer(?:DIY|Game|(?:M|T)V|WEB|)",
    r"PTH(?:Audio|eBook|music|ome|tv|WEB|)",
    r"PTsbao",
    r"OPS",
    r"F(?:Fans(?:AIeNcE|BD|D(?:VD|IY)|TV|WEB)|HDMv)",
    r"SGXT",
    r"PuTao",
    r"CMCT(?:V|)",
    r"Shark(?:WEB|DIY|TV|MV|)",
    r"TJUPT",
    r"TTG",
    r"WiKi",
    r"NGB",
    r"DoA",
    r"(?:ARi|ExRE)N",
    r"B(?:MDru|eyondHD|TN)",
    r"C(?:fandora|trlhd|MRG)",
    r"DON",
    r"EVO",
    r"FLUX",
    r"HONE(?:yG|)",
    r"N(?:oGroup|T(?:b|G))",
    r"PandaMoon",
    r"SMURF",
    r"T(?:EPES|aengoo|rollHD )",
    r"ANi",
    r"HYSUB",
    r"KTXP",
    r"LoliHouse",
    r"MCE",
    r"Nekomoe kissaten",
    r"SweetSub",
    r"MingY",
    r"(?:Lilith|NC)-Raws",
    r"织梦字幕组",
    r"枫叶字幕组",
    r"猎户手抄部",
    r"喵萌奶茶屋",
    r"漫猫字幕社",
    r"霜庭云花Sub",
    r"北宇治字幕组",
    r"氢气烤肉架",
    r"云歌字幕组",
    r"萌樱字幕组",
    r"极影字幕社",
    r"悠哈璃羽字幕社",
    r"❀拨雪寻春❀",
    r"沸羊羊(?:制作|字幕组)",
    r"(?:桜|樱)都字幕组",
    r"FROG(?:E|Web|)",
    r"UB(?:its|WEB|TV)",
];

static KNOWN: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)[-@\[￡【&]({})(?:$|[@.\s\]\[】&])",
        PATTERNS.join("|")
    ))
    .ok()
});

pub(super) struct CustomGroups(fancy_regex::Regex);

impl CustomGroups {
    pub(super) fn compile(patterns: &[String]) -> Result<Option<Self>> {
        let invalid = || {
            AppError::new("release_groups", "Enter up to 128 valid release-group patterns, one per line and at most 64 KiB in total.")
        };
        if patterns.len() > 128
            || patterns.iter().map(String::len).sum::<usize>() > 65536
            || patterns
                .iter()
                .any(|pattern| pattern.len() > 4000 || pattern.contains(['\r', '\n', '\0']))
        {
            return Err(invalid());
        }
        let rules = patterns
            .iter()
            .map(|pattern| pattern.trim())
            .filter(|pattern| !pattern.is_empty())
            .collect::<Vec<_>>();
        if rules.is_empty() {
            return Ok(None);
        }
        let pattern = format!(
            r"(?i)(?<=[-@\[￡【&])(?:{})(?=$|[@.\s\]\[】&])",
            rules.join("|")
        );
        fancy_regex::RegexBuilder::new(&pattern)
            .backtrack_limit(100_000)
            .delegate_size_limit(2 * 1024 * 1024)
            .delegate_dfa_size_limit(2 * 1024 * 1024)
            .build()
            .map(|regex| Some(Self(regex)))
            .map_err(|_| invalid())
    }

    pub(super) fn find(&self, text: &str) -> Result<Vec<(usize, String)>> {
        let mut groups = Vec::new();
        for group in self.0.find_iter(text) {
            let group = group.map_err(|_| {
                AppError::new(
                    "recognition_limit",
                    "Release-group matching exceeded its regular-expression execution limit.",
                )
            })?;
            if !group.as_str().is_empty() {
                let delimiter = text[..group.start()]
                    .char_indices()
                    .next_back()
                    .map_or(0, |(index, _)| index);
                groups.push((delimiter, group.as_str().to_owned()));
            }
        }
        Ok(groups)
    }
}

pub(super) fn known_groups(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut seen = Vec::new();
    let Some(known) = KNOWN.as_ref() else {
        return found;
    };
    for caps in known.captures_iter(text) {
        let Some(token) = caps.get(1) else {
            continue;
        };
        let name = token.as_str().to_string();
        if seen.iter().any(|existing: &String| existing == &name) {
            continue;
        }
        seen.push(name.clone());
        found.push((caps.get(0).map(|whole| whole.start()).unwrap_or(0), name));
    }
    found
}
