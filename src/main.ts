import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { currentMonitor, getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { openUrl } from "@tauri-apps/plugin-opener";

type ModView = {
  index: number;
  text: string;
  kind: string;
  stat_id: string | null;
  min: number | null;
  max: number | null;
  selected: boolean;
  values: number[];
  template: string;
  tier: string | null;
};

type ItemTotal = {
  key: string;
  label: string;
  display: string;
  values: number[];
};

type ItemView = {
  item_class: string;
  rarity: string;
  name: string;
  base_type: string;
  item_level: number | null;
  quality: number | null;
  sockets: string | null;
  corrupted: boolean;
  unidentified: boolean;
  totals: ItemTotal[];
  mods: ModView[];
};

type ListingStat = {
  kind: string;
  text: string;
  values: number[];
  template: string;
  tier: string | null;
};

type CompareRow = {
  label: string;
  yours: string | null;
  theirs: string | null;
  yours_tier: string | null;
  theirs_tier: string | null;
  result: string;
  group?: string;
};

type ListingView = {
  amount: number | null;
  currency: string | null;
  currency_label: string;
  seller: string;
  item_name: string;
  listing_url: string;
  item_level: number | null;
  listed_at: string | null;
  age: string;
  stats: ListingStat[];
  totals: ItemTotal[];
  verdict: string;
  verdict_kind: string;
  rows: CompareRow[];
};

type SearchResult = {
  total: number;
  listings: ListingView[];
  trade_url: string;
  cached: boolean;
  query: unknown;
  filter_count: number;
  filters_tight: boolean;
  match_note: string;
  available_ids: number;
  can_load_more: boolean;
  inexact: boolean;
};

type SearchBudget = {
  known: boolean;
  windows: { hits: number; limit: number; period: number; remaining: number }[];
  close_to_timeout: boolean;
  wait_seconds: number | null;
  summary: string;
};

type InitPayload = {
  leagues: string[];
  default_league: string;
  catalog_ready: boolean;
  catalog_error: string | null;
};

type UpdateNotice = {
  version: string;
  download_url: string;
};

type CapturePayload = {
  ok: boolean;
  item: ItemView | null;
  error: string | null;
};

type TradeError = {
  kind: "rate_limited" | "http" | "message";
  wait_seconds?: number;
  status?: number;
  message: string;
};

const app = document.querySelector<HTMLDivElement>("#app")!;

let leagues: string[] = ["Conquerors of Wraeclast"];
let league = "Conquerors of Wraeclast";
let item: ItemView | null = null;
let statusText = "Loading trade catalogs…";
let waitSeconds = 0;
let waitTimer: number | null = null;
let searching = false;
let loadingMore = false;
let results: SearchResult | null = null;
let listingPage = 0;
const LISTING_PAGE_SIZE = 10;
let instantBuyout = true;
let budgetText = "S — · F —";
let budgetClose = false;
let openListing: number | null = null;
let budgetTimer: number | null = null;
let showMinHelp = false;
let showVerdictHelp = false;
let updateNotice: UpdateNotice | null = null;
let updateDismissed = false;

const CURRENCY_ICONS = new Set([
  "wisdom",
  "transmute",
  "aug",
  "chance",
  "alch",
  "chaos",
  "greater-chaos-orb",
  "perfect-chaos-orb",
  "vaal",
  "regal",
  "greater-regal-orb",
  "perfect-regal-orb",
  "exalted",
  "greater-exalted-orb",
  "perfect-exalted-orb",
  "divine",
  "annul",
  "artificers",
  "fracturing-orb",
  "mirror",
  "hinekoras-lock",
  "lesser-jewellers-orb",
  "greater-jewellers-orb",
  "perfect-jewellers-orb",
  "scrap",
  "whetstone",
  "etcher",
  "bauble",
  "gcp",
]);

function setStatus(text: string) {
  statusText = text;
  render();
}

function startWait(seconds: number, message: string) {
  waitSeconds = Math.max(1, Math.ceil(seconds));
  statusText = message;
  if (waitTimer !== null) {
    window.clearInterval(waitTimer);
  }
  waitTimer = window.setInterval(() => {
    waitSeconds -= 1;
    if (waitSeconds <= 0) {
      waitSeconds = 0;
      if (waitTimer !== null) {
        window.clearInterval(waitTimer);
        waitTimer = null;
      }
      statusText = "Wait finished. Press Search when ready.";
    } else {
      statusText = `Trade site rate limit: wait ${waitSeconds}s.`;
    }
    render();
  }, 1000);
  render();
}

function selectedPayload() {
  if (!item) return [];
  return item.mods
    .filter((mod) => mod.selected && mod.stat_id)
    .map((mod) => ({ index: mod.index, min: mod.min, max: mod.max }));
}

async function runSearch() {
  if (!item || searching || waitSeconds > 0) return;
  searching = true;
  results = null;
  setStatus("Searching the trade site…");
  try {
    const result = await invoke<SearchResult>("search_listings", {
      request: {
        league,
        item,
        selected: selectedPayload(),
        instant_buyout: instantBuyout,
      },
    });
    results = result;
    listingPage = 0;
    openListing = null;
    statusText = searchSummaryText(result);
    await refreshBudget();
  } catch (err) {
    const tradeErr = err as TradeError;
    if (tradeErr && tradeErr.kind === "rate_limited") {
      startWait(tradeErr.wait_seconds ?? 60, tradeErr.message);
    } else if (tradeErr && tradeErr.message) {
      statusText = tradeErr.message;
    } else {
      statusText = String(err);
    }
  } finally {
    searching = false;
    render();
  }
}

function showItem(next: ItemView) {
  item = next;
  results = null;
  listingPage = 0;
  openListing = null;
  statusText = "Tick the mods that matter, then press Search.";
  render();
}

async function refreshBudget() {
  try {
    const budget = await invoke<SearchBudget>("search_budget");
    budgetText = budget.summary;
    budgetClose = budget.close_to_timeout;
  } catch {
    budgetText = "Budget unread";
    budgetClose = false;
  }
  const budgetEl = document.querySelector<HTMLElement>(".budget");
  if (budgetEl) {
    budgetEl.textContent = budgetText;
    budgetEl.classList.toggle("close", budgetClose);
  }
}

function render() {
  const searchDisabled = !item || searching || waitSeconds > 0;
  app.innerHTML = `
    <header>
      <div class="title-row">
        <h1>Bards Div Master</h1>
        <span class="budget ${budgetClose ? "close" : ""}" title="Search and fetch budget">${escapeHtml(budgetText)}</span>
        <label class="league">
          League
          <select id="league">
            ${leagues
              .map(
                (name) =>
                  `<option value="${escapeHtml(name)}" ${name === league ? "selected" : ""}>${escapeHtml(name)}</option>`,
              )
              .join("")}
          </select>
        </label>
      </div>
      <p class="hint">Hover an item in game and press <kbd>Alt</kbd>+<kbd>E</kbd>. This sends one Ctrl+C and reads the clipboard once.</p>
    </header>

    ${
      updateNotice && !updateDismissed
        ? `<section class="update">Version ${escapeHtml(updateNotice.version)} is available. <button class="update-link" id="update-link" type="button">Download</button> <button class="update-dismiss" id="update-dismiss" type="button">Dismiss</button></section>`
        : ""
    }

    <section class="status ${waitSeconds > 0 ? "wait" : ""}">${escapeHtml(statusText)}</section>

    ${
      item
        ? `<section class="item">
            <div class="item-name rarity-${item.rarity.toLowerCase()}">${escapeHtml(item.name)}</div>
            <div class="item-base">${escapeHtml(item.base_type)} · ${escapeHtml(item.rarity)} · ${escapeHtml(item.item_class)}</div>
            <div class="meta">
              ${item.item_level != null ? `Item Level ${item.item_level}` : ""}
              ${item.quality != null ? ` · Quality ${item.quality}%` : ""}
              ${item.corrupted ? " · Corrupted" : ""}
              ${item.unidentified ? " · Unidentified" : ""}
            </div>
            ${itemTotalsHtml(item.totals)}
            <label class="check">
              <input id="buyout" type="checkbox" ${instantBuyout ? "checked" : ""} />
              Instant Buyout only
            </label>
            <div class="mods-head">
              <span>Search filters</span>
              <button class="help" id="min-help" type="button" title="How the filter numbers are chosen" aria-label="How the filter numbers are chosen">?</button>
            </div>
            <p class="help-box ${showMinHelp ? "" : "hidden"}" id="min-help-box">
              The first number next to a mod is a minimum set a little under your roll so similar items still match. The second number is an optional maximum. Leave max empty for no maximum. You can edit both before you search.
            </p>
            ${
              item.mods.some((mod) => mod.tier)
                ? ""
                : `<p class="muted">This copied item has no tier data.</p>`
            }
            <div class="mods">
              ${
                item.mods.length === 0
                  ? `<p class="muted">No modifiers to filter. Search will use the item name or base.</p>`
                  : item.mods
                      .map(
                        (mod) => `
                    <label class="mod ${mod.stat_id ? "" : "unmatched"}">
                      <input type="checkbox" data-index="${mod.index}" ${mod.selected ? "checked" : ""} ${mod.stat_id ? "" : "disabled"} />
                      <span class="mod-text">${escapeHtml(mod.text)}</span>
                      <span class="mod-kind">${escapeHtml(mod.tier ? `${mod.tier} ${mod.kind}` : mod.kind)}</span>
                      ${
                        mod.min != null
                          ? `<input class="min" data-min="${mod.index}" type="number" step="any" value="${mod.min}" title="Minimum" aria-label="Minimum" />
                      <input class="max" data-max="${mod.index}" type="number" step="any" value="${mod.max ?? ""}" placeholder="max" title="Maximum. Empty means no maximum." aria-label="Maximum" />`
                          : ""
                      }
                    </label>`,
                      )
                      .join("")
              }
            </div>
            <button id="search" class="search" type="button" ${searchDisabled ? "disabled" : ""}>
              ${waitSeconds > 0 ? `Wait ${waitSeconds}s` : searching ? "Searching…" : "Search"}
            </button>
          </section>`
        : ""
    }

    ${
      results
        ? `<section class="results">
            <div class="results-head">
              <h2>Cheapest listings</h2>
              <button class="help" id="verdict-help" type="button" title="How the matched-stat verdict works" aria-label="How the matched-stat verdict works">?</button>
              <button class="open-search" id="trade-link" type="button">Open this search on the trade site</button>
            </div>
            <p class="help-box ${showVerdictHelp ? "" : "hidden"}" id="verdict-help-box">
              Ticked mods set the trade search. The verdict uses every stat that matches between your item and the listing.
            </p>
            ${
              results.listings.length === 0
                ? `<p class="muted">No listings returned.</p>`
                : `<table>
                    <thead><tr><th>Price</th><th>Currency</th><th>Seller</th><th>Age</th><th>Matched stats</th><th></th><th></th></tr></thead>
                    <tbody>
                      ${pageListings(results)
                        .map(
                          ({ listing, index }) => `<tr>
                            <td>${listing.amount ?? "—"}</td>
                            <td>${currencyHtml(listing)}</td>
                            <td>${escapeHtml(listing.seller)}</td>
                            <td class="listing-age ${listing.listed_at ? "" : "missing"}" title="${escapeHtml(listing.listed_at ?? "No timestamp")}">${escapeHtml(listing.age || "No timestamp")}</td>
                            <td class="verdict verdict-${escapeHtml(listing.verdict_kind)}">${escapeHtml(listing.verdict)}</td>
                            <td><button class="eye" type="button" data-listing="${index}" title="Show this item's stats" aria-label="Show this item's stats">👁</button></td>
                            <td>${
                              listing.listing_url
                                ? `<button class="open-listing" type="button" data-listing-url="${escapeHtml(listing.listing_url)}" title="Open this seller's listings on the trade site" aria-label="Open this seller's listings on the trade site">Open</button>`
                                : ""
                            }</td>
                          </tr>
                          ${
                            openListing === index
                              ? `<tr class="compare-row"><td colspan="7">${compareHtml(listing)}</td></tr>`
                              : ""
                          }`,
                        )
                        .join("")}
                    </tbody>
                  </table>
                  <div class="row listing-pager">
                    <button id="prev-listings" type="button" ${listingPage === 0 ? "disabled" : ""}>Previous 10</button>
                    <button id="next-listings" type="button" ${canShowNext(results) && !loadingMore && waitSeconds === 0 ? "" : "disabled"}>
                      ${loadingMore ? "Loading…" : "Next 10"}
                    </button>
                  </div>`
            }
          </section>`
        : ""
    }

  `;

  document.querySelector<HTMLSelectElement>("#league")?.addEventListener("change", (event) => {
    league = (event.target as HTMLSelectElement).value;
  });
  document.querySelector("#search")?.addEventListener("click", () => {
    void runSearch();
  });
  document.querySelector("#prev-listings")?.addEventListener("click", () => {
    if (listingPage > 0) {
      listingPage -= 1;
      openListing = null;
      if (results) statusText = searchSummaryText(results);
      render();
    }
  });
  document.querySelector("#next-listings")?.addEventListener("click", () => {
    void showNextListings();
  });
  document.querySelector<HTMLInputElement>("#buyout")?.addEventListener("change", (event) => {
    instantBuyout = (event.target as HTMLInputElement).checked;
  });
  document.querySelectorAll<HTMLInputElement>("input[data-index]").forEach((box) => {
    box.addEventListener("change", () => {
      const index = Number(box.dataset.index);
      const mod = item?.mods.find((entry) => entry.index === index);
      if (mod) mod.selected = box.checked;
    });
  });
  document.querySelectorAll<HTMLInputElement>("input[data-min]").forEach((input) => {
    input.addEventListener("change", () => {
      const index = Number(input.dataset.min);
      const mod = item?.mods.find((entry) => entry.index === index);
      if (mod) {
        const value = Number(input.value);
        mod.min = Number.isFinite(value) ? value : mod.min;
      }
    });
  });
  document.querySelectorAll<HTMLInputElement>("input[data-max]").forEach((input) => {
    input.addEventListener("change", () => {
      const index = Number(input.dataset.max);
      const mod = item?.mods.find((entry) => entry.index === index);
      if (mod) {
        if (input.value.trim() === "") {
          mod.max = null;
          return;
        }
        const value = Number(input.value);
        mod.max = Number.isFinite(value) ? value : null;
      }
    });
  });
  document.querySelector("#update-link")?.addEventListener("click", () => {
    if (updateNotice?.download_url) {
      void openUrl(updateNotice.download_url);
    }
  });
  document.querySelector("#update-dismiss")?.addEventListener("click", () => {
    updateDismissed = true;
    render();
  });
  document.querySelector("#trade-link")?.addEventListener("click", () => {
    if (results?.trade_url) {
      void openUrl(results.trade_url);
    }
  });
  document.querySelectorAll<HTMLButtonElement>("button[data-listing-url]").forEach((button) => {
    button.addEventListener("click", () => {
      const url = button.dataset.listingUrl;
      if (url) void openUrl(url);
    });
  });
  document.querySelector("#min-help")?.addEventListener("click", () => {
    showMinHelp = !showMinHelp;
    render();
  });
  document.querySelector("#verdict-help")?.addEventListener("click", () => {
    showVerdictHelp = !showVerdictHelp;
    render();
  });
  document.querySelectorAll<HTMLButtonElement>("button[data-listing]").forEach((button) => {
    button.addEventListener("click", () => {
      const index = Number(button.dataset.listing);
      openListing = openListing === index ? null : index;
      render();
    });
  });
  void fitWindow();
}

function pageListings(result: SearchResult): { listing: ListingView; index: number }[] {
  const start = listingPage * LISTING_PAGE_SIZE;
  return result.listings.slice(start, start + LISTING_PAGE_SIZE).map((listing, offset) => ({
    listing,
    index: start + offset,
  }));
}

function canShowNext(result: SearchResult): boolean {
  const nextStart = (listingPage + 1) * LISTING_PAGE_SIZE;
  return nextStart < result.listings.length || result.can_load_more;
}

function moreMatchesNote(result: SearchResult): string {
  const loaded = result.listings.length;
  const available = result.available_ids || loaded;
  if (result.listings.length === 0) return "";
  if (result.inexact || result.total > available) {
    return "More matches may need another search or the trade site.";
  }
  return "";
}

function searchSummaryText(result: SearchResult): string {
  const cacheNote = result.cached ? " Cached." : "";
  const more = moreMatchesNote(result);
  return more ? `${result.match_note} ${more}${cacheNote}` : `${result.match_note}${cacheNote}`;
}

async function showNextListings() {
  if (!results || loadingMore || waitSeconds > 0) return;
  const nextStart = (listingPage + 1) * LISTING_PAGE_SIZE;
  if (nextStart < results.listings.length) {
    listingPage += 1;
    openListing = null;
    statusText = searchSummaryText(results);
    render();
    return;
  }
  if (!results.can_load_more) return;
  loadingMore = true;
  statusText = "Loading the next listings from the same search…";
  render();
  try {
    const result = await invoke<SearchResult>("load_more_listings");
    results = result;
    listingPage += 1;
    openListing = null;
    statusText = searchSummaryText(result);
    await refreshBudget();
  } catch (err) {
    const tradeErr = err as TradeError;
    if (tradeErr && tradeErr.kind === "rate_limited") {
      startWait(tradeErr.wait_seconds ?? 60, tradeErr.message);
    } else if (tradeErr && tradeErr.message) {
      statusText = tradeErr.message;
    } else {
      statusText = String(err);
    }
  } finally {
    loadingMore = false;
    render();
  }
}

function itemTotalsHtml(totals: ItemTotal[] | undefined): string {
  if (!totals || totals.length === 0) return "";
  return `<div class="item-totals">${totals
    .map(
      (total) => `<div class="item-total">
        <span class="item-total-label">${escapeHtml(total.label)}</span>
        <span class="item-total-value">${escapeHtml(total.display)}</span>
      </div>`,
    )
    .join("")}</div>`;
}

function compareHtml(listing: ListingView): string {
  const rows =
    listing.rows.length === 0
      ? `<tr><td colspan="3">No stats returned for this listing.</td></tr>`
      : listing.rows
          .map(
            (row) => `<tr class="${compareRowClass(row.result)}${row.group === "total" ? " compare-total" : ""}">
              <td>${escapeHtml(totalOrMod(row, "yours"))}${tierSuffix(row.yours_tier)}</td>
              <td>${escapeHtml(totalOrMod(row, "theirs"))}${tierSuffix(row.theirs_tier)}</td>
              <td class="verdict verdict-${escapeHtml(row.result)}">${escapeHtml(resultLabel(row.result))}</td>
            </tr>`,
          )
          .join("");
  return `
    <div class="compare">
      <div class="muted">${escapeHtml(item?.name ?? "")} ${escapeHtml(item?.base_type ?? "")} vs ${escapeHtml(listing.item_name)}${listing.item_level != null ? ` · Item Level ${listing.item_level}` : ""}</div>
      <p class="verdict verdict-${escapeHtml(listing.verdict_kind)}">${escapeHtml(listing.verdict)}</p>
      <table class="compare-table">
        <thead><tr><th>Your item</th><th>This listing</th><th>Match</th></tr></thead>
        <tbody>${rows}</tbody>
      </table>
    </div>
  `;
}

function totalOrMod(row: CompareRow, side: "yours" | "theirs"): string {
  const value = side === "yours" ? row.yours : row.theirs;
  if (!value) return "—";
  if (row.group === "total") return `${row.label}: ${value}`;
  return value;
}

function tierSuffix(tier: string | null): string {
  return tier ? ` <span class="mod-kind">${escapeHtml(tier)}</span>` : "";
}

function compareRowClass(result: string): string {
  switch (result) {
    case "much_stronger":
    case "stronger":
    case "close":
    case "weaker":
    case "much_weaker":
      return `compare-${result}`;
    default:
      return "";
  }
}

function resultLabel(result: string): string {
  switch (result) {
    case "much_stronger":
      return "Much stronger";
    case "stronger":
      return "Stronger";
    case "close":
      return "Close";
    case "weaker":
      return "Weaker";
    case "much_weaker":
      return "Much weaker";
    case "mixed":
      return "Mixed";
    case "unknown":
      return "Cannot judge";
    default:
      return "Not matched";
  }
}

function currencyHtml(listing: ListingView): string {
  const name = escapeHtml(listing.currency_label);
  const icon = currencyIconSrc(listing.currency);
  if (!icon) return name;
  return `<span class="currency"><img class="currency-icon" src="${icon}" alt="" onerror="this.remove()" />${name}</span>`;
}

function currencyIconSrc(code: string | null): string | null {
  if (!code) return null;
  const key = code === "exa" ? "exalted" : code;
  if (!CURRENCY_ICONS.has(key)) return null;
  return `/currency/${key}.png`;
}

let fitToken = 0;

function nextFrame(): Promise<void> {
  return new Promise((resolve) => {
    requestAnimationFrame(() => resolve());
  });
}

function measureContentHeight(root: HTMLElement, width: number): number {
  root.style.width = `${width}px`;
  root.style.height = "fit-content";
  return Math.ceil(root.scrollHeight);
}

function clearFitStyles(root: HTMLElement) {
  root.style.width = "";
  root.style.height = "";
}

async function fitWindow() {
  const root = document.querySelector<HTMLElement>("#app");
  if (!root) return;
  const token = ++fitToken;
  try {
    let monitor = null;
    try {
      monitor = await currentMonitor();
    } catch {
      monitor = null;
    }
    if (token !== fitToken) return;

    const scale = monitor?.scaleFactor ?? 1;
    const maxWidth = monitor ? Math.floor(monitor.workArea.size.width / scale) - 24 : 900;
    const maxHeight = monitor ? Math.floor(monitor.workArea.size.height / scale) - 24 : 1000;
    const width = Math.min(openListing !== null || results ? 760 : 500, maxWidth);

    const applySize = async () => {
      if (token !== fitToken) return null;
      const contentHeight = measureContentHeight(root, width);
      const height = Math.min(Math.max(contentHeight + 2, 140), maxHeight);
      document.documentElement.style.overflow = contentHeight + 2 > maxHeight ? "auto" : "hidden";
      await getCurrentWindow().setSize(new LogicalSize(width, height));
      return height;
    };

    const firstHeight = await applySize();
    if (firstHeight === null || token !== fitToken) return;

    // Width changes reflow the item and results, so measure again after the window catches up.
    await nextFrame();
    if (token !== fitToken) return;
    const contentHeight = measureContentHeight(root, width);
    const height = Math.min(Math.max(contentHeight + 2, 140), maxHeight);
    if (height !== firstHeight) {
      document.documentElement.style.overflow = contentHeight + 2 > maxHeight ? "auto" : "hidden";
      await getCurrentWindow().setSize(new LogicalSize(width, height));
    }
    if (token !== fitToken) return;
    clearFitStyles(root);
  } catch {
    if (token === fitToken) clearFitStyles(root);
    // The Vite page can open outside the Tauri window.
  }
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

async function checkForUpdate() {
  try {
    const notice = await invoke<UpdateNotice | null>("check_update");
    if (notice?.version && notice.download_url && !updateDismissed) {
      updateNotice = notice;
      render();
    }
  } catch {
    // A failed check shows nothing extra.
  }
}

async function boot() {
  render();
  void checkForUpdate();
  try {
    const init = await invoke<InitPayload>("init_app");
    leagues = init.leagues;
    league = init.default_league;
    statusText = init.catalog_ready
      ? "Ready. Hover an item and press Alt+E."
      : `Catalog load failed: ${init.catalog_error ?? "unknown error"}. Parsing still works; stat matching may be limited.`;
  } catch (err) {
    statusText = `Startup failed: ${String(err)}`;
  }
  await listen<CapturePayload>("item-captured", (event) => {
    if (event.payload.ok && event.payload.item) {
      showItem(event.payload.item);
    } else {
      item = null;
      results = null;
      listingPage = 0;
      openListing = null;
      setStatus(event.payload.error ?? "Could not read an item.");
    }
  });
  await refreshBudget();
  if (budgetTimer === null) {
    budgetTimer = window.setInterval(() => {
      void refreshBudget();
    }, 2000);
  }
  render();
}

void boot();
