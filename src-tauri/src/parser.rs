use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rarity {
    Normal,
    Magic,
    Rare,
    Unique,
    Currency,
    Gem,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModKind {
    Implicit,
    Explicit,
    Enchant,
    Rune,
    Crafted,
    Fractured,
    Desecrated,
    Unique,
    Skill,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedMod {
    pub text: String,
    pub kind: ModKind,
    pub values: Vec<f64>,
    pub template: String,
    pub tier: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ItemTotal {
    pub key: String,
    pub label: String,
    pub display: String,
    pub values: Vec<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedItem {
    pub item_class: String,
    pub rarity: Rarity,
    pub name: String,
    pub base_type: String,
    pub item_level: Option<u32>,
    pub quality: Option<i32>,
    pub sockets: Option<String>,
    pub corrupted: bool,
    pub unidentified: bool,
    pub totals: Vec<ItemTotal>,
    pub mods: Vec<ParsedMod>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
}

impl ParseError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

fn dash_line() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^-{3,}$").unwrap())
}

fn roll_range() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(\d+(?:\.\d+)?)\([^)]+\)").unwrap())
}

fn number_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[+-]?\d+(?:\.\d+)?").unwrap())
}

fn tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"\s*\((implicit|enchant|rune|crafted|fractured|desecrated|mutated|scourge)\)\s*$",
        )
        .unwrap()
    })
}

fn header_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^\{\s*(Implicit|Prefix|Suffix|Unique|Enchant|Rune|Crafted|Fractured|Desecrated|Corrupted)\b")
            .unwrap()
    })
}

pub fn parse_item(text: &str, known_bases: &[String]) -> Result<ParsedItem, ParseError> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return Err(ParseError::new("Clipboard is empty."));
    }
    if !trimmed.lines().any(|line| line.starts_with("Item Class:")) {
        return Err(ParseError::new(
            "Clipboard text is not an English Path of Exile 2 item. Hover an item and press the hotkey.",
        ));
    }

    let sections = split_sections(trimmed);
    if sections.is_empty() {
        return Err(ParseError::new("Could not read item sections."));
    }

    let header_lines: Vec<&str> = sections[0]
        .iter()
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty())
        .collect();

    let item_class = header_lines
        .iter()
        .find_map(|line| {
            line.strip_prefix("Item Class:")
                .map(|v| v.trim().to_string())
        })
        .ok_or_else(|| ParseError::new("Item text is missing Item Class."))?;

    let rarity_raw = header_lines
        .iter()
        .find_map(|line| line.strip_prefix("Rarity:").map(|v| v.trim().to_string()))
        .ok_or_else(|| ParseError::new("Item text is missing Rarity."))?;
    let rarity = parse_rarity(&rarity_raw, &item_class);

    let name_lines: Vec<&str> = header_lines
        .iter()
        .copied()
        .filter(|line| !line.starts_with("Item Class:") && !line.starts_with("Rarity:"))
        .collect();

    if name_lines.is_empty() {
        return Err(ParseError::new("Item text is missing a name."));
    }

    let (name, mut base_type) = match rarity {
        Rarity::Rare | Rarity::Unique if name_lines.len() >= 2 => {
            (name_lines[0].to_string(), name_lines[1].to_string())
        }
        Rarity::Rare | Rarity::Unique => (name_lines[0].to_string(), name_lines[0].to_string()),
        _ => {
            let displayed = name_lines[0].to_string();
            let base = extract_base(&displayed, known_bases).unwrap_or_else(|| displayed.clone());
            (displayed, base)
        }
    };

    if base_type.is_empty() {
        base_type = name.clone();
    }

    let mut item_level = None;
    let mut quality = None;
    let mut sockets = None;
    let mut corrupted = false;
    let mut unidentified = false;
    let mut totals = Vec::new();
    let mut mods = Vec::new();
    let mut pending_kind: Option<ModKind> = None;
    let mut pending_tier: Option<u8> = None;

    for section in sections.iter().skip(1) {
        for raw_line in section {
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }
            if line.eq_ignore_ascii_case("Corrupted") {
                corrupted = true;
                continue;
            }
            if line.eq_ignore_ascii_case("Unidentified") {
                unidentified = true;
                continue;
            }
            if line.eq_ignore_ascii_case("Mirrored")
                || line.eq_ignore_ascii_case("Sanctified")
                || line.starts_with("Note:")
            {
                continue;
            }
            if let Some(rest) = line.strip_prefix("Item Level:") {
                item_level = rest.trim().parse().ok();
                continue;
            }
            if let Some(rest) = line.strip_prefix("Quality:") {
                quality = parse_quality(rest);
                continue;
            }
            if let Some(rest) = line.strip_prefix("Sockets:") {
                sockets = Some(rest.trim().to_string());
                continue;
            }
            if line.starts_with("Requires:") || line.starts_with("Requirements:") {
                continue;
            }
            if line.starts_with("Level:")
                || line.starts_with("Str:")
                || line.starts_with("Dex:")
                || line.starts_with("Int:")
            {
                continue;
            }
            if header_re().is_match(line) {
                pending_kind = kind_from_header(line);
                pending_tier = tier_from_header(line);
                continue;
            }
            if let Some(total) = parse_total_line(line) {
                totals.push(total);
                continue;
            }
            if is_property_line(line) {
                continue;
            }
            if let Some(parsed) = parse_mod_line(line, pending_kind, pending_tier) {
                mods.push(parsed);
            }
        }
        pending_kind = None;
        pending_tier = None;
    }

    totals.sort_by_key(|total| total_sort_key(&total.key));

    Ok(ParsedItem {
        item_class,
        rarity,
        name,
        base_type,
        item_level,
        quality,
        sockets,
        corrupted,
        unidentified,
        totals,
        mods,
    })
}

