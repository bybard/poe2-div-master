use crate::parser::{default_min, default_selected, ParsedItem, Rarity};
use crate::rate_limit::{headers_to_map, RateLimitWait, RateLimiter, SearchBudget};
use crate::stats::{base_types, ItemCatalog, StatCatalog, StatIndex};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const TRADE_HOST: &str = "https://pathofexile2.com";
pub const DEFAULT_LEAGUE: &str = "Conquerors of Wraeclast";
pub const LEAGUES: &[&str] = &[
    "Conquerors of Wraeclast",
    "HC Conquerors of Wraeclast",
    "Standard",
    "Hardcore",
];
const CACHE_TTL: Duration = Duration::from_secs(120);
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModView {
    pub index: usize,
    pub text: String,
    pub kind: String,
    pub stat_id: Option<String>,
    pub min: Option<f64>,
    pub selected: bool,
    pub values: Vec<f64>,
    pub template: String,
    pub tier: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemView {
    pub item_class: String,
    pub rarity: String,
    pub name: String,
    pub base_type: String,
    pub item_level: Option<u32>,
    pub quality: Option<i32>,
    pub sockets: Option<String>,
    pub corrupted: bool,
    pub unidentified: bool,
    pub mods: Vec<ModView>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SearchSelection {
    pub index: usize,
    pub min: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SearchRequest {
    pub league: String,
    pub item: ItemView,
    pub selected: Vec<SearchSelection>,
    pub instant_buyout: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ListingStat {
    pub kind: String,
    pub text: String,
    pub values: Vec<f64>,
    pub template: String,
    pub tier: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompareRow {
    pub label: String,
    pub yours: Option<String>,
    pub theirs: Option<String>,
    pub yours_tier: Option<String>,
    pub theirs_tier: Option<String>,
    pub result: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ListingView {
    pub amount: Option<f64>,
    pub currency: Option<String>,
    pub currency_label: String,
    pub seller: String,
    pub item_name: String,
    pub item_level: Option<u32>,
    pub stats: Vec<ListingStat>,
    pub verdict: String,
    pub verdict_kind: String,
    pub rows: Vec<CompareRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchResult {
    pub total: u64,
    pub listings: Vec<ListingView>,
    pub trade_url: String,
    pub cached: bool,
    pub query: Value,
    pub filter_count: usize,
    pub filters_tight: bool,
    pub match_note: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind")]
pub enum TradeError {
    #[serde(rename = "rate_limited")]
    RateLimited { wait_seconds: u64, message: String },
    #[serde(rename = "http")]
    Http { status: u16, message: String },
    #[serde(rename = "message")]
    Message { message: String },
}

impl From<RateLimitWait> for TradeError {
    fn from(wait: RateLimitWait) -> Self {
        TradeError::RateLimited {
            wait_seconds: wait.wait_seconds,
            message: wait.message,
        }
    }
}

struct CachedSearch {
    stored_at: Instant,
    result: SearchResult,
}

pub struct TradeClient {
    http: reqwest::Client,
    search_limit: Mutex<RateLimiter>,
    fetch_limit: Mutex<RateLimiter>,
    cache: Mutex<HashMap<String, CachedSearch>>,
    pub stats: Mutex<Option<StatIndex>>,
    pub bases: Mutex<Vec<String>>,
}

impl TradeClient {
    pub fn new() -> Result<Self, TradeError> {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| TradeError::Message {
                message: format!("Could not start HTTP client: {e}"),
            })?;
        Ok(Self {
            http,
            search_limit: Mutex::new(RateLimiter::default()),
            fetch_limit: Mutex::new(RateLimiter::default()),
            cache: Mutex::new(HashMap::new()),
            stats: Mutex::new(None),
            bases: Mutex::new(Vec::new()),
        })
    }

    pub async fn load_catalogs(&self) -> Result<(), TradeError> {
        let stats: StatCatalog = self
            .get_json(&format!("{TRADE_HOST}/api/trade/data/stats"))
            .await?;
        let items: ItemCatalog = self
            .get_json(&format!("{TRADE_HOST}/api/trade/data/items"))
            .await?;
        *self.stats.lock().unwrap() = Some(StatIndex::from_catalog(&stats));
        *self.bases.lock().unwrap() = base_types(&items);
        Ok(())
    }

    pub fn bases(&self) -> Vec<String> {
        self.bases.lock().unwrap().clone()
    }

    pub fn item_view(&self, item: &ParsedItem) -> ItemView {
        let stats = self.stats.lock().unwrap();
        let mods = item
            .mods
            .iter()
            .enumerate()
            .map(|(index, parsed_mod)| {
                let stat_id = stats
                    .as_ref()
                    .and_then(|index_stats| index_stats.match_mod(item, parsed_mod));
                ModView {
                    index,
                    text: parsed_mod.text.clone(),
                    kind: format!("{:?}", parsed_mod.kind).to_ascii_lowercase(),
                    stat_id: stat_id.clone(),
                    min: default_min(&parsed_mod.values),
                    selected: default_selected(item, parsed_mod) && stat_id.is_some(),
                    values: parsed_mod.values.clone(),
                    template: parsed_mod.template.clone(),
                    tier: parsed_mod.tier.map(crate::parser::display_tier),
                }
            })
            .collect();
        ItemView {
            item_class: item.item_class.clone(),
            rarity: rarity_label(item.rarity).to_string(),
            name: item.name.clone(),
            base_type: item.base_type.clone(),
            item_level: item.item_level,
            quality: item.quality,
            sockets: item.sockets.clone(),
            corrupted: item.corrupted,
            unidentified: item.unidentified,
            mods,
        }
    }

    pub fn search_wait(&self) -> Option<RateLimitWait> {
        self.search_limit.lock().unwrap().wait_needed()
    }

    pub fn search_budget(&self) -> SearchBudget {
        self.search_limit.lock().unwrap().snapshot()
    }

    pub async fn search(&self, request: SearchRequest) -> Result<SearchResult, TradeError> {
        if !LEAGUES.iter().any(|league| *league == request.league) {
            return Err(TradeError::Message {
                message: "Unknown league. Pick one from the list.".into(),
            });
        }
        let query = build_query(&request);
        let cache_key = format!("{}:{}", request.league, query);
        if let Some(cached) = self.cache_get(&cache_key) {
            return Ok(cached);
        }
        let filter_count = request.selected.len();
        let filters_tight = filter_count >= 3;

        if let Some(wait) = self.search_limit.lock().unwrap().wait_needed() {
            return Err(wait.into());
        }

        let encoded_league = urlencoding::encode(&request.league);
        let url = format!("{TRADE_HOST}/api/trade/search/poe2/{encoded_league}");
        self.search_limit.lock().unwrap().record_request();
        let response = self
            .http
            .post(&url)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .header("Origin", TRADE_HOST)
            .header("Referer", format!("{TRADE_HOST}/trade"))
            .json(&query)
            .send()
            .await
            .map_err(|e| TradeError::Message {
                message: format!("Search request failed: {e}"),
            })?;

        let status = response.status().as_u16();
        let header_map = headers_to_map(response.headers());
        self.search_limit
            .lock()
            .unwrap()
            .observe_headers(&header_map, status);

        if status == 429 {
            let wait = self
                .search_limit
                .lock()
                .unwrap()
                .wait_needed()
                .unwrap_or(RateLimitWait {
                    wait_seconds: 60,
                    message: "Trade site rate limit: wait 60s.".into(),
                });
            return Err(wait.into());
        }
        if status == 401 {
            return Err(TradeError::Http {
                status,
                message: "Trade search returned 401 Unauthorized. Anonymous search may now require login.".into(),
            });
        }
        if !response.status().is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(TradeError::Http {
                status,
                message: format!("Search failed ({status}): {body}"),
            });
        }

        let payload: SearchResponse = response.json().await.map_err(|e| TradeError::Message {
            message: format!("Could not read search response: {e}"),
        })?;
        if let Some(error) = payload.error {
            return Err(TradeError::Message {
                message: error.message.unwrap_or_else(|| "Search returned an error.".into()),
            });
        }

        let search_id = payload.id.unwrap_or_default();
        let ids: Vec<String> = payload.result.unwrap_or_default().into_iter().take(10).collect();
        let listings = if ids.is_empty() {
            Vec::new()
        } else {
            self.fetch_listings(&ids, &search_id, &request).await?
        };

        let trade_url = format!(
            "{TRADE_HOST}/trade/search/poe2/{encoded_league}/{search_id}"
        );
        let total = payload.total.unwrap_or(listings.len() as u64);
        let result = SearchResult {
            total,
            listings,
            trade_url,
            cached: false,
            query,
            filter_count,
            filters_tight,
            match_note: match_note(total, filter_count, filters_tight),
        };
        self.cache_put(cache_key, result.clone());
        Ok(result)
    }

    async fn fetch_listings(
        &self,
        ids: &[String],
        search_id: &str,
        request: &SearchRequest,
    ) -> Result<Vec<ListingView>, TradeError> {
        if let Some(wait) = self.fetch_limit.lock().unwrap().wait_needed() {
            return Err(wait.into());
        }
        let joined = ids.join(",");
        let url = format!(
            "{TRADE_HOST}/api/trade/fetch/{joined}?query={}&realm=poe2",
            urlencoding::encode(search_id)
        );
        self.fetch_limit.lock().unwrap().record_request();
        let response = self
            .http
            .get(&url)
            .header("Accept", "application/json")
            .header("Origin", TRADE_HOST)
            .header("Referer", format!("{TRADE_HOST}/trade"))
            .send()
            .await
            .map_err(|e| TradeError::Message {
                message: format!("Fetch request failed: {e}"),
            })?;
        let status = response.status().as_u16();
        let header_map = headers_to_map(response.headers());
        self.fetch_limit
            .lock()
            .unwrap()
            .observe_headers(&header_map, status);
        if status == 429 {
            let wait = self
                .fetch_limit
                .lock()
                .unwrap()
                .wait_needed()
                .unwrap_or(RateLimitWait {
                    wait_seconds: 10,
                    message: "Trade fetch rate limit: wait 10s.".into(),
                });
            return Err(wait.into());
        }
        if !response.status().is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(TradeError::Http {
                status,
                message: format!("Fetch failed ({status}): {body}"),
            });
        }
        let payload: FetchResponse = response.json().await.map_err(|e| TradeError::Message {
            message: format!("Could not read fetch response: {e}"),
        })?;
        Ok(payload
            .result
            .into_iter()
            .flatten()
            .map(|entry| {
                let price = entry.listing.as_ref().and_then(|l| l.price.as_ref());
                let currency = price.and_then(|p| p.currency.clone());
                ListingView {
                    amount: price.and_then(|p| p.amount),
                    currency_label: currency_label(currency.as_deref()),
                    currency,
                    seller: entry
                        .listing
                        .as_ref()
                        .and_then(|l| l.account.as_ref())
                        .and_then(|a| a.name.clone())
                        .unwrap_or_else(|| "Unknown seller".into()),
                    item_name: entry
                        .item
                        .as_ref()
                        .map(|item| {
                            let name = item.name.clone().unwrap_or_default();
                            let type_line = item.type_line.clone().unwrap_or_default();
                            if name.is_empty() {
                                type_line
                            } else if type_line.is_empty() || name == type_line {
                                name
                            } else {
                                format!("{name} {type_line}")
                            }
                        })
                        .unwrap_or_default(),
                    item_level: entry.item.as_ref().and_then(|item| item.ilvl),
                    stats: entry
                        .item
                        .as_ref()
                        .map(listing_stats)
                        .unwrap_or_default(),
                    verdict: String::new(),
                    verdict_kind: String::new(),
                    rows: Vec::new(),
                }
            })
            .map(|mut listing| {
                let (verdict, verdict_kind, rows) =
                    compare_listing(&request.item, &request.selected, &listing.stats);
                listing.verdict = verdict;
                listing.verdict_kind = verdict_kind;
                listing.rows = rows;
                listing
            })
            .collect())
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(&self, url: &str) -> Result<T, TradeError> {
        let response = self
            .http
            .get(url)
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|e| TradeError::Message {
                message: format!("Catalog request failed: {e}"),
            })?;
        if !response.status().is_success() {
            return Err(TradeError::Http {
                status: response.status().as_u16(),
                message: format!("Catalog request failed ({})", response.status()),
            });
        }
        response.json().await.map_err(|e| TradeError::Message {
            message: format!("Could not read catalog: {e}"),
        })
    }

    fn cache_get(&self, key: &str) -> Option<SearchResult> {
        let mut cache = self.cache.lock().unwrap();
        cache.retain(|_, value| value.stored_at.elapsed() < CACHE_TTL);
        cache.get(key).map(|cached| {
            let mut result = cached.result.clone();
            result.cached = true;
            result
        })
    }

    fn cache_put(&self, key: String, result: SearchResult) {
        self.cache.lock().unwrap().insert(
            key,
            CachedSearch {
                stored_at: Instant::now(),
                result,
            },
        );
    }
}

pub fn build_query(request: &SearchRequest) -> Value {
    let mut query = json!({
        "status": { "option": if request.instant_buyout { "securable" } else { "available" } },
        "stats": [{ "type": "and", "filters": [] }],
    });

    let rarity = request.item.rarity.to_ascii_lowercase();
    if rarity == "unique" {
        query["name"] = json!(request.item.name);
        query["type"] = json!(request.item.base_type);
    } else if rarity == "currency" || rarity == "gem" {
        query["type"] = json!(request.item.base_type);
    } else {
        query["type"] = json!(request.item.base_type);
        if matches!(rarity.as_str(), "normal" | "magic" | "rare") {
            query["filters"] = json!({
                "type_filters": { "filters": { "rarity": { "option": rarity } } }
            });
        }
    }

    let mut filters = Vec::new();
    for selection in &request.selected {
        if let Some(parsed_mod) = request.item.mods.iter().find(|m| m.index == selection.index) {
            if let Some(stat_id) = &parsed_mod.stat_id {
                let mut filter = json!({ "id": stat_id, "disabled": false });
                if let Some(min) = selection.min.or(parsed_mod.min) {
                    filter["value"] = json!({ "min": min });
                }
                filters.push(filter);
            }
        }
    }
    query["stats"] = json!([{ "type": "and", "filters": filters }]);

    json!({
        "query": query,
        "sort": { "price": "asc" }
    })
}

fn rarity_label(rarity: Rarity) -> &'static str {
    match rarity {
        Rarity::Normal => "Normal",
        Rarity::Magic => "Magic",
        Rarity::Rare => "Rare",
        Rarity::Unique => "Unique",
        Rarity::Currency => "Currency",
        Rarity::Gem => "Gem",
        Rarity::Unknown => "Unknown",
    }
}

pub fn match_note(total: u64, filter_count: usize, filters_tight: bool) -> String {
    if total == 0 {
        return format!(
            "No listings matched. This search used {filter_count} stat filter{}. A tight search can hide cheaper similar items.",
            if filter_count == 1 { "" } else { "s" }
        );
    }
    if total == 1 {
        let tightness = if filters_tight {
            "The filters were tight"
        } else {
            "The filters may still be narrower than the market"
        };
        return format!(
            "Only 1 listing matched. That price is one seller's ask, not a typical value. {tightness}: {filter_count} stat filter{} used. Untick a less important mod and search again to see more listings. No typical price is shown from a single listing.",
            if filter_count == 1 { "" } else { "s" }
        );
    }
    format!(
        "{total} listings matched. Showing the cheapest ones. This search used {filter_count} stat filter{}.",
        if filter_count == 1 { "" } else { "s" }
    )
}

fn listing_stats(item: &FetchItem) -> Vec<ListingStat> {
    let mut stats = Vec::new();
    push_stats(&mut stats, "implicit", item.implicit_mods.as_deref());
    push_stats(&mut stats, "enchant", item.enchant_mods.as_deref());
    push_stats(&mut stats, "rune", item.rune_mods.as_deref());
    push_stats(&mut stats, "explicit", item.explicit_mods.as_deref());
    push_stats(&mut stats, "fractured", item.fractured_mods.as_deref());
    push_stats(&mut stats, "crafted", item.crafted_mods.as_deref());
    push_stats(&mut stats, "desecrated", item.desecrated_mods.as_deref());
    stats
}

fn push_stats(stats: &mut Vec<ListingStat>, kind: &str, lines: Option<&[FetchMod]>) {
    if let Some(lines) = lines {
        for line in lines {
            if let Some(text) = line.text() {
                stats.push(ListingStat {
                    kind: line.kind(kind),
                    values: crate::parser::extract_values(&text),
                    template: crate::parser::template_of(&text),
                    tier: line.tier_label(),
                    text,
                });
            }
        }
    }
}

fn clean_mod_text(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '[' {
            let mut inner = String::new();
            for next in chars.by_ref() {
                if next == ']' {
                    break;
                }
                inner.push(next);
            }
            if let Some((_, display)) = inner.split_once('|') {
                out.push_str(display);
            } else {
                out.push_str(&inner);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn currency_label(code: Option<&str>) -> String {
    match code.unwrap_or("") {
        "aug" => "Orb of Augmentation".into(),
        "transmute" => "Orb of Transmutation".into(),
        "alch" => "Orb of Alchemy".into(),
        "chance" => "Orb of Chance".into(),
        "regal" => "Regal Orb".into(),
        "exalted" | "exa" => "Exalted Orb".into(),
        "chaos" => "Chaos Orb".into(),
        "divine" => "Divine Orb".into(),
        "vaal" => "Vaal Orb".into(),
        "annul" => "Orb of Annulment".into(),
        "mirror" => "Mirror of Kalandra".into(),
        "exalted_divine" => "Exalted or Divine".into(),
        other if !other.is_empty() => other.to_string(),
        _ => "unpriced".into(),
    }
}

#[derive(Debug, Deserialize)]
struct SearchResponse {
    id: Option<String>,
    total: Option<u64>,
    result: Option<Vec<String>>,
    error: Option<ApiError>,
}

#[derive(Debug, Deserialize)]
struct ApiError {
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FetchResponse {
    result: Vec<Option<FetchEntry>>,
}

#[derive(Debug, Deserialize)]
struct FetchEntry {
    listing: Option<FetchListing>,
    item: Option<FetchItem>,
}

#[derive(Debug, Deserialize)]
struct FetchListing {
    price: Option<FetchPrice>,
    account: Option<FetchAccount>,
}

#[derive(Debug, Deserialize)]
struct FetchPrice {
    amount: Option<f64>,
    currency: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FetchAccount {
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FetchItem {
    name: Option<String>,
    #[serde(rename = "typeLine")]
    type_line: Option<String>,
    ilvl: Option<u32>,
    #[serde(rename = "implicitMods")]
    implicit_mods: Option<Vec<FetchMod>>,
    #[serde(rename = "explicitMods")]
    explicit_mods: Option<Vec<FetchMod>>,
    #[serde(rename = "enchantMods")]
    enchant_mods: Option<Vec<FetchMod>>,
    #[serde(rename = "runeMods")]
    rune_mods: Option<Vec<FetchMod>>,
    #[serde(rename = "fracturedMods")]
    fractured_mods: Option<Vec<FetchMod>>,
    #[serde(rename = "craftedMods")]
    crafted_mods: Option<Vec<FetchMod>>,
    #[serde(rename = "desecratedMods")]
    desecrated_mods: Option<Vec<FetchMod>>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum FetchMod {
    Text(String),
    Detailed(FetchModInfo),
}

#[derive(Debug, Deserialize)]
struct FetchModInfo {
    description: Option<String>,
    domain: Option<String>,
    flags: Option<FetchModFlags>,
    mods: Option<Vec<FetchModMeta>>,
}

#[derive(Debug, Deserialize)]
struct FetchModMeta {
    tier: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct FetchModFlags {
    fractured: Option<bool>,
    crafted: Option<bool>,
    desecrated: Option<bool>,
}

impl FetchMod {
    fn text(&self) -> Option<String> {
        let raw = match self {
            FetchMod::Text(text) => text.as_str(),
            FetchMod::Detailed(info) => info.description.as_deref().unwrap_or(""),
        };
        let cleaned = clean_mod_text(raw);
        if cleaned.is_empty() {
            None
        } else {
            Some(cleaned)
        }
    }

    fn kind(&self, fallback: &str) -> String {
        match self {
            FetchMod::Text(_) => fallback.to_string(),
            FetchMod::Detailed(info) => {
                if info.flags.as_ref().and_then(|f| f.fractured).unwrap_or(false) {
                    "fractured".into()
                } else if info.flags.as_ref().and_then(|f| f.crafted).unwrap_or(false) {
                    "crafted".into()
                } else if info.flags.as_ref().and_then(|f| f.desecrated).unwrap_or(false) {
                    "desecrated".into()
                } else {
                    info.domain.clone().unwrap_or_else(|| fallback.to_string())
                }
            }
        }
    }

    fn tier_label(&self) -> Option<String> {
        match self {
            FetchMod::Text(_) => None,
            FetchMod::Detailed(info) => info.mods.as_ref().and_then(|mods| {
                let labels: Vec<String> = mods
                    .iter()
                    .filter_map(|meta| meta.tier.as_deref().and_then(display_trade_tier))
                    .collect();
                if labels.is_empty() {
                    None
                } else {
                    Some(labels.join(" + "))
                }
            }),
        }
    }
}

fn display_trade_tier(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|ch| ch.is_ascii_digit()).collect();
    let tier: u8 = digits.parse().ok()?;
    Some(crate::parser::display_tier(tier))
}

fn compare_listing(
    item: &ItemView,
    selected: &[SearchSelection],
    stats: &[ListingStat],
) -> (String, String, Vec<CompareRow>) {
    let mut used = vec![false; stats.len()];
    let mut rows = Vec::new();
    let mut judged = Vec::new();

    let compare_mods: Vec<&ModView> = if selected.is_empty() {
        item.mods.iter().collect()
    } else {
        selected
            .iter()
            .filter_map(|selection| item.mods.iter().find(|parsed| parsed.index == selection.index))
            .collect()
    };

    for parsed in &compare_mods {
        let matched = stats.iter().enumerate().find(|(index, stat)| {
            !used[*index] && stat.template == parsed.template
        });
        if let Some((index, stat)) = matched {
            used[index] = true;
            let result = compare_rolls(&parsed.values, &stat.values);
            judged.push(result.clone());
            rows.push(CompareRow {
                label: parsed.text.clone(),
                yours: Some(parsed.text.clone()),
                theirs: Some(stat.text.clone()),
                yours_tier: parsed.tier.clone(),
                theirs_tier: stat.tier.clone(),
                result,
            });
        } else {
            judged.push("unknown".into());
            rows.push(CompareRow {
                label: parsed.text.clone(),
                yours: Some(parsed.text.clone()),
                theirs: None,
                yours_tier: parsed.tier.clone(),
                theirs_tier: None,
                result: "unknown".into(),
            });
        }
    }

    for (index, stat) in stats.iter().enumerate() {
        if used[index] {
            continue;
        }
        let yours = item.mods.iter().find(|parsed| parsed.template == stat.template);
        if let Some(parsed) = yours {
            rows.push(CompareRow {
                label: parsed.text.clone(),
                yours: Some(parsed.text.clone()),
                theirs: Some(stat.text.clone()),
                yours_tier: parsed.tier.clone(),
                theirs_tier: stat.tier.clone(),
                result: compare_rolls(&parsed.values, &stat.values),
            });
        } else {
            rows.push(CompareRow {
                label: stat.text.clone(),
                yours: None,
                theirs: Some(stat.text.clone()),
                yours_tier: None,
                theirs_tier: stat.tier.clone(),
                result: "unmatched".into(),
            });
        }
    }

    for parsed in &item.mods {
        if compare_mods.iter().any(|selected_mod| selected_mod.index == parsed.index) {
            continue;
        }
        if rows.iter().any(|row| row.yours.as_deref() == Some(parsed.text.as_str())) {
            continue;
        }
        rows.push(CompareRow {
            label: parsed.text.clone(),
            yours: Some(parsed.text.clone()),
            theirs: None,
            yours_tier: parsed.tier.clone(),
            theirs_tier: None,
            result: "unmatched".into(),
        });
    }

    let (verdict, kind) = listing_verdict(&judged);
    (verdict, kind, rows)
}

fn compare_rolls(yours: &[f64], theirs: &[f64]) -> String {
    if yours.is_empty() || theirs.is_empty() || yours.len() != theirs.len() {
        return "unknown".into();
    }
    let mut better = false;
    let mut worse = false;
    for (your_roll, their_roll) in yours.iter().zip(theirs.iter()) {
        if your_roll > their_roll {
            better = true;
        } else if your_roll < their_roll {
            worse = true;
        }
    }
    match (better, worse) {
        (false, false) => "equal".into(),
        (true, false) => "better".into(),
        (false, true) => "worse".into(),
        (true, true) => "mixed".into(),
    }
}

fn listing_verdict(results: &[String]) -> (String, String) {
    if results.is_empty() {
        return (
            "Cannot judge this listing: no matched stats with rolls.".into(),
            "unknown".into(),
        );
    }
    if results.iter().any(|result| result == "unknown") {
        return (
            "Cannot judge this listing: a matched stat has no usable roll.".into(),
            "unknown".into(),
        );
    }
    let better = results.iter().any(|result| result == "better" || result == "mixed");
    let worse = results.iter().any(|result| result == "worse" || result == "mixed");
    match (better, worse) {
        (false, false) => ("Equal on matched stats.".into(), "equal".into()),
        (true, false) => (
            "Your item is better on matched stats.".into(),
            "better".into(),
        ),
        (false, true) => (
            "This listing is better on matched stats.".into(),
            "worse".into(),
        ),
        (true, true) => (
            "Mixed: some matched stats are better, some worse.".into(),
            "mixed".into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_item;

    #[test]
    fn unique_query_uses_name_and_type() {
        let item = parse_item(
            "Item Class: Helmets\nRarity: Unique\nAbyssus\nGoliath Greathelm\n--------\nItem Level: 79\n",
            &[],
        )
        .unwrap();
        let view = ItemView {
            item_class: item.item_class,
            rarity: "Unique".into(),
            name: item.name,
            base_type: item.base_type,
            item_level: item.item_level,
            quality: None,
            sockets: None,
            corrupted: false,
            unidentified: false,
            mods: vec![],
        };
        let query = build_query(&SearchRequest {
            league: DEFAULT_LEAGUE.into(),
            item: view,
            selected: vec![],
            instant_buyout: true,
        });
        assert_eq!(query["query"]["name"], "Abyssus");
        assert_eq!(query["query"]["type"], "Goliath Greathelm");
        assert_eq!(query["query"]["status"]["option"], "securable");
        assert_eq!(query["sort"]["price"], "asc");
    }

    #[test]
    fn rare_query_includes_selected_stat_min() {
        let view = ItemView {
            item_class: "Rings".into(),
            rarity: "Rare".into(),
            name: "Doom Loop".into(),
            base_type: "Gold Ring".into(),
            item_level: Some(45),
            quality: None,
            sockets: None,
            corrupted: false,
            unidentified: false,
            mods: vec![ModView {
                index: 0,
                text: "+15 to maximum Life".into(),
                kind: "explicit".into(),
                stat_id: Some("explicit.stat_3299347043".into()),
                min: Some(14.0),
                selected: true,
                values: vec![15.0],
                template: "# to maximum life".into(),
                tier: None,
            }],
        };
        let query = build_query(&SearchRequest {
            league: DEFAULT_LEAGUE.into(),
            item: view,
            selected: vec![SearchSelection {
                index: 0,
                min: Some(14.0),
            }],
            instant_buyout: true,
        });
        assert_eq!(query["query"]["type"], "Gold Ring");
        assert_eq!(
            query["query"]["filters"]["type_filters"]["filters"]["rarity"]["option"],
            "rare"
        );
        assert_eq!(
            query["query"]["stats"][0]["filters"][0]["id"],
            "explicit.stat_3299347043"
        );
        assert_eq!(query["query"]["stats"][0]["filters"][0]["value"]["min"], 14.0);
    }

    #[test]
    fn single_listing_note_does_not_invent_a_price() {
        let note = match_note(1, 4, true);
        assert!(note.contains("Only 1 listing matched"));
        assert!(note.contains("not a typical value"));
        assert!(note.contains("filters were tight"));
        assert!(!note.to_ascii_lowercase().contains("worth"));
    }

    #[test]
    fn fetch_item_reads_object_mods() {
        let raw = r#"{
            "result": [{
                "listing": {
                    "price": { "type": "~b/o", "amount": 1, "currency": "regal" },
                    "account": { "name": "Seller#1" }
                },
                "item": {
                    "name": "Sol Loop",
                    "typeLine": "Gold Ring",
                    "ilvl": 74,
                    "implicitMods": [{"description": "8% increased [ItemRarity|Rarity of Items] found", "domain": "implicit"}],
                    "explicitMods": [
                        {"description": "+74 to [Accuracy|Accuracy] Rating", "domain": "explicit", "mods": [{"tier": "P6"}]},
                        {"description": "+13 to [Evasion] Rating", "domain": "explicit", "mods": [{"tier": "P9"}]}
                    ]
                }
            }]
        }"#;
        let payload: FetchResponse = serde_json::from_str(raw).unwrap();
        let item = payload.result[0].as_ref().unwrap().item.as_ref().unwrap();
        let stats = listing_stats(item);
        assert_eq!(stats[0].text, "8% increased Rarity of Items found");
        assert_eq!(stats[1].text, "+74 to Accuracy Rating");
        assert_eq!(stats[2].text, "+13 to Evasion Rating");
        assert_eq!(stats[1].tier.as_deref(), Some("T6"));
        assert_eq!(stats[2].tier.as_deref(), Some("T9"));
        assert_eq!(stats[1].values, vec![74.0]);
    }

    #[test]
    fn listing_compare_marks_better_worse_and_unknown() {
        let item = ItemView {
            item_class: "Boots".into(),
            rarity: "Rare".into(),
            name: "Spirit Pace".into(),
            base_type: "Charmed Shoes".into(),
            item_level: Some(70),
            quality: None,
            sockets: None,
            corrupted: false,
            unidentified: false,
            mods: vec![
                ModView {
                    index: 0,
                    text: "20% increased Movement Speed".into(),
                    kind: "explicit".into(),
                    stat_id: Some("explicit.ms".into()),
                    min: Some(18.0),
                    selected: true,
                    values: vec![20.0],
                    template: "#% increased movement speed".into(),
                    tier: Some("T2".into()),
                },
                ModView {
                    index: 1,
                    text: "+30 to maximum Life".into(),
                    kind: "explicit".into(),
                    stat_id: Some("explicit.life".into()),
                    min: Some(27.0),
                    selected: true,
                    values: vec![30.0],
                    template: "# to maximum life".into(),
                    tier: Some("T3".into()),
                },
            ],
        };
        let selected = vec![
            SearchSelection { index: 0, min: Some(18.0) },
            SearchSelection { index: 1, min: Some(27.0) },
        ];
        let cheaper = vec![
            ListingStat {
                kind: "explicit".into(),
                text: "18% increased Movement Speed".into(),
                values: vec![18.0],
                template: "#% increased movement speed".into(),
                tier: Some("T3".into()),
            },
            ListingStat {
                kind: "explicit".into(),
                text: "+28 to maximum Life".into(),
                values: vec![28.0],
                template: "# to maximum life".into(),
                tier: Some("T4".into()),
            },
        ];
        let (verdict, kind, rows) = compare_listing(&item, &selected, &cheaper);
        assert_eq!(kind, "better");
        assert!(verdict.contains("Your item is better"));
        assert_eq!(rows[0].result, "better");
        assert_eq!(rows[1].result, "better");

        let missing = vec![ListingStat {
            kind: "explicit".into(),
            text: "18% increased Movement Speed".into(),
            values: vec![18.0],
            template: "#% increased movement speed".into(),
            tier: None,
        }];
        let (_, unknown_kind, _) = compare_listing(&item, &selected, &missing);
        assert_eq!(unknown_kind, "unknown");
    }

    #[test]
    fn fetch_item_still_reads_legacy_string_mods() {
        let raw = r#"{
            "name": "Sol Loop",
            "typeLine": "Gold Ring",
            "explicitMods": ["+74 to Accuracy Rating"]
        }"#;
        let item: FetchItem = serde_json::from_str(raw).unwrap();
        let stats = listing_stats(&item);
        assert_eq!(stats[0].text, "+74 to Accuracy Rating");
        assert_eq!(stats[0].kind, "explicit");
    }

    #[tokio::test]
    #[ignore]
    async fn live_anonymous_search_returns_listings() {
        let client = TradeClient::new().unwrap();
        client.load_catalogs().await.unwrap();
        let item = crate::parser::parse_item(
            "Item Class: Rings\nRarity: Rare\nDoom Loop\nGold Ring\n--------\nItem Level: 45\n--------\n+15 to maximum Life\n",
            &client.bases(),
        )
        .unwrap();
        let view = client.item_view(&item);
        let selected = view
            .mods
            .iter()
            .filter(|m| m.selected)
            .map(|m| SearchSelection {
                index: m.index,
                min: m.min,
            })
            .collect();
        let result = client
            .search(SearchRequest {
                league: DEFAULT_LEAGUE.into(),
                item: view,
                selected,
                instant_buyout: true,
            })
            .await
            .unwrap();
        assert!(!result.listings.is_empty());
        assert!(result.listings.len() <= 10);
        assert!(result.trade_url.contains("/trade/search/poe2/"));
        assert!(result.listings[0].seller.len() > 0);
    }
}
