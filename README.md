# PoE2 Div Master

Personal Windows price-check overlay for Path of Exile 2. Hover an item, press a hotkey, tick the mods that matter, then search the official trade site for the cheapest listings.

This tool is **not affiliated with Grinding Gear Games**. It uses the trade website’s anonymous search endpoints, which are not a documented GGG API. GGG has not approved this tool.

## What it does

- One always-on-top window.
- Default hotkey **Alt+E**: send one Ctrl+C, read the clipboard once, parse English item text, and show the item. The hotkey is registered so it works while Path of Exile 2 is focused, and the game does not receive E.
- You tick the mods that matter, then press **Search**. Filter changes do not search by themselves.
- One anonymous search against `https://pathofexile2.com/api/trade/search/poe2/{league}`, then one fetch of up to 10 cheapest listings.
- Shows price, currency, and seller, plus a link to the same search on the trade site.
- Obeys `X-Rate-Limit-*` headers and `Retry-After`. Shows the wait. Does not retry 429 responses. Reuses an identical search for two minutes.
- Default league: **Conquerors of Wraeclast**. The league list is hardcoded because the new leagues endpoint requires login.

Out of scope: login, `POESESSID`, whisper, hideout travel, OCR, memory reading, injection, and any access to the game process.

## Windowed / borderless requirement

Path of Exile 2 must run in **Windowed** or **Windowed Fullscreen** (borderless). Exclusive fullscreen covers other windows, so the overlay cannot stay visible on top of the game.

Cloud gaming without clipboard forwarding will not work. The game copies the hovered item when it receives Ctrl+C.

## How to run

Needs Windows, Node.js 20+, and current stable Rust.

```powershell
npm install
npm run tauri dev
```

Build a Windows installer / executable:

```powershell
npm run tauri build
```

The overlay reads the clipboard once per hotkey. Restart the overlay after pulling this change so Alt+E is registered. You can also paste item text or use **Read clipboard once** if a copy fails.

## Tests

Parser, stat matching, query building, and rate-limit handling:

```powershell
npm test
```

## Rate limits

GGG does not publish fixed trade numbers. This app reads the limits from each response. Anonymous search is the tight budget. If the site says wait, the overlay shows the seconds and does not send another search. Other trade tools and the trade website in a browser share the same IP budget.