fn split_sections(text: &str) -> Vec<Vec<String>> {
    let mut sections = Vec::new();
    let mut current = Vec::new();
    for line in text.lines() {
        if dash_line().is_match(line.trim()) {
            sections.push(current);
            current = Vec::new();
        } else {
            current.push(line.to_string());
        }
    }
    if !current.is_empty() {
        sections.push(current);
    }
    sections
}

fn parse_rarity(raw: &str, item_class: &str) -> Rarity {
    let class = item_class.to_ascii_lowercase();
    if class.contains("currency") {
        return Rarity::Currency;
    }
    if class.contains("gem") {
        return Rarity::Gem;
    }
    match raw.to_ascii_lowercase().as_str() {
        "normal" => Rarity::Normal,
        "magic" => Rarity::Magic,
        "rare" => Rarity::Rare,
        "unique" => Rarity::Unique,
        "currency" => Rarity::Currency,
        "gem" => Rarity::Gem,
        _ => Rarity::Unknown,
    }
}

fn parse_quality(rest: &str) -> Option<i32> {
    let digits: String = rest
        .chars()
        .skip_while(|c| !c.is_ascii_digit() && *c != '+' && *c != '-')
        .take_while(|c| c.is_ascii_digit() || *c == '+' || *c == '-')
        .collect();
    digits.parse().ok()
}

fn extract_base(name: &str, known_bases: &[String]) -> Option<String> {
    known_bases
        .iter()
        .filter(|base| !base.is_empty() && name.contains(base.as_str()))
        .max_by_key(|base| base.len())
        .cloned()
}

fn kind_from_header(line: &str) -> Option<ModKind> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("implicit") {
        Some(ModKind::Implicit)
    } else if lower.contains("enchant") {
        Some(ModKind::Enchant)
    } else if lower.contains("rune") {
        Some(ModKind::Rune)
    } else if lower.contains("crafted") {
        Some(ModKind::Crafted)
    } else if lower.contains("fractured") {
        Some(ModKind::Fractured)
    } else if lower.contains("desecrated") {
        Some(ModKind::Desecrated)
    } else if lower.contains("unique") {
        Some(ModKind::Unique)
    } else if lower.contains("prefix") || lower.contains("suffix") {
        Some(ModKind::Explicit)
    } else {
        None
    }
}

