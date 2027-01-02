use crate::parser::{
    default_min, default_selected, item_total, total_key_from_label, total_sort_key, ItemTotal,
    ParsedItem, Rarity,
};
use crate::rate_limit::{headers_to_map, RateLimitWait, RateLimiter, SearchBudget};
use crate::stats::{base_types, ItemCatalog, StatCatalog, StatIndex};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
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
const FETCH_BATCH: usize = 10;
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModView {
    pub index: usize,
    pub text: String,
    pub kind: String,
    pub stat_id: Option<String>,
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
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
    #[serde(default)]
    pub totals: Vec<ItemTotal>,
    pub mods: Vec<ModView>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SearchSelection {
    pub index: usize,
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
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
    #[serde(default)]
    pub group: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ListingView {
    pub amount: Option<f64>,
    pub currency: Option<String>,
    pub currency_label: String,
    pub seller: String,
    pub item_name: String,
    pub listing_url: String,
    pub item_level: Option<u32>,
    pub listed_at: Option<String>,
    pub age: String,
    pub stats: Vec<ListingStat>,
    pub totals: Vec<ItemTotal>,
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
    pub available_ids: usize,
    pub can_load_more: bool,
    pub inexact: bool,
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

#[derive(Clone)]
struct CachedSearch {
    stored_at: Instant,
    result: SearchResult,
    search_id: String,
    ids: Vec<String>,
    request: SearchRequest,
}

#[derive(Clone)]
struct SearchSession {
    cache_key: String,
    search_id: String,
    ids: Vec<String>,
    request: SearchRequest,
}

pub struct TradeClient {
    http: reqwest::Client,
    search_limit: Mutex<RateLimiter>,
    fetch_limit: Mutex<RateLimiter>,
    cache: Mutex<HashMap<String, CachedSearch>>,
    session: Mutex<Option<SearchSession>>,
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
            search_limit: Mutex::new(RateLimiter::named("Search")),
            fetch_limit: Mutex::new(RateLimiter::named("Fetch")),
            cache: Mutex::new(HashMap::new()),
            session: Mutex::new(None),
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
                    max: None,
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
            totals: item.totals.clone(),
            mods,
        }
    }

    pub fn search_wait(&self) -> Option<RateLimitWait> {
        self.search_limit.lock().unwrap().wait_needed()
    }

    pub fn search_budget(&self) -> SearchBudget {
        let search = self.search_limit.lock().unwrap().snapshot();
        let fetch = self.fetch_limit.lock().unwrap().snapshot();
        let summary = compact_budget_summary(&search, &fetch);
        SearchBudget {
            known: search.known || fetch.known,
            windows: search.windows,
            close_to_timeout: search.close_to_timeout || fetch.close_to_timeout,
            wait_seconds: match (search.wait_seconds, fetch.wait_seconds) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            },
            summary,
        }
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
                message: error
                    .message
                    .unwrap_or_else(|| "Search returned an error.".into()),
            });
        }

        let search_id = payload.id.unwrap_or_default();
        let ids: Vec<String> = payload.result.unwrap_or_default();
        let first_ids: Vec<String> = ids.iter().take(FETCH_BATCH).cloned().collect();
        let listings = if first_ids.is_empty() {
            Vec::new()
        } else {
            self.fetch_listings(&first_ids, &search_id, &request, &query)
                .await?
        };

        let trade_url = format!("{TRADE_HOST}/trade/search/poe2/{encoded_league}/{search_id}");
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
            available_ids: ids.len(),
            can_load_more: ids.len() > first_ids.len(),
            inexact: payload.inexact.unwrap_or(false),
        };
        *self.session.lock().unwrap() = Some(SearchSession {
            cache_key: cache_key.clone(),
            search_id: search_id.clone(),
            ids: ids.clone(),
            request: request.clone(),
        });
        self.cache_put(cache_key, result.clone(), search_id, ids, request);
        Ok(result)
    }

    pub async fn load_more(&self) -> Result<SearchResult, TradeError> {
        let session = self
            .session
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| TradeError::Message {
                message: "Search first, then load the next listings.".into(),
            })?;
        let mut result = self
            .cache_get(&session.cache_key)
            .ok_or_else(|| TradeError::Message {
                message: "That search expired. Press Search again, then load more listings.".into(),
            })?;
        if result.listings.len() >= session.ids.len() {
            result.can_load_more = false;
            result.cached = false;
            return Ok(result);
        }
        let next_ids: Vec<String> = session
            .ids
            .iter()
            .skip(result.listings.len())
            .take(FETCH_BATCH)
            .cloned()
            .collect();
        let more = self
            .fetch_listings(
                &next_ids,
                &session.search_id,
                &session.request,
                &build_query(&session.request),
            )
            .await?;
        result.listings.extend(more);
        result.cached = false;
        result.available_ids = session.ids.len();
        result.can_load_more = result.listings.len() < session.ids.len();
        self.cache_put(
            session.cache_key,
            result.clone(),
            session.search_id,
            session.ids,
            session.request,
        );
        Ok(result)
    }

    async fn fetch_listings(
        &self,
        ids: &[String],
        search_id: &str,
        request: &SearchRequest,
        query: &Value,
    ) -> Result<Vec<ListingView>, TradeError> {
        if ids.len() > FETCH_BATCH {
            return Err(TradeError::Message {
                message: "Trade fetch can load at most 10 listings at a time.".into(),
            });
        }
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
                let seller = entry
                    .listing
                    .as_ref()
                    .and_then(|l| l.account.as_ref())
                    .and_then(|a| a.name.clone())
                    .unwrap_or_else(|| "Unknown seller".into());
                let listed_at = entry
                    .listing
                    .as_ref()
                    .and_then(|listing| listing.indexed.clone())
                    .filter(|value| !value.trim().is_empty());
                ListingView {
                    amount: price.and_then(|p| p.amount),
                    currency_label: currency_label(currency.as_deref()),
                    currency,
                    seller: seller.clone(),
                    listed_at: listed_at.clone(),
                    age: listing_age_label(listed_at.as_deref(), unix_now()),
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
                    listing_url: listing_page_url(&request.league, search_id, query, &seller),
                    item_level: entry.item.as_ref().and_then(|item| item.ilvl),
                    stats: entry.item.as_ref().map(listing_stats).unwrap_or_default(),
                    totals: entry.item.as_ref().map(listing_totals).unwrap_or_default(),
                    verdict: String::new(),
                    verdict_kind: String::new(),
                    rows: Vec::new(),
                }
            })
            .map(|mut listing| {
                let (verdict, verdict_kind, rows) =
                    compare_listing(&request.item, &listing.stats, &listing.totals);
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
        let cached = {
            let mut cache = self.cache.lock().unwrap();
            cache.retain(|_, value| value.stored_at.elapsed() < CACHE_TTL);
            cache.get(key).cloned()
        }?;
        *self.session.lock().unwrap() = Some(SearchSession {
            cache_key: key.to_string(),
            search_id: cached.search_id.clone(),
            ids: cached.ids.clone(),
            request: cached.request.clone(),
        });
        let mut result = cached.result;
        result.cached = true;
        result.available_ids = cached.ids.len();
        result.can_load_more = result.listings.len() < cached.ids.len();
        Some(result)
    }

    fn cache_put(
        &self,
        key: String,
        result: SearchResult,
        search_id: String,
        ids: Vec<String>,
        request: SearchRequest,
    ) {
        self.cache.lock().unwrap().insert(
            key,
            CachedSearch {
                stored_at: Instant::now(),
                result,
                search_id,
                ids,
                request,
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
        if let Some(parsed_mod) = request
            .item
            .mods
            .iter()
            .find(|m| m.index == selection.index)
        {
            if let Some(stat_id) = &parsed_mod.stat_id {
                let mut filter = json!({ "id": stat_id, "disabled": false });
                let min = selection.min.or(parsed_mod.min);
                let max = selection.max.or(parsed_mod.max);
                if min.is_some() || max.is_some() {
                    let mut value = serde_json::Map::new();
                    if let Some(min) = min {
                        value.insert("min".into(), json!(min));
                    }
                    if let Some(max) = max {
                        value.insert("max".into(), json!(max));
                    }
                    filter["value"] = Value::Object(value);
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

pub fn match_note(total: u64, _filter_count: usize, filters_tight: bool) -> String {
    if total == 0 {
        return "No listings matched.".into();
    }
    if total == 1 {
        if filters_tight {
            return "1 listing. Tight filters; one ask is not a typical price.".into();
        }
        return "1 listing. One ask is not a typical price.".into();
    }
    format!("{total} listings.")
}

fn compact_budget_summary(search: &SearchBudget, fetch: &SearchBudget) -> String {
    format!(
        "{} · {}",
        compact_budget_part("S", search),
        compact_budget_part("F", fetch)
    )
}

fn compact_budget_part(prefix: &str, budget: &SearchBudget) -> String {
    if !budget.known {
        return format!("{prefix} —");
    }
    let windows = budget
        .windows
        .iter()
        .map(|window| format!("{}/{}", window.remaining, window.limit))
        .collect::<Vec<_>>()
        .join("·");
    let mut label = if windows.is_empty() {
        format!("{prefix} —")
    } else {
        format!("{prefix} {windows}")
    };
    if let Some(wait) = budget.wait_seconds {
        label.push_str(&format!(" {wait}s"));
    } else if budget.close_to_timeout {
        label.push_str(" close");
    }
    label
}

fn listing_page_url(league: &str, search_id: &str, query: &Value, seller: &str) -> String {
    if seller.is_empty() || seller == "Unknown seller" {
        return trade_search_url(league, search_id);
    }
    match seller_search_state(query, seller) {
        Some(state) => trade_search_url(league, &state),
        None => trade_search_url(league, search_id),
    }
}

fn trade_search_url(league: &str, state: &str) -> String {
    if state.is_empty() {
        return String::new();
    }
    format!(
        "{TRADE_HOST}/trade/search/poe2/{}/{}",
        urlencoding::encode(league),
        urlencoding::encode(state)
    )
}

fn seller_search_state(query: &Value, seller: &str) -> Option<String> {
    let mut inner = query.get("query")?.clone();
    let filters = inner
        .as_object_mut()?
        .entry("filters")
        .or_insert_with(|| json!({}));
    let trade_filters = filters
        .as_object_mut()?
        .entry("trade_filters")
        .or_insert_with(|| json!({ "filters": {} }));
    trade_filters
        .as_object_mut()?
        .entry("filters")
        .or_insert_with(|| json!({}))
        .as_object_mut()?
        .insert("account".into(), json!({ "input": seller }));
    encode_trade_query(&inner)
}

fn encode_trade_query(query: &Value) -> Option<String> {
    let json = serde_json::to_vec(query).ok()?;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&json).ok()?;
    let compressed = encoder.finish().ok()?;
    Some(URL_SAFE_NO_PAD.encode(compressed))
}

fn listing_totals(item: &FetchItem) -> Vec<ItemTotal> {
    let mut totals = Vec::new();
    if let Some(properties) = item.properties.as_deref() {
        for property in properties {
            let Some(name) = property.name.as_deref() else {
                continue;
            };
            let label = clean_mod_text(name);
            let Some(key) = total_key_from_label(&label) else {
                continue;
            };
            let Some(display) = property
                .values
                .as_ref()
                .and_then(|values| values.first())
                .and_then(|pair| pair.first())
                .and_then(json_display)
            else {
                continue;
            };
            if let Some(total) = item_total(key, display) {
                upsert_total(&mut totals, total);
            }
        }
    }
    if let Some(extended) = item.extended.as_ref() {
        override_extended_total(&mut totals, "armour", extended.ar);
        override_extended_total(&mut totals, "evasion", extended.ev);
        override_extended_total(&mut totals, "energy_shield", extended.es);
        override_extended_total(&mut totals, "ward", extended.ward);
    }
    totals.sort_by_key(|total| total_sort_key(&total.key));
    totals
}

fn json_display(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn upsert_total(totals: &mut Vec<ItemTotal>, total: ItemTotal) {
    if let Some(existing) = totals.iter_mut().find(|entry| entry.key == total.key) {
        *existing = total;
    } else {
        totals.push(total);
    }
}

fn override_extended_total(totals: &mut Vec<ItemTotal>, key: &str, value: Option<f64>) {
    let Some(value) = value else {
        return;
    };
    if let Some(total) = item_total(key, format_total_number(value)) {
        upsert_total(totals, total);
    }
}

fn format_total_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        value.to_string()
    }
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
    inexact: Option<bool>,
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
    indexed: Option<String>,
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
    properties: Option<Vec<FetchProperty>>,
    extended: Option<FetchExtended>,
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
struct FetchProperty {
    name: Option<String>,
    values: Option<Vec<Vec<Value>>>,
}

#[derive(Debug, Default, Deserialize)]
struct FetchExtended {
    ar: Option<f64>,
    ev: Option<f64>,
    es: Option<f64>,
    ward: Option<f64>,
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
                if info
                    .flags
                    .as_ref()
                    .and_then(|f| f.fractured)
                    .unwrap_or(false)
                {
                    "fractured".into()
                } else if info.flags.as_ref().and_then(|f| f.crafted).unwrap_or(false) {
                    "crafted".into()
                } else if info
                    .flags
                    .as_ref()
                    .and_then(|f| f.desecrated)
                    .unwrap_or(false)
                {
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
    stats: &[ListingStat],
    listing_totals: &[ItemTotal],
) -> (String, String, Vec<CompareRow>) {
    let mut used = vec![false; stats.len()];
    let mut rows = compare_totals(&item.totals, listing_totals);
    let mut judged = Vec::new();

    for parsed in &item.mods {
        let matched = stats
            .iter()
            .enumerate()
            .find(|(index, stat)| !used[*index] && stat.template == parsed.template);
        if let Some((index, stat)) = matched {
            used[index] = true;
            let result = compare_rolls(&parsed.text, &parsed.values, &stat.values);
            if result != "unknown" {
                judged.push(result.clone());
            }
            rows.push(CompareRow {
                label: parsed.text.clone(),
                yours: Some(parsed.text.clone()),
                theirs: Some(stat.text.clone()),
                yours_tier: parsed.tier.clone(),
                theirs_tier: stat.tier.clone(),
                result,
                group: "mod".into(),
            });
        } else {
            rows.push(CompareRow {
                label: parsed.text.clone(),
                yours: Some(parsed.text.clone()),
                theirs: None,
                yours_tier: parsed.tier.clone(),
                theirs_tier: None,
                result: "unmatched".into(),
                group: "mod".into(),
            });
        }
    }

    for (index, stat) in stats.iter().enumerate() {
        if used[index] {
            continue;
        }
        rows.push(CompareRow {
            label: stat.text.clone(),
            yours: None,
            theirs: Some(stat.text.clone()),
            yours_tier: None,
            theirs_tier: stat.tier.clone(),
            result: "unmatched".into(),
            group: "mod".into(),
        });
    }

    rows.sort_by_key(|row| {
        if row.group == "total" {
            (0, total_sort_key_from_label(&row.label), 0)
        } else {
            (1, 0, compare_row_group(row))
        }
    });
    let (verdict, kind) = listing_verdict(&judged);
    (verdict, kind, rows)
}

fn compare_totals(yours: &[ItemTotal], theirs: &[ItemTotal]) -> Vec<CompareRow> {
    let mut keys: Vec<String> = yours
        .iter()
        .chain(theirs.iter())
        .map(|total| total.key.clone())
        .collect();
    keys.sort_by_key(|key| total_sort_key(key));
    keys.dedup();
    keys.into_iter()
        .filter_map(|key| {
            let yours_total = yours.iter().find(|total| total.key == key);
            let theirs_total = theirs.iter().find(|total| total.key == key);
            if yours_total.is_none() && theirs_total.is_none() {
                return None;
            }
            let label = yours_total
                .or(theirs_total)
                .map(|total| total.label.clone())
                .unwrap_or_else(|| key.clone());
            let result = match (yours_total, theirs_total) {
                (Some(your_total), Some(their_total)) => {
                    compare_rolls(&label, &your_total.values, &their_total.values)
                }
                _ => "unmatched".into(),
            };
            Some(CompareRow {
                label,
                yours: yours_total.map(|total| total.display.clone()),
                theirs: theirs_total.map(|total| total.display.clone()),
                yours_tier: None,
                theirs_tier: None,
                result,
                group: "total".into(),
            })
        })
        .collect()
}

fn total_sort_key_from_label(label: &str) -> u8 {
    total_key_from_label(label)
        .map(total_sort_key)
        .unwrap_or(16)
}

fn compare_row_group(row: &CompareRow) -> u8 {
    match (row.yours.is_some(), row.theirs.is_some()) {
        (true, true) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (false, false) => 3,
    }
}

fn compare_rolls(text: &str, yours: &[f64], theirs: &[f64]) -> String {
    if yours.is_empty() || theirs.is_empty() || yours.len() != theirs.len() {
        return "unknown".into();
    }
    let invert = lower_roll_is_better(text);
    let bands: Vec<&str> = yours
        .iter()
        .zip(theirs.iter())
        .map(|(your_roll, their_roll)| roll_band(*your_roll, *their_roll, invert))
        .collect();
    combine_bands(&bands)
}

fn roll_band(yours: f64, theirs: f64, lower_is_better: bool) -> &'static str {
    if yours == theirs {
        return "close";
    }
    let larger = yours.abs().max(theirs.abs());
    if larger == 0.0 {
        return "close";
    }
    let gap = (yours - theirs).abs() / larger;
    let yours_better = if lower_is_better {
        yours < theirs
    } else {
        yours > theirs
    };
    if gap <= 0.02 {
        "close"
    } else if gap < 0.50 {
        if yours_better {
            "stronger"
        } else {
            "weaker"
        }
    } else if yours_better {
        "much_stronger"
    } else {
        "much_weaker"
    }
}

fn combine_bands(bands: &[&str]) -> String {
    if bands.is_empty() {
        return "unknown".into();
    }
    let better = bands
        .iter()
        .any(|band| *band == "stronger" || *band == "much_stronger");
    let worse = bands
        .iter()
        .any(|band| *band == "weaker" || *band == "much_weaker");
    if better && worse {
        return "mixed".into();
    }
    if bands.iter().all(|band| *band == "close") {
        return "close".into();
    }
    if better {
        if bands.iter().any(|band| *band == "much_stronger") {
            "much_stronger".into()
        } else {
            "stronger".into()
        }
    } else if bands.iter().any(|band| *band == "much_weaker") {
        "much_weaker".into()
    } else {
        "weaker".into()
    }
}

fn listing_age_label(indexed: Option<&str>, now_unix: i64) -> String {
    let Some(raw) = indexed.map(str::trim).filter(|value| !value.is_empty()) else {
        return "No timestamp".into();
    };
    let Some(then) = parse_rfc3339_utc(raw) else {
        return "Unreadable timestamp".into();
    };
    format_age(now_unix.saturating_sub(then).max(0) as u64)
}

fn format_age(seconds: u64) -> String {
    if seconds < 60 {
        "<1m".into()
    } else if seconds < 3600 {
        format!("{}m", seconds / 60)
    } else if seconds < 86400 {
        format!("{}h", seconds / 3600)
    } else {
        format!("{}d", seconds / 86400)
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn parse_rfc3339_utc(raw: &str) -> Option<i64> {
    let raw = raw.trim();
    let (datetime, offset_seconds) = if let Some(body) = raw.strip_suffix('Z') {
        (body, 0)
    } else if let Some(index) = raw.rfind(['+', '-']).filter(|index| *index >= 19) {
        let (body, offset) = raw.split_at(index);
        (body, parse_offset(offset)?)
    } else {
        return None;
    };
    let (date, time) = datetime.split_once('T')?;
    let mut date_parts = date.split('-');
    let year: i32 = date_parts.next()?.parse().ok()?;
    let month: u32 = date_parts.next()?.parse().ok()?;
    let day: u32 = date_parts.next()?.parse().ok()?;
    if date_parts.next().is_some() {
        return None;
    }
    let time = time.split('.').next()?;
    let mut time_parts = time.split(':');
    let hour: u32 = time_parts.next()?.parse().ok()?;
    let minute: u32 = time_parts.next()?.parse().ok()?;
    let second: u32 = time_parts.next()?.parse().ok()?;
    if time_parts.next().is_some() || month == 0 || month > 12 || day == 0 || day > 31 {
        return None;
    }
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let days = days_from_civil(year, month, day)?;
    Some(
        days * 86400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second)
            - offset_seconds,
    )
}

fn parse_offset(raw: &str) -> Option<i64> {
    let sign = if raw.starts_with('+') {
        1
    } else if raw.starts_with('-') {
        -1
    } else {
        return None;
    };
    let mut parts = raw[1..].split(':');
    let hours: i64 = parts.next()?.parse().ok()?;
    let minutes: i64 = parts.next().unwrap_or("0").parse().ok()?;
    Some(sign * (hours * 3600 + minutes * 60))
}

fn days_from_civil(year: i32, month: u32, day: u32) -> Option<i64> {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = (year - era * 400) as u32;
    let month_index = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * month_index + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(i64::from(era) * 146097 + i64::from(doe) - 719468)
}

fn lower_roll_is_better(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    if text.contains("reload time") {
        return true;
    }
    let increased = text.contains("increased") || text.contains(" more ");
    let reduced = text.contains("reduced") || text.contains(" less ");
    let drawback_cost = text.contains("attribute requirement")
        || text.contains("mana cost")
        || text.contains("skill cost");
    let damage_taken = text.contains("damage taken");
    if drawback_cost || damage_taken {
        return increased;
    }
    reduced
}

fn listing_verdict(results: &[String]) -> (String, String) {
    if results.is_empty() {
        return (
            "Cannot judge this listing: no matched stats with rolls.".into(),
            "unknown".into(),
        );
    }
    let better = results
        .iter()
        .any(|result| result == "stronger" || result == "much_stronger" || result == "mixed");
    let worse = results
        .iter()
        .any(|result| result == "weaker" || result == "much_weaker" || result == "mixed");
    match (better, worse) {
        (true, true) => ("Mixed".into(), "mixed".into()),
        (false, false) => ("Close".into(), "close".into()),
        (true, false) => {
            if results.iter().any(|result| result == "much_stronger") {
                ("Much stronger".into(), "much_stronger".into())
            } else {
                ("Stronger".into(), "stronger".into())
            }
        }
        (false, true) => {
            if results.iter().any(|result| result == "much_weaker") {
                ("Much weaker".into(), "much_weaker".into())
            } else {
                ("Weaker".into(), "weaker".into())
            }
        }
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
            totals: vec![],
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
            totals: vec![],
            mods: vec![ModView {
                index: 0,
                text: "+15 to maximum Life".into(),
                kind: "explicit".into(),
                stat_id: Some("explicit.stat_3299347043".into()),
                min: Some(14.0),
                max: None,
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
                max: None,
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
        assert_eq!(
            query["query"]["stats"][0]["filters"][0]["value"]["min"],
            14.0
        );
        assert!(query["query"]["stats"][0]["filters"][0]["value"]["max"].is_null());
    }

    #[test]
    fn rare_query_includes_optional_stat_max() {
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
            totals: vec![],
            mods: vec![ModView {
                index: 0,
                text: "+15 to maximum Life".into(),
                kind: "explicit".into(),
                stat_id: Some("explicit.stat_3299347043".into()),
                min: Some(14.0),
                max: Some(20.0),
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
                max: Some(20.0),
            }],
            instant_buyout: true,
        });
        assert_eq!(
            query["query"]["stats"][0]["filters"][0]["value"]["min"],
            14.0
        );
        assert_eq!(
            query["query"]["stats"][0]["filters"][0]["value"]["max"],
            20.0
        );
    }

    #[test]
    fn listing_page_url_opens_the_same_trade_search() {
        let url = trade_search_url("Conquerors of Wraeclast", "abc123");
        assert_eq!(
            url,
            "https://pathofexile2.com/trade/search/poe2/Conquerors%20of%20Wraeclast/abc123"
        );
        assert!(!url.contains("/item/"));
        assert!(trade_search_url("Conquerors of Wraeclast", "").is_empty());
    }

    fn decode_trade_query(state: &str) -> Value {
        let compressed = URL_SAFE_NO_PAD.decode(state).unwrap();
        let mut decoder = flate2::read::GzDecoder::new(compressed.as_slice());
        let mut json = Vec::new();
        std::io::Read::read_to_end(&mut decoder, &mut json).unwrap();
        serde_json::from_slice(&json).unwrap()
    }

    #[test]
    fn listing_open_url_filters_to_the_seller_account() {
        let query = json!({
            "query": {
                "status": { "option": "securable" },
                "type": "Gold Ring",
                "filters": {
                    "type_filters": { "filters": { "rarity": { "option": "rare" } } }
                },
                "stats": [{ "type": "and", "filters": [] }]
            },
            "sort": { "price": "asc" }
        });
        let url = listing_page_url("Conquerors of Wraeclast", "abc123", &query, "Seller#1");
        assert!(url.starts_with(
            "https://pathofexile2.com/trade/search/poe2/Conquerors%20of%20Wraeclast/"
        ));
        assert!(!url.contains("/item/"));
        assert!(!url.ends_with("/abc123"));
        let state = url.rsplit('/').next().unwrap();
        let decoded = decode_trade_query(state);
        assert_eq!(decoded["type"], "Gold Ring");
        assert_eq!(
            decoded["filters"]["trade_filters"]["filters"]["account"]["input"],
            "Seller#1"
        );
        assert_eq!(
            decoded["filters"]["type_filters"]["filters"]["rarity"]["option"],
            "rare"
        );
        let fallback = listing_page_url(
            "Conquerors of Wraeclast",
            "abc123",
            &query,
            "Unknown seller",
        );
        assert_eq!(
            fallback,
            "https://pathofexile2.com/trade/search/poe2/Conquerors%20of%20Wraeclast/abc123"
        );
    }

    #[test]
    fn single_listing_note_does_not_invent_a_price() {
        let note = match_note(1, 4, true);
        assert!(note.contains("1 listing"));
        assert!(note.contains("not a typical price"));
        assert!(note.contains("Tight filters"));
        assert!(!note.to_ascii_lowercase().contains("worth"));
        assert!(note.len() < 80);
        let many = match_note(12, 4, false);
        assert_eq!(many, "12 listings.");
        assert!(!many.contains("Showing"));
        assert!(!many.contains("stat filter"));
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
            totals: vec![],
            mods: vec![
                ModView {
                    index: 0,
                    text: "20% increased Movement Speed".into(),
                    kind: "explicit".into(),
                    stat_id: Some("explicit.ms".into()),
                    min: Some(18.0),
                    max: None,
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
                    max: None,
                    selected: true,
                    values: vec![30.0],
                    template: "# to maximum life".into(),
                    tier: Some("T3".into()),
                },
            ],
        };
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
        let (verdict, kind, rows) = compare_listing(&item, &cheaper, &[]);
        assert_eq!(kind, "stronger");
        assert_eq!(verdict, "Stronger");
        assert_eq!(rows[0].result, "stronger");
        assert_eq!(rows[1].result, "stronger");

        let missing = vec![ListingStat {
            kind: "explicit".into(),
            text: "18% increased Movement Speed".into(),
            values: vec![18.0],
            template: "#% increased movement speed".into(),
            tier: None,
        }];
        let (_, missing_kind, missing_rows) = compare_listing(&item, &missing, &[]);
        assert_eq!(missing_kind, "stronger");
        assert_eq!(missing_rows[1].result, "unmatched");
    }

    fn sample_mod(
        index: usize,
        text: &str,
        values: Vec<f64>,
        template: &str,
        selected: bool,
    ) -> ModView {
        ModView {
            index,
            text: text.into(),
            kind: "explicit".into(),
            stat_id: Some(format!("explicit.{index}")),
            min: values.first().copied(),
            max: None,
            selected,
            values,
            template: template.into(),
            tier: None,
        }
    }

    fn sample_item(mods: Vec<ModView>) -> ItemView {
        ItemView {
            item_class: "Boots".into(),
            rarity: "Rare".into(),
            name: "Spirit Pace".into(),
            base_type: "Charmed Shoes".into(),
            item_level: Some(70),
            quality: None,
            sockets: None,
            corrupted: false,
            unidentified: false,
            totals: vec![],
            mods,
        }
    }

    fn sample_stat(text: &str, values: Vec<f64>, template: &str) -> ListingStat {
        ListingStat {
            kind: "explicit".into(),
            text: text.into(),
            values,
            template: template.into(),
            tier: None,
        }
    }

    #[test]
    fn verdict_uses_every_matched_stat_not_only_ticked_mods() {
        let item = sample_item(vec![
            sample_mod(
                0,
                "20% increased Movement Speed",
                vec![20.0],
                "#% increased movement speed",
                true,
            ),
            sample_mod(
                1,
                "+30 to maximum Life",
                vec![30.0],
                "# to maximum life",
                true,
            ),
            sample_mod(2, "+40 to Armour", vec![40.0], "# to armour", false),
            sample_mod(
                3,
                "+20% to Fire Resistance",
                vec![20.0],
                "#% to fire resistance",
                false,
            ),
            sample_mod(
                4,
                "10% increased Rarity of Items found",
                vec![10.0],
                "#% increased rarity of items found",
                false,
            ),
        ]);
        let listing = vec![
            sample_stat(
                "18% increased Movement Speed",
                vec![18.0],
                "#% increased movement speed",
            ),
            sample_stat("+28 to maximum Life", vec![28.0], "# to maximum life"),
            sample_stat("+80 to Armour", vec![80.0], "# to armour"),
            sample_stat(
                "+19% to Fire Resistance",
                vec![19.0],
                "#% to fire resistance",
            ),
            sample_stat(
                "10% increased Rarity of Items found",
                vec![10.0],
                "#% increased rarity of items found",
            ),
            sample_stat("+12 to Dexterity", vec![12.0], "# to dexterity"),
        ];
        let (verdict, kind, rows) = compare_listing(&item, &listing, &[]);
        assert_eq!(kind, "mixed");
        assert_eq!(verdict, "Mixed");
        assert_eq!(rows[0].result, "stronger");
        assert_eq!(rows[1].result, "stronger");
        assert_eq!(rows[2].result, "much_weaker");
        assert_eq!(rows[5].result, "unmatched");
        assert!(rows[5].yours.is_none());
        assert_eq!(rows[5].theirs.as_deref(), Some("+12 to Dexterity"));
    }

    #[test]
    fn compare_rows_sort_matched_then_copied_only_then_listing_only() {
        let item = sample_item(vec![
            sample_mod(
                0,
                "20% increased Movement Speed",
                vec![20.0],
                "#% increased movement speed",
                true,
            ),
            sample_mod(
                1,
                "+18 to Evasion Rating",
                vec![18.0],
                "# to evasion rating",
                false,
            ),
            sample_mod(
                2,
                "+30 to maximum Life",
                vec![30.0],
                "# to maximum life",
                true,
            ),
        ]);
        let listing = vec![
            sample_stat(
                "18% increased Movement Speed",
                vec![18.0],
                "#% increased movement speed",
            ),
            sample_stat("+12 to Dexterity", vec![12.0], "# to dexterity"),
            sample_stat("+28 to maximum Life", vec![28.0], "# to maximum life"),
        ];
        let (_, _, rows) = compare_listing(&item, &listing, &[]);
        assert_eq!(rows.len(), 4);
        assert_eq!(
            rows[0].yours.as_deref(),
            Some("20% increased Movement Speed")
        );
        assert_eq!(
            rows[0].theirs.as_deref(),
            Some("18% increased Movement Speed")
        );
        assert_eq!(rows[1].yours.as_deref(), Some("+30 to maximum Life"));
        assert_eq!(rows[1].theirs.as_deref(), Some("+28 to maximum Life"));
        assert_eq!(rows[2].yours.as_deref(), Some("+18 to Evasion Rating"));
        assert!(rows[2].theirs.is_none());
        assert!(rows[3].yours.is_none());
        assert_eq!(rows[3].theirs.as_deref(), Some("+12 to Dexterity"));
        assert_eq!(rows[0].result, "stronger");
        assert_eq!(rows[1].result, "stronger");
        assert_eq!(rows[2].result, "unmatched");
        assert_eq!(rows[3].result, "unmatched");
    }

    #[test]
    fn compact_budget_summary_stays_short() {
        let unknown = SearchBudget {
            known: false,
            windows: Vec::new(),
            close_to_timeout: false,
            wait_seconds: None,
            summary: String::new(),
        };
        assert_eq!(compact_budget_summary(&unknown, &unknown), "S — · F —");
        let search = SearchBudget {
            known: true,
            windows: vec![
                crate::rate_limit::BudgetWindow {
                    hits: 1,
                    limit: 5,
                    period: 10,
                    remaining: 4,
                },
                crate::rate_limit::BudgetWindow {
                    hits: 1,
                    limit: 15,
                    period: 60,
                    remaining: 14,
                },
            ],
            close_to_timeout: false,
            wait_seconds: None,
            summary: String::new(),
        };
        let fetch = SearchBudget {
            known: true,
            windows: vec![crate::rate_limit::BudgetWindow {
                hits: 1,
                limit: 10,
                period: 10,
                remaining: 9,
            }],
            close_to_timeout: true,
            wait_seconds: None,
            summary: String::new(),
        };
        let summary = compact_budget_summary(&search, &fetch);
        assert_eq!(summary, "S 4/5·14/15 · F 9/10 close");
        assert!(!summary.contains("budget"));
        assert!(summary.len() < 40);
    }

    #[test]
    fn relative_bands_use_gap_over_the_larger_roll() {
        assert_eq!(roll_band(100.0, 100.0, false), "close");
        assert_eq!(roll_band(100.0, 98.0, false), "close");
        assert_eq!(roll_band(110.0, 100.0, false), "stronger");
        assert_eq!(roll_band(100.0, 110.0, false), "weaker");
        assert_eq!(roll_band(200.0, 50.0, false), "much_stronger");
        assert_eq!(roll_band(50.0, 200.0, false), "much_weaker");
        assert_eq!(
            compare_rolls("+50 to Armour", &[50.0], &[200.0]),
            "much_weaker"
        );
    }

    #[test]
    fn lower_roll_is_better_for_reduced_maximum_life() {
        assert!(lower_roll_is_better("30% reduced maximum Life"));
        assert!(!lower_roll_is_better("35% reduced Attribute Requirements"));
        assert_eq!(
            compare_rolls("20% reduced maximum Life", &[20.0], &[30.0]),
            "stronger"
        );
        assert_eq!(
            compare_rolls("30% reduced maximum Life", &[30.0], &[20.0]),
            "weaker"
        );
        let item = sample_item(vec![sample_mod(
            0,
            "20% reduced maximum Life",
            vec![20.0],
            "#% reduced maximum life",
            false,
        )]);
        let listing = vec![sample_stat(
            "30% reduced maximum Life",
            vec![30.0],
            "#% reduced maximum life",
        )];
        let (verdict, kind, rows) = compare_listing(&item, &listing, &[]);
        assert_eq!(rows[0].result, "stronger");
        assert_eq!(kind, "stronger");
        assert_eq!(verdict, "Stronger");
    }

    #[test]
    fn matched_stat_without_a_usable_roll_is_not_colored() {
        assert_eq!(compare_rolls("Cannot be Frozen", &[], &[]), "unknown");
        let item = sample_item(vec![
            sample_mod(
                0,
                "+30 to maximum Life",
                vec![30.0],
                "# to maximum life",
                true,
            ),
            sample_mod(1, "Cannot be Frozen", vec![], "cannot be frozen", false),
        ]);
        let listing = vec![
            sample_stat("+30 to maximum Life", vec![30.0], "# to maximum life"),
            sample_stat("Cannot be Frozen", vec![], "cannot be frozen"),
        ];
        let (verdict, kind, rows) = compare_listing(&item, &listing, &[]);
        assert_eq!(rows[1].result, "unknown");
        assert_eq!(kind, "close");
        assert_eq!(verdict, "Close");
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
                max: m.max,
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
        assert!(result.listings[0]
            .listing_url
            .contains("/trade/search/poe2/"));
        assert_ne!(result.listings[0].listing_url, result.trade_url);
        assert!(!result.listings[0].listing_url.contains("/item/"));
        if result.can_load_more {
            let search_left_before = client.search_budget();
            let more = client.load_more().await.unwrap();
            assert!(more.listings.len() > result.listings.len());
            assert!(more.listings.len() <= result.available_ids);
            let search_left_after = client.search_budget();
            assert_eq!(
                search_left_before.windows.first().map(|window| window.hits),
                search_left_after.windows.first().map(|window| window.hits)
            );
        }
    }

    #[test]
    fn next_fetch_batch_uses_later_ids_from_the_same_search() {
        let ids: Vec<String> = (0..25).map(|n| n.to_string()).collect();
        let first: Vec<_> = ids.iter().take(FETCH_BATCH).cloned().collect();
        let second: Vec<_> = ids
            .iter()
            .skip(first.len())
            .take(FETCH_BATCH)
            .cloned()
            .collect();
        assert_eq!(first, (0..10).map(|n| n.to_string()).collect::<Vec<_>>());
        assert_eq!(second, (10..20).map(|n| n.to_string()).collect::<Vec<_>>());
    }

    #[test]
    fn listing_age_uses_indexed_timestamp() {
        let now = parse_rfc3339_utc("2027-01-02T07:10:01Z").unwrap();
        assert_eq!(listing_age_label(Some("2027-01-02T04:10:01Z"), now), "3h");
        assert_eq!(listing_age_label(Some("2026-12-31T07:10:01Z"), now), "2d");
        assert_eq!(listing_age_label(None, now), "No timestamp");
        assert_eq!(listing_age_label(Some(""), now), "No timestamp");
        assert_eq!(
            listing_age_label(Some("not-a-date"), now),
            "Unreadable timestamp"
        );
        assert_eq!(listing_age_label(Some("2027-01-02T07:09:40Z"), now), "<1m");
        assert_eq!(listing_age_label(Some("2027-01-02T06:40:01Z"), now), "30m");
    }

    #[test]
    fn fetch_payload_reads_indexed_and_item_totals() {
        let raw = r#"{
            "result": [{
                "listing": {
                    "indexed": "2026-12-30T18:01:01Z",
                    "price": { "type": "~b/o", "amount": 1, "currency": "alch" },
                    "account": { "name": "Seller#1" }
                },
                "item": {
                    "name": "Oblivion Span",
                    "typeLine": "Charmed Shoes",
                    "ilvl": 71,
                    "properties": [
                        {"name": "Boots", "values": [], "displayMode": 0, "type": 109},
                        {"name": "[Evasion|Evasion Rating]", "values": [["128", 0]], "displayMode": 0, "type": 17},
                        {"name": "[EnergyShield|Energy Shield]", "values": [["39", 0]], "displayMode": 0, "type": 18}
                    ],
                    "extended": {"ev": 154, "ev_aug": true, "es": 47, "es_aug": true, "hashes": {}}
                }
            }]
        }"#;
        let payload: FetchResponse = serde_json::from_str(raw).unwrap();
        let entry = payload.result[0].as_ref().unwrap();
        assert_eq!(
            entry.listing.as_ref().unwrap().indexed.as_deref(),
            Some("2026-12-30T18:01:01Z")
        );
        let totals = listing_totals(entry.item.as_ref().unwrap());
        assert_eq!(
            totals
                .iter()
                .map(|total| (total.key.as_str(), total.display.as_str()))
                .collect::<Vec<_>>(),
            vec![("evasion", "154"), ("energy_shield", "47")]
        );
    }

    #[test]
    fn fetch_payload_without_timestamp_or_totals_stays_empty() {
        let raw = r#"{
            "listing": { "account": { "name": "Seller#1" } },
            "item": { "name": "Sol Loop", "typeLine": "Gold Ring", "properties": [{"name": "Ring", "values": []}] }
        }"#;
        let entry: FetchEntry = serde_json::from_str(raw).unwrap();
        assert!(entry.listing.as_ref().unwrap().indexed.is_none());
        assert!(listing_totals(entry.item.as_ref().unwrap()).is_empty());
        assert_eq!(listing_age_label(None, 0), "No timestamp");
    }

    #[test]
    fn listing_weapon_totals_keep_damage_ranges() {
        let raw = r#"{
            "name": "Horror Edge",
            "typeLine": "Soaring Spear",
            "properties": [
                {"name": "[Spear]", "values": []},
                {"name": "[Physical] Damage", "values": [["47-87", 1]]},
                {"name": "[Critical|Critical Hit] Chance", "values": [["6.45%", 1]]},
                {"name": "Attacks per Second", "values": [["1.60", 0]]}
            ],
            "extended": {"dps": 128, "pdps": 128, "edps": 0}
        }"#;
        let item: FetchItem = serde_json::from_str(raw).unwrap();
        let totals = listing_totals(&item);
        assert_eq!(
            totals
                .iter()
                .map(|total| (
                    total.key.as_str(),
                    total.display.as_str(),
                    total.values.clone()
                ))
                .collect::<Vec<_>>(),
            vec![
                ("physical_damage", "47-87", vec![47.0, 87.0]),
                ("critical_hit_chance", "6.45%", vec![6.45]),
                ("attacks_per_second", "1.60", vec![1.60]),
            ]
        );
    }

    #[test]
    fn compare_totals_color_both_sides_and_keep_one_sided_values() {
        let mut item = sample_item(vec![]);
        item.totals = vec![
            item_total("evasion", "245").unwrap(),
            item_total("energy_shield", "76").unwrap(),
        ];
        let listing_totals = vec![
            item_total("evasion", "154").unwrap(),
            item_total("spirit", "100").unwrap(),
        ];
        let (_, _, rows) = compare_listing(&item, &[], &listing_totals);
        assert_eq!(rows[0].group, "total");
        assert_eq!(rows[0].label, "Evasion Rating");
        assert_eq!(rows[0].yours.as_deref(), Some("245"));
        assert_eq!(rows[0].theirs.as_deref(), Some("154"));
        assert_eq!(rows[0].result, "stronger");
        assert_eq!(rows[1].label, "Energy Shield");
        assert_eq!(rows[1].yours.as_deref(), Some("76"));
        assert!(rows[1].theirs.is_none());
        assert_eq!(rows[1].result, "unmatched");
        assert_eq!(rows[2].label, "Spirit");
        assert!(rows[2].yours.is_none());
        assert_eq!(rows[2].theirs.as_deref(), Some("100"));
        assert_eq!(rows[2].result, "unmatched");
    }

    #[test]
    fn reload_time_treats_a_lower_total_as_better() {
        assert!(lower_roll_is_better("Reload Time"));
        assert_eq!(compare_rolls("Reload Time", &[0.8], &[1.1]), "stronger");
    }
}
