import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";

type ModView = {
  index: number;
  text: string;
  kind: string;
  stat_id: string | null;
  min: number | null;
  selected: boolean;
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
  mods: ModView[];
};

type ListingStat = {
  kind: string;
  text: string;
};

type ListingView = {
  amount: number | null;
  currency: string | null;
  currency_label: string;
  seller: string;
  item_name: string;
  item_level: number | null;
  stats: ListingStat[];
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
let results: SearchResult | null = null;
let instantBuyout = true;
let pasteText = "";
let budgetText = "Search budget is unknown until the first search.";
let budgetClose = false;
let openListing: number | null = null;
let budgetTimer: number | null = null;
let showMinHelp = false;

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
    .map((mod) => ({ index: mod.index, min: mod.min }));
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
    openListing = null;
    const cacheNote = result.cached ? " Identical search reused from cache." : "";
    statusText = `${result.match_note} Showing the cheapest ${result.listings.length}.${cacheNote}`;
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
    budgetText = "Search budget could not be read.";
    budgetClose = false;
  }
  const budgetEl = document.querySelector<HTMLElement>(".budget");
  if (budgetEl) {
    budgetEl.textContent = budgetText;
    budgetEl.classList.toggle("close", budgetClose);
  }
}

async function parsePaste() {
  try {
    const parsed = await invoke<ItemView>("parse_item_text", { text: pasteText });
    showItem(parsed);
  } catch (err) {
    item = null;
    results = null;
    setStatus(String(err));
  }
}

async function readClipboard() {
  try {
    const parsed = await invoke<ItemView>("read_clipboard_item");
    showItem(parsed);
  } catch (err) {
    item = null;
    results = null;
    setStatus(String(err));
  }
}

function render() {
  const searchDisabled = !item || searching || waitSeconds > 0;
  app.innerHTML = `
    <header>
      <div class="title-row">
        <h1>Bards Div Master</h1>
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

    <section class="status ${waitSeconds > 0 ? "wait" : ""}">${escapeHtml(statusText)}</section>
    <section class="budget ${budgetClose ? "close" : ""}">${escapeHtml(budgetText)}</section>

    <section class="paste">
      <textarea id="paste" placeholder="If copy fails, paste English item text here.">${escapeHtml(pasteText)}</textarea>
      <div class="row">
        <button id="parse-paste" type="button">Show pasted item</button>
        <button id="read-clip" type="button">Read clipboard once</button>
      </div>
    </section>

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
            <label class="check">
              <input id="buyout" type="checkbox" ${instantBuyout ? "checked" : ""} />
              Instant Buyout only
            </label>
            <div class="mods-head">
              <span>Search filters</span>
              <button class="help" id="min-help" type="button" title="How the filter numbers are chosen" aria-label="How the filter numbers are chosen">?</button>
            </div>
            <p class="help-box ${showMinHelp ? "" : "hidden"}" id="min-help-box">
              The number next to a mod is a minimum, set a little under your roll so similar items still match.
              If the roll is 10 or more, the minimum is 90% of the roll, rounded to a whole number.
              If the roll is from 2 to 9, the minimum is the roll minus 1.
              If the roll is under 2, the minimum stays the same as the roll.
              If a mod has two numbers, such as added damage, the overlay averages them first and then uses the same rule.
              You can edit any minimum before you search.
            </p>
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
                      <span class="mod-kind">${escapeHtml(mod.kind)}</span>
                      ${
                        mod.min != null
                          ? `<input class="min" data-min="${mod.index}" type="number" step="any" value="${mod.min}" />`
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
              <a href="#" id="trade-link">Open this search on the trade site</a>
            </div>
            ${
              results.listings.length === 0
                ? `<p class="muted">No listings returned.</p>`
                : `<table>
                    <thead><tr><th>Price</th><th>Currency</th><th>Seller</th><th></th></tr></thead>
                    <tbody>
                      ${results.listings
                        .map(
                          (listing, index) => `<tr>
                            <td>${listing.amount ?? "—"}</td>
                            <td>${escapeHtml(listing.currency_label)}</td>
                            <td>${escapeHtml(listing.seller)}</td>
                            <td><button class="eye" type="button" data-listing="${index}" title="Show this item's stats" aria-label="Show this item's stats">👁</button></td>
                          </tr>
                          ${
                            openListing === index
                              ? `<tr class="compare-row"><td colspan="4">${compareHtml(listing)}</td></tr>`
                              : ""
                          }`,
                        )
                        .join("")}
                    </tbody>
                  </table>`
            }
          </section>`
        : ""
    }

    <footer>
      Not affiliated with Grinding Gear Games. Personal price check only. English item text. No login.
    </footer>
  `;

  document.querySelector<HTMLSelectElement>("#league")?.addEventListener("change", (event) => {
    league = (event.target as HTMLSelectElement).value;
  });
  const paste = document.querySelector<HTMLTextAreaElement>("#paste");
  paste?.addEventListener("input", () => {
    pasteText = paste.value;
  });
  document.querySelector("#parse-paste")?.addEventListener("click", () => {
    pasteText = paste?.value ?? "";
    void parsePaste();
  });
  document.querySelector("#read-clip")?.addEventListener("click", () => {
    void readClipboard();
  });
  document.querySelector("#search")?.addEventListener("click", () => {
    void runSearch();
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
  document.querySelector("#trade-link")?.addEventListener("click", (event) => {
    event.preventDefault();
    if (results?.trade_url) {
      void openUrl(results.trade_url);
    }
  });
  document.querySelector("#min-help")?.addEventListener("click", () => {
    showMinHelp = !showMinHelp;
    render();
  });
  document.querySelectorAll<HTMLButtonElement>("button[data-listing]").forEach((button) => {
    button.addEventListener("click", () => {
      const index = Number(button.dataset.listing);
      openListing = openListing === index ? null : index;
      render();
    });
  });
}

function compareHtml(listing: ListingView): string {
  const yours = item
    ? item.mods.map((mod) => `<li>${escapeHtml(mod.text)}</li>`).join("")
    : "<li>No searched item.</li>";
  const theirs =
    listing.stats.length === 0
      ? "<li>No stats returned for this listing.</li>"
      : listing.stats
          .map((stat) => `<li><span class="mod-kind">${escapeHtml(stat.kind)}</span> ${escapeHtml(stat.text)}</li>`)
          .join("");
  return `
    <div class="compare">
      <div>
        <strong>Your item</strong>
        <div class="muted">${escapeHtml(item?.name ?? "")} ${escapeHtml(item?.base_type ?? "")}</div>
        <ul>${yours}</ul>
      </div>
      <div>
        <strong>This listing</strong>
        <div class="muted">${escapeHtml(listing.item_name)}${listing.item_level != null ? ` · Item Level ${listing.item_level}` : ""}</div>
        <ul>${theirs}</ul>
      </div>
    </div>
  `;
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

async function boot() {
  render();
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