fn is_property_line(line: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "Quality:",
        "Armour:",
        "Evasion Rating:",
        "Energy Shield:",
        "Ward:",
        "Runic Ward:",
        "Block:",
        "Chance to Block:",
        "Block chance:",
        "Block Chance:",
        "Physical Damage:",
        "Elemental Damage:",
        "Fire Damage:",
        "Cold Damage:",
        "Lightning Damage:",
        "Chaos Damage:",
        "Critical Hit Chance:",
        "Critical Chance:",
        "Attacks per Second:",
        "Weapon Range:",
        "Reload Time:",
        "Spirit:",
        "Stack Size:",
        "Talisman Tier:",
        "Map Tier:",
        "Item Quantity:",
        "Item Rarity:",
        "Monster Pack Size:",
        "Waystone Tier:",
        "Revives Available:",
        "Limited to:",
        "Radius:",
        "Lasts",
        "Right click",
        "Left click",
    ];
    PREFIXES.iter().any(|prefix| line.starts_with(prefix))
}

fn tier_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\(Tier:\s*(\d+)\)").unwrap())
}

fn tier_from_header(line: &str) -> Option<u8> {
    tier_re()
        .captures(line)
        .and_then(|caps| caps.get(1))
        .and_then(|m| m.as_str().parse().ok())
}

pub fn display_tier(tier: u8) -> String {
    format!("T{tier}")
}

pub fn total_key_from_label(label: &str) -> Option<&'static str> {
    match label.trim().to_ascii_lowercase().as_str() {
        "armour" => Some("armour"),
        "evasion rating" | "evasion" => Some("evasion"),
        "energy shield" => Some("energy_shield"),
        "ward" | "runic ward" => Some("ward"),
        "block" | "chance to block" | "block chance" => Some("block"),
        "physical damage" => Some("physical_damage"),
        "elemental damage" => Some("elemental_damage"),
        "fire damage" => Some("fire_damage"),
        "cold damage" => Some("cold_damage"),
        "lightning damage" => Some("lightning_damage"),
        "chaos damage" => Some("chaos_damage"),
        "critical hit chance" | "critical chance" => Some("critical_hit_chance"),
        "attacks per second" => Some("attacks_per_second"),
        "weapon range" => Some("weapon_range"),
        "reload time" => Some("reload_time"),
        "spirit" => Some("spirit"),
        _ => None,
    }
}

pub fn total_label(key: &str) -> &'static str {
    match key {
        "armour" => "Armour",
        "evasion" => "Evasion Rating",
        "energy_shield" => "Energy Shield",
        "ward" => "Ward",
        "block" => "Block",
        "physical_damage" => "Physical Damage",
        "elemental_damage" => "Elemental Damage",
        "fire_damage" => "Fire Damage",
        "cold_damage" => "Cold Damage",
        "lightning_damage" => "Lightning Damage",
        "chaos_damage" => "Chaos Damage",
        "critical_hit_chance" => "Critical Hit Chance",
        "attacks_per_second" => "Attacks per Second",
        "weapon_range" => "Weapon Range",
        "reload_time" => "Reload Time",
        "spirit" => "Spirit",
        _ => "Total",
    }
}

pub fn total_sort_key(key: &str) -> u8 {
    match key {
        "armour" => 0,
        "evasion" => 1,
        "energy_shield" => 2,
        "ward" => 3,
        "block" => 4,
        "physical_damage" => 5,
        "elemental_damage" => 6,
        "fire_damage" => 7,
        "cold_damage" => 8,
        "lightning_damage" => 9,
        "chaos_damage" => 10,
        "critical_hit_chance" => 11,
        "attacks_per_second" => 12,
        "weapon_range" => 13,
        "reload_time" => 14,
        "spirit" => 15,
        _ => 16,
    }
}

pub fn item_total(key: &str, display: impl Into<String>) -> Option<ItemTotal> {
    let display = clean_total_display(&display.into());
    let values = extract_total_values(&display);
    if values.is_empty() {
        return None;
    }
    Some(ItemTotal {
        key: key.to_string(),
        label: total_label(key).to_string(),
        display,
        values,
    })
}

fn parse_total_line(line: &str) -> Option<ItemTotal> {
    let (label, rest) = line.split_once(':')?;
    let key = total_key_from_label(label)?;
    item_total(key, rest)
}

