use crate::parser::{normalize_stat_text, template_of, ModKind, ParsedItem, ParsedMod};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Debug, Clone, Deserialize)]
pub struct StatCatalog {
    pub result: Vec<StatGroup>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StatGroup {
    pub id: String,
    pub entries: Vec<StatEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StatEntry {
    pub id: String,
    pub text: String,
    #[serde(rename = "type")]
    #[allow(dead_code)]
    pub kind: String,
}

#[derive(Debug, Clone)]
pub struct StatIndex {
    by_template: HashMap<String, Vec<IndexedStat>>,
}

#[derive(Debug, Clone)]
struct IndexedStat {
    id: String,
    group: String,
    local: bool,
}

impl StatIndex {
    pub fn from_catalog(catalog: &StatCatalog) -> Self {
        let mut by_template: HashMap<String, Vec<IndexedStat>> = HashMap::new();
        for group in &catalog.result {
            if group.id == "pseudo" {
                continue;
            }
            for entry in &group.entries {
                let local = entry.text.contains("(Local)") || entry.text.contains("(local)");
                let key = normalize_stat_text(&entry.text.replace('#', "#"));
                by_template.entry(key).or_default().push(IndexedStat {
                    id: entry.id.clone(),
                    group: group.id.clone(),
                    local,
                });
            }
        }
        Self { by_template }
    }

    pub fn match_mod(&self, item: &ParsedItem, parsed_mod: &ParsedMod) -> Option<String> {
        let key = if parsed_mod.template.is_empty() {
            template_of(&parsed_mod.text)
        } else {
            parsed_mod.template.clone()
        };
        let candidates = self.by_template.get(&key)?;
        let preferred = preferred_groups(parsed_mod.kind);
        let prefer_local = prefers_local(&item.item_class);

        let mut best: Option<&IndexedStat> = None;
        for group in preferred {
            let in_group: Vec<&IndexedStat> = candidates.iter().filter(|c| c.group == *group).collect();
            if in_group.is_empty() {
                continue;
            }
            best = pick_local(&in_group, prefer_local);
            if best.is_some() {
                break;
            }
        }
        if best.is_none() {
            best = pick_local(&candidates.iter().collect::<Vec<_>>(), prefer_local);
        }
        best.map(|c| c.id.clone())
    }
}

fn pick_local<'a>(candidates: &[&'a IndexedStat], prefer_local: bool) -> Option<&'a IndexedStat> {
    if candidates.is_empty() {
        return None;
    }
    if let Some(found) = candidates.iter().copied().find(|c| c.local == prefer_local) {
        return Some(found);
    }
    candidates.first().copied()
}

fn preferred_groups(kind: ModKind) -> &'static [&'static str] {
    match kind {
        ModKind::Implicit => &["implicit", "explicit"],
        ModKind::Enchant => &["enchant", "explicit"],
        ModKind::Rune => &["rune", "explicit"],
        ModKind::Fractured => &["fractured", "explicit"],
        ModKind::Crafted => &["crafted", "explicit"],
        ModKind::Desecrated => &["desecrated", "explicit"],
        ModKind::Skill => &["skill"],
        ModKind::Unique | ModKind::Explicit => &["explicit", "implicit"],
    }
}

fn prefers_local(item_class: &str) -> bool {
    let class = item_class.to_ascii_lowercase();
    const LOCAL: &[&str] = &[
        "claw",
        "dagger",
        "wand",
        "sword",
        "axe",
        "mace",
        "sceptre",
        "staff",
        "bow",
        "crossbow",
        "spear",
        "flail",
        "quarterstaff",
        "talisman",
        "helmet",
        "body armour",
        "gloves",
        "boots",
        "shield",
        "buckler",
        "focus",
        "quiver",
        "armour",
    ];
    LOCAL.iter().any(|needle| class.contains(needle))
}

#[derive(Debug, Clone, Deserialize)]
pub struct ItemCatalog {
    pub result: Vec<ItemGroup>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ItemGroup {
    pub entries: Vec<ItemEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ItemEntry {
    #[serde(rename = "type")]
    pub type_name: Option<String>,
    #[allow(dead_code)]
    pub name: Option<String>,
}

pub fn base_types(catalog: &ItemCatalog) -> Vec<String> {
    let mut bases = Vec::new();
    for group in &catalog.result {
        for entry in &group.entries {
            if let Some(type_name) = &entry.type_name {
                if !bases.iter().any(|b| b == type_name) {
                    bases.push(type_name.clone());
                }
            }
        }
    }
    bases.sort_by_key(|b| std::cmp::Reverse(b.len()));
    bases
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_item;

    fn catalog() -> StatCatalog {
        serde_json::from_str(
            r##"{
              "result": [
                {"id":"explicit","entries":[
                  {"id":"explicit.stat_3299347043","text":"# to maximum Life","type":"explicit"},
                  {"id":"explicit.stat_3372524247","text":"#% to Fire Resistance","type":"explicit"},
                  {"id":"explicit.stat_681332047","text":"#% increased Attack Speed","type":"explicit"},
                  {"id":"explicit.stat_210067635","text":"#% increased Attack Speed (Local)","type":"explicit"}
                ]},
                {"id":"implicit","entries":[
                  {"id":"implicit.stat_3299347043","text":"# to maximum Life","type":"implicit"}
                ]},
                {"id":"rune","entries":[
                  {"id":"rune.stat_3372524247","text":"#% to Fire Resistance","type":"rune"}
                ]}
              ]
            }"##,
        )
        .unwrap()
    }

    #[test]
    fn matches_life_and_prefers_local_attack_speed_on_spears() {
        let index = StatIndex::from_catalog(&catalog());
        let item = parse_item(
            "Item Class: Rings\nRarity: Rare\nDoom Loop\nGold Ring\n--------\n+15 to maximum Life\n+12% to Fire Resistance\n",
            &[],
        )
        .unwrap();
        assert_eq!(
            index.match_mod(&item, &item.mods[0]).as_deref(),
            Some("explicit.stat_3299347043")
        );

        let spear = parse_item(
            "Item Class: Spear\nRarity: Rare\nDoom Edge\nSoaring Spear\n--------\n36% increased Attack Speed\n",
            &[],
        )
        .unwrap();
        assert_eq!(
            index.match_mod(&spear, &spear.mods[0]).as_deref(),
            Some("explicit.stat_210067635")
        );
    }

    #[test]
    fn matches_rune_fire_res_to_rune_group() {
        let index = StatIndex::from_catalog(&catalog());
        let item = parse_item(
            "Item Class: Boots\nRarity: Rare\nGloom March\nCharmed Shoes\n--------\n+18% to Fire Resistance (rune)\n",
            &[],
        )
        .unwrap();
        assert_eq!(
            index.match_mod(&item, &item.mods[0]).as_deref(),
            Some("rune.stat_3372524247")
        );
    }
}
