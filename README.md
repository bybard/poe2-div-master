# Bards Div Master

Personal Windows price-check overlay for Path of Exile 2. Hover an item, press a hotkey, tick the mods that matter, then search the official trade site for the cheapest listings.

This tool is **not affiliated with Grinding Gear Games**. It uses the trade website’s anonymous search endpoints, which are not a documented GGG API. GGG has not approved this tool.

## What it does

- One always-on-top window.
- Default hotkey **Alt+E**: send one Ctrl+C, read the clipboard once, parse English item text, and show the item. The hotkey is registered so it works while Path of Exile 2 is focused, and the game does not receive E.
- You tick the mods that matter, then press **Search**. Filter changes do not search by themselves. Each numeric mod has a minimum and an optional maximum. An empty maximum means no maximum.
- One anonymous search against `https://pathofexile2.com/api/trade/search/poe2/{league}`, then fetches of up to 10 listings at a time from that same search. Next 10 loads later IDs without a new search. The trade site returns a limited ID list, often 50 and at most 100.
- Shows price, currency, seller, and how long the listing has been posted. Age comes from the trade fetch field `listing.indexed` and is shown as a short label such as `3h` or `2d`. If that timestamp is missing, the row says `No timestamp`. A control at the top of the results opens the entire current search on the trade site. **Open** on a listing opens that same search with the trade site’s Seller Account filter set to that listing’s account name. The trade site has no public single-listing page, so a seller with more than one matching listing can still show more than one result. Anonymous Seller Account searches are rejected as too complex until login; the overlay does not log in.
- After a copy, the item section shows the name, base, and the main totals that item actually has, such as armour, evasion, energy shield, ward, block, spirit, and weapon damage. A total appears only when the copied item has it.
- An eyeball button on each listing lines up every matched stat, including mods you did not tick. The same table also shows the main totals that item actually has, such as armour, evasion, energy shield, ward, block, spirit, and weapon damage. Copied totals come from the item text. Listing defence totals use the fetch `extended` values when present, because those match the in-game numbers; other listing totals come from item `properties`. A total is shown only when that side has it. When both sides have the number, the row uses the same relative comparison coloring as the mods. Ticked mods only set the search. Each matched roll is Close, Stronger, Weaker, Much stronger, or Much weaker from the relative gap. A lower roll is treated as better when that is the better outcome, such as reduced maximum Life. The compare table tints each of those rows with a faint matching background and keeps the match text. Total rows use a gold outline and a gap before the modifier rows so they stay distinct.
- Trade listings include mod tiers when the fetch payload has them. T1 is best. A copied item shows tiers only when the game text includes them.
- The window grows and shrinks with the visible content, including on first open.
- On launch, the overlay reads the latest GitHub release for `bybard/poe2-div-master`. If the API request fails, it falls back to the public releases page. If that release is newer than the running app, it shows a short notice with a download link and a Dismiss control. Dismiss hides the notice until the next launch. The next launch shows it again if a newer release is still available. A failed check or a current app shows nothing extra.
- After a search, the overlay shows a short match count. If more matches may exist beyond the returned IDs, it says another search or the trade site may be needed. If only one listing matches, it notes that one ask is not a typical price.
- Obeys `X-Rate-Limit-*` headers and `Retry-After`. The header shows a compact remaining search and fetch budget, and when a timeout is close. Loading the next listings spends fetch budget, not search budget. Does not retry 429 responses. Reuses an identical search for two minutes.
- The window is translucent so it is less distracting over the game.
- Default league: **Conquerors of Wraeclast**. The league list is hardcoded because the new leagues endpoint requires login.

Out of scope: login, `POESESSID`, whisper, hideout travel, OCR, memory reading, injection, and any access to the game process.

## Windowed / borderless requirement

Path of Exile 2 must run in **Windowed** or **Windowed Fullscreen** (borderless). Exclusive fullscreen covers other windows, so the overlay cannot stay visible on top of the game.

Cloud gaming without clipboard forwarding will not work. The game copies the hovered item when it receives Ctrl+C.

## How to run

Needs Windows, Node.js 20+, and current stable Rust. Keep Git in WSL if you like. Run the overlay from the Windows checkout.

First install:

```powershell
npm install
```

Window 1, start the Vite dev server and leave it running:

```powershell
make dev
```

Window 2, build the debug exe and start it:

```powershell
make run
```

Those commands do the same steps as:

```powershell
npm run dev
```

```powershell
cargo build --manifest-path src-tauri/Cargo.toml
src-tauri\target\debug\poe2-div-master.exe
```

The debug exe loads the Vite server at `http://localhost:1420`. Do not use `npm run tauri dev` for this debug overlay run.

Show every make command:

```powershell
make help
```

Build a Windows release executable without publishing:

```powershell
make build
```

That runs `npm run tauri build` and writes `src-tauri\target\release\poe2-div-master.exe`.

Publish a GitHub release from the Windows checkout. Needs `gh` logged in. This writes `VERSION` into `src-tauri\Cargo.toml` and `src-tauri\tauri.conf.json`, builds, copies the exe to `Bards-Div-Master.exe`, and creates release `v0.1.1`. The published exe reports that same version. It refuses if `VERSION` is missing or that release already exists. It does not commit the exe or the version file edits, and it does not replace an existing release. The version file changes stay in the working tree.

```powershell
make release VERSION=0.1.1
```

The overlay reads the clipboard once per hotkey. Restart the overlay after pulling this change so Alt+E is registered. Alt+E is the capture path.

On launch, the overlay checks the latest GitHub release. If the API request fails, it falls back to the public releases page. A newer release shows a short download notice with Dismiss. Dismiss hides the notice for this launch only. If the check fails or this build is current, the overlay shows nothing extra.

## Tests

Parser, stat matching, query building, and rate-limit handling:

```powershell
npm test
```

## Rate limits

GGG does not publish fixed trade numbers. This app reads the limits from each response. Anonymous search is the tight budget. If the site says wait, the overlay shows the seconds and does not send another search. Other trade tools and the trade website in a browser share the same IP budget.