fn extract_total_values(display: &str) -> Vec<f64> {
    // Damage ranges use a hyphen, which extract_values would otherwise treat as a minus sign.
    extract_values(&display.replace('-', " "))
}

fn clean_total_display(raw: &str) -> String {
    let mut display = raw.trim().to_string();
    let lower = display.to_ascii_lowercase();
    if let Some(stripped) = lower.strip_suffix("(augmented)") {
        display = display[..stripped.len()].trim().to_string();
    }
    display
}

fn parse_mod_line(
    line: &str,
    pending_kind: Option<ModKind>,
    pending_tier: Option<u8>,
) -> Option<ParsedMod> {
    if line.starts_with('{') || line.starts_with('(') && line.ends_with(')') && !line.contains(' ')
    {
        return None;
    }
    if line.starts_with("Grants Skill:") {
        return Some(ParsedMod {
            text: line.to_string(),
            kind: ModKind::Skill,
            values: Vec::new(),
            template: template_of(line),
            tier: pending_tier,
        });
    }

    let mut kind = pending_kind.unwrap_or(ModKind::Explicit);
    let mut text = line.to_string();
    let mut rightmost_tag: Option<ModKind> = None;
    while let Some(caps) = tag_re().captures(&text) {
        let tag_kind = match caps.get(1).map(|m| m.as_str()).unwrap_or("") {
            "implicit" => ModKind::Implicit,
            "enchant" => ModKind::Enchant,
            "rune" => ModKind::Rune,
            "crafted" => ModKind::Crafted,
            "fractured" => ModKind::Fractured,
            "desecrated" => ModKind::Desecrated,
            _ => kind,
        };
        if rightmost_tag.is_none() {
            rightmost_tag = Some(tag_kind);
        }
        text = tag_re().replace(&text, "").trim().to_string();
    }
    if let Some(tag_kind) = rightmost_tag {
        kind = tag_kind;
    }

    text = roll_range().replace_all(&text, "$1").to_string();
    text = text.trim().to_string();
    if text.is_empty() {
        return None;
    }

    let values = extract_values(&text);
    // Unique flavour text is prose with no roll and no modifier header.
    if values.is_empty() && pending_kind.is_none() && rightmost_tag.is_none() {
        return None;
    }
    Some(ParsedMod {
        template: template_of(&text),
        text,
        kind,
        values,
        tier: pending_tier,
    })
}

pub fn extract_values(text: &str) -> Vec<f64> {
    number_re()
        .find_iter(text)
        .filter_map(|m| m.as_str().parse::<f64>().ok())
        .collect()
}

pub fn template_of(text: &str) -> String {
    let replaced = number_re().replace_all(text, "#");
    normalize_stat_text(&replaced)
}

pub fn normalize_stat_text(text: &str) -> String {
    let mut out = text.replace('\n', " ");
    out = out.replace("(Local)", "");
    out = out.replace("(local)", "");
    out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    out = out.trim().trim_start_matches('+').to_string();
    out.to_ascii_lowercase()
}

pub fn default_min(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let roll = if values.len() >= 2 && values[0] > 0.0 && values[1] > 0.0 {
        (values[0] + values[1]) / 2.0
    } else {
        values[0]
    };
    if roll <= 0.0 {
        return Some(roll);
    }
    let loosened = if roll >= 10.0 {
        (roll * 0.9).round()
    } else if roll >= 2.0 {
        (roll - 1.0).max(1.0)
    } else {
        roll
    };
    Some(loosened)
}

pub fn default_selected(item: &ParsedItem, parsed_mod: &ParsedMod) -> bool {
    if matches!(item.rarity, Rarity::Unique | Rarity::Currency | Rarity::Gem) {
        return false;
    }
    matches!(
        parsed_mod.kind,
        ModKind::Explicit
            | ModKind::Fractured
            | ModKind::Crafted
            | ModKind::Desecrated
            | ModKind::Unique
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const RARE_BOOTS_ADVANCED: &str = r#"Item Class: Boots
Rarity: Rare
Gloom March
Charmed Shoes
--------
Quality: +20% (augmented)
Evasion Rating: 245 (augmented)
Energy Shield: 76 (augmented)
--------
Requires: Level 70, 51 Dex, 51 Int
--------
Sockets: S 
--------
Item Level: 71
--------
+18% to Fire Resistance (rune)
--------
{ Prefix Modifier "Aqua" (Tier: 4) — Mana }
+77(65-79) to maximum Mana
{ Prefix Modifier "Rotund" (Tier: 3) — Life }
+108(100-119) to maximum Life
{ Prefix Modifier "Cherub's" (Tier: 1) — Evasion, Energy Shield }
+76(65-78) to Evasion Rating
+24(22-25) to maximum Energy Shield
{ Suffix Modifier "of Convalescence" (Tier: 2) — Life }
17.8(13.1-18) Life Regeneration per second
{ Suffix Modifier "of Exile" (Tier: 2) — Chaos, Resistance }
+23(20-23)% to Chaos Resistance
{ Suffix Modifier "of the Savant" (Tier: 2) — Attribute }
+29(28-30) to Intelligence
"#;

    const RARE_SPEAR_PLAIN: &str = r#"Item Class: Spear
Rarity: Rare
Doom Edge
Soaring Spear
--------
Physical Damage: 35-65
Critical Hit Chance: 5.00%
Attacks per Second: 2.82 (augmented)
--------
Requires: Level 70, 41 Str, 115 Dex
--------
Sockets: S S
--------
Item Level: 82
--------
14% increased Attack Speed (enchant)
--------
6% increased Attack Speed (rune)
Can roll Destruction modifiers (rune)
Bonded: +6% to all Elemental Resistances (rune)
--------
Grants Skill: Spear Throw
--------
30% increased effect of Socketed Augment Items (fractured) (crafted)
30% increased Explicit Speed Modifier magnitudes
+13% to Critical Damage Bonus
36% increased Attack Speed
+431 to Accuracy Rating (crafted)
10% increased Attack Speed (crafted)
--------
Corrupted
"#;

    const MAGIC_SWORD: &str = r#"Item Class: Two Hand Swords
Rarity: Magic
Crackling Saw Blade of Conflict
--------
Physical Damage: 49-73
Lightning Damage: 2-54 (augmented)
Critical Hit Chance: 5.00%
Attacks per Second: 1.15
--------
Requires: Level 37, 44 Str, 32 Dex
--------
Item Level: 38
--------
{ Implicit Modifier }
Skills used while Readied have 25(20-25)% increased Area of Effect (implicit)
--------
{ Prefix Modifier "Crackling" (Tier: 7) — Damage, Elemental, Lightning, Attack }
Adds 2(1-4) to 54(48-70) Lightning Damage
{ Suffix Modifier "of Conflict" (Tier: 3) — Attack }
+3 to Level of all Melee Skills
"#;

    const UNIQUE_HELMET: &str = r#"Item Class: Helmets
Rarity: Unique
Abyssus
Goliath Greathelm
--------
Armour: 1157 (augmented)
--------
Requires: Level 58, 82 Str
--------
Item Level: 79
--------
{ Unique Modifier — Defences }
295(200-300)% increased Armour
{ Unique Modifier — Critical }
30(30-40)% increased Critical Hit Chance
{ Unique Modifier — Attribute }
+15(10-20) to all Attributes
{ Unique Modifier — Damage, Physical, Attack }
Every Rage also grants 1 to 3 Added Physical Damage to Melee Attacks
{ Unique Modifier }
Every Rage also grants 1% increased physical Damage Taken
{ Unique Modifier }
Every Rage also grants 1 Life gained per enemy killed
{ Unique Modifier }
Extra gore — Unscalable Value
--------
When you have slain all of your enemies,
what is left to fear?
"#;

    const RARE_RING: &str = r#"Item Class: Rings
Rarity: Rare
Doom Loop
Gold Ring
--------
Requirements:
Level: 16
--------
Item Level: 45
--------
+15 to maximum Life
+12% to Fire Resistance
+18% to Cold Resistance
--------
"#;

    const CHAOS_ORB: &str = r#"Item Class: Stackable Currency
Rarity: Currency
Chaos Orb
--------
Stack Size: 1/20
--------
Reforges a rare item with new random modifiers
"#;

    #[test]
    fn rejects_non_item_text() {
        let err = parse_item("hello there", &[]).unwrap_err();
        assert!(err.message.contains("not an English"));
    }

    #[test]
    fn parses_advanced_rare_boots() {
        let item = parse_item(RARE_BOOTS_ADVANCED, &[]).unwrap();
        assert_eq!(item.item_class, "Boots");
        assert_eq!(item.rarity, Rarity::Rare);
        assert_eq!(item.name, "Gloom March");
        assert_eq!(item.base_type, "Charmed Shoes");
        assert_eq!(item.item_level, Some(71));
        assert_eq!(item.quality, Some(20));
        assert_eq!(
            item.totals
                .iter()
                .map(|total| (
                    total.key.as_str(),
                    total.display.as_str(),
                    total.values.clone()
                ))
                .collect::<Vec<_>>(),
            vec![
                ("evasion", "245", vec![245.0]),
                ("energy_shield", "76", vec![76.0]),
            ]
        );
        assert_eq!(item.mods.len(), 8);
        assert_eq!(item.mods[0].kind, ModKind::Rune);
        assert_eq!(item.mods[0].text, "+18% to Fire Resistance");
        assert_eq!(item.mods[2].text, "+108 to maximum Life");
        assert_eq!(item.mods[2].values, vec![108.0]);
        assert_eq!(item.mods[2].template, "# to maximum life");
        assert_eq!(item.mods[2].tier, Some(3));
        assert_eq!(item.mods[3].tier, Some(1));
        assert_eq!(display_tier(1), "T1");
        assert_eq!(item.mods[3].text, "+76 to Evasion Rating");
        assert_eq!(item.mods[4].text, "+24 to maximum Energy Shield");
        assert_eq!(item.mods[5].values, vec![17.8]);
        assert!(!item.corrupted);
    }

    #[test]
    fn parses_plain_rare_spear_with_tags() {
        let item = parse_item(RARE_SPEAR_PLAIN, &[]).unwrap();
        assert_eq!(item.name, "Doom Edge");
        assert_eq!(item.base_type, "Soaring Spear");
        assert_eq!(item.item_level, Some(82));
        assert_eq!(
            item.totals
                .iter()
                .map(|total| (total.key.as_str(), total.display.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("physical_damage", "35-65"),
                ("critical_hit_chance", "5.00%"),
                ("attacks_per_second", "2.82"),
            ]
        );
        assert_eq!(item.totals[0].values, vec![35.0, 65.0]);
        assert!(item.corrupted);
        assert_eq!(item.sockets.as_deref(), Some("S S"));
        let kinds: Vec<_> = item
            .mods
            .iter()
            .map(|m| (m.kind, m.text.as_str()))
            .collect();
        assert!(kinds.contains(&(ModKind::Enchant, "14% increased Attack Speed")));
        assert!(kinds.contains(&(ModKind::Rune, "6% increased Attack Speed")));
        assert!(kinds
            .iter()
            .any(|(k, t)| *k == ModKind::Rune && t.contains("Bonded:")));
        assert!(kinds
            .iter()
            .any(|(k, t)| *k == ModKind::Skill && t.contains("Spear Throw")));
        assert!(kinds
            .iter()
            .any(|(k, t)| *k == ModKind::Crafted && t.contains("Socketed Augment")));
        assert!(kinds.contains(&(ModKind::Explicit, "36% increased Attack Speed")));
        assert!(kinds.contains(&(ModKind::Crafted, "+431 to Accuracy Rating")));
    }

    #[test]
    fn parses_magic_sword_and_extracts_base() {
        let bases = vec!["Saw Blade".into(), "Blade".into()];
        let item = parse_item(MAGIC_SWORD, &bases).unwrap();
        assert_eq!(item.rarity, Rarity::Magic);
        assert_eq!(item.name, "Crackling Saw Blade of Conflict");
        assert_eq!(item.base_type, "Saw Blade");
        assert_eq!(
            item.totals
                .iter()
                .map(|total| (total.key.as_str(), total.display.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("physical_damage", "49-73"),
                ("lightning_damage", "2-54"),
                ("critical_hit_chance", "5.00%"),
                ("attacks_per_second", "1.15"),
            ]
        );
        assert_eq!(item.mods[0].kind, ModKind::Implicit);
        assert_eq!(
            item.mods[0].text,
            "Skills used while Readied have 25% increased Area of Effect"
        );
        assert_eq!(item.mods[1].text, "Adds 2 to 54 Lightning Damage");
        assert_eq!(item.mods[1].values, vec![2.0, 54.0]);
        assert_eq!(item.mods[2].text, "+3 to Level of all Melee Skills");
    }

    #[test]
    fn parses_unique_and_skips_flavour() {
        let item = parse_item(UNIQUE_HELMET, &[]).unwrap();
        assert_eq!(item.rarity, Rarity::Unique);
        assert_eq!(item.name, "Abyssus");
        assert_eq!(item.base_type, "Goliath Greathelm");
        assert_eq!(item.totals.len(), 1);
        assert_eq!(item.totals[0].key, "armour");
        assert_eq!(item.totals[0].display, "1157");
        assert_eq!(item.totals[0].values, vec![1157.0]);
        assert!(item.mods.iter().all(|m| m.kind == ModKind::Unique));
        assert!(item.mods.iter().any(|m| m.text == "295% increased Armour"));
        assert!(!item
            .mods
            .iter()
            .any(|m| m.text.contains("what is left to fear")));
    }

    #[test]
    fn parses_simple_rare_ring() {
        let item = parse_item(RARE_RING, &[]).unwrap();
        assert!(item.mods.iter().all(|parsed_mod| parsed_mod.tier.is_none()));
        assert_eq!(item.base_type, "Gold Ring");
        assert_eq!(item.item_level, Some(45));
        assert!(item.totals.is_empty());
        assert_eq!(item.mods.len(), 3);
        assert_eq!(item.mods[0].values, vec![15.0]);
        assert!(default_selected(&item, &item.mods[0]));
        assert_eq!(default_min(&item.mods[0].values), Some(14.0));
        assert_eq!(default_min(&[15.0]), Some(14.0));
    }

    #[test]
    fn parses_currency() {
        let item = parse_item(CHAOS_ORB, &[]).unwrap();
        assert_eq!(item.rarity, Rarity::Currency);
        assert_eq!(item.name, "Chaos Orb");
        assert_eq!(item.base_type, "Chaos Orb");
        assert!(item.totals.is_empty());
        assert!(item.mods.is_empty());
    }

    #[test]
    fn parses_block_ward_and_spirit_totals() {
        let shield = parse_item(
            "Item Class: Bucklers\nRarity: Rare\nTempest Emblem\nPearl Buckler\n--------\nBlock chance: 20%\nEvasion Rating: 336 (augmented)\n--------\nItem Level: 70\n",
            &[],
        )
        .unwrap();
        assert_eq!(
            shield
                .totals
                .iter()
                .map(|total| (total.key.as_str(), total.display.as_str()))
                .collect::<Vec<_>>(),
            vec![("evasion", "336"), ("block", "20%")]
        );

        let sceptre = parse_item(
            "Item Class: Sceptres\nRarity: Rare\nOmen Sceptre\nOmen Sceptre\n--------\nSpirit: 100\n--------\nItem Level: 76\n",
            &[],
        )
        .unwrap();
        assert_eq!(sceptre.totals[0].key, "spirit");
        assert_eq!(sceptre.totals[0].values, vec![100.0]);

        let ward = parse_item(
            "Item Class: Helmets\nRarity: Rare\nWard Hat\nFelt Cap\n--------\nRunic Ward: 42\n--------\nItem Level: 50\n",
            &[],
        )
        .unwrap();
        assert_eq!(ward.totals[0].key, "ward");
        assert_eq!(ward.totals[0].display, "42");
    }

    #[test]
    fn template_strips_plus_and_numbers() {
        assert_eq!(template_of("+15 to maximum Life"), "# to maximum life");
        assert_eq!(
            template_of("+12% to Fire Resistance"),
            "#% to fire resistance"
        );
        assert_eq!(
            template_of("Adds 5 to 10 Physical Damage"),
            "adds # to # physical damage"
        );
    }
}
