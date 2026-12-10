# poe2-price-oxide

Price Oxide is a Windows price overlay and desktop reference for Path of Exile 2.

## Download the Windows build

1. Open [Releases](../../releases/latest). Download the `price-oxide-windows-x64.zip` asset, not the source archive.
2. Extract the ZIP. Keep `assets` next to `price-oxide.exe`.
3. Open PowerShell in the extracted folder. Run this command and confirm that it returns `True`:

   ```powershell
   (Get-FileHash .\price-oxide.exe -Algorithm SHA256).Hash -eq ((Get-Content .\price-oxide.exe.sha256) -split ' ')[0]
   ```

The release also lists `price-oxide.exe.sha256` separately. This is the SHA-256 of the EXE, not the ZIP.

For development builds, open [Windows build](../../actions/workflows/windows-build.yml). Download `price-oxide-windows-x64` from a successful `main` run.

## Run the overlay

Use 64-bit Windows 10 version 2004 or later, Rust with the MSVC toolchain, and Visual Studio C++ Build Tools with the Windows SDK.

1. From this directory, run `cargo run --release --locked`. Wait for the console to report that prices loaded. Initial price loading takes about 30 seconds on a working connection.
2. Open Ritual → Favours, a special stash tab, an Expedition remnant list, or Island Rumours on the Atlas. Use windowed or borderless mode.
3. Press **Alt+F**. For Ritual, move the pointer outside the item grid. Press **Alt+F** again to turn prices off.

Ritual and stash prices show the value of one item. Expedition prices include the reward quantity. Prices use the selected currency. If that currency has no rate, prices use Divine Orbs. Green marks the highest visible Ritual or Expedition price. `?` means the app found the item but has no price. The app omits uncertain matches.

Expedition, Island Rumours, and tooltip pricing require Windows **English (United States)** text recognition. If it is not installed, Ritual and stash pricing still run. Island Rumour ratings come from [Gnejs PoE Tools](https://poe.gnejs.app/poe2/expedition/rumours).

Right-click the Windows notification-area icon to toggle the overlay, refresh prices, or exit. Press **Ctrl+C** in the console to exit without the icon.

The overlay saves the latest successful refresh time and price table in `%LOCALAPPDATA%\price-oxide\market-cache.json`. On startup, it reuses that table for the same league selection if it is less than five minutes old. It refreshes when the five minutes are up. Use **Refresh prices** in the tray to request a refresh sooner.

Select a league from the **League** dropdown in Settings. **Auto** selects the current softcore league, or Standard when no challenge league is active. To override this setting for one run, use `cargo run --release --locked -- --league "Standard"`. The app requests market data from poe.ninja and community ratings from Gnejs PoE Tools. An explicit trade price command sends the profile filters to pathofexile.com. The app does not send game screenshots or control the game.

## Settings

Double-click the desktop `price-oxide.exe` to open Settings. It starts the overlay in the background if needed. If Settings is already open, Price Oxide restores that window and requests focus. If Windows denies focus, Price Oxide requests a taskbar flash. If Settings is starting, a second launch waits up to two seconds for its window. Only one Settings window and one overlay can run at a time.

Use **Settings** for prices and scanning. Use **Rumours** for personal ratings and **Runes** for the rune reference. Each reference loads when you open its tab. Use **Info** to check game support and all overlay hotkeys.

If you have the old `%LOCALAPPDATA%\poe2-price-oxide` folder, exit Price Oxide before renaming it to `price-oxide`. Do not replace an existing `price-oxide` folder.

Changes to Settings and personal Rumour ratings save automatically in `%LOCALAPPDATA%\price-oxide\settings.json`. The running overlay reloads the saved settings. The status at the bottom of the window shows save errors. Settings uses the running overlay’s rates for the saved league. When `--league` is active, Settings names the override. The saved league takes effect after you restart without `--league`. Omitted JSON fields keep their defaults.

```json
{
  "league": null,
  "autoScan": false,
  "priceUnit": "ex",
  "priceFloor": 0,
  "ritual": true,
  "stash": true,
  "expedition": true,
  "rumours": true,
  "rumourRatings": {},
  "tradeOnline": false
}
```

Turn on **Scan automatically** to scan supported windows without pressing **Alt+F**. The **Prices in** dropdown lists currencies with rates for the selected league. `priceUnit` uses `"ex"`, `"chaos"`, `"div"`, or a currency name such as `"Orb of Alchemy"`.

**Hide prices below** uses the selected currency. A positive cutoff marks lower Ritual and stash prices with `<` and hides lower Expedition prices. The number stays the same when you switch currency. If the selected currency has no rate, prices use Divine Orbs and the cutoff uses its saved Divine equivalent. Choose a currency with a rate to edit the cutoff. Old `floorDivine` values still work until you enter a new cutoff.

Add entries such as `"Endless Cliffs": "A+"` to `rumourRatings` to override the community tier. The app keeps personal ratings local. Set `tradeOnline` to `true` to include online premium-stash offers in tooltip lookup.

## Activity logs

Open **Logs** in Settings to see app activity, newest first. The tab updates automatically while it is open.

Settings, the overlay, and command-line runs share `%LOCALAPPDATA%\price-oxide\activity.log`. Opening the overlay or Settings starts a fresh log if both are closed. This includes an overlay started with `--league NAME`. Overlapping launches share one log. Reopening Settings, checking prices, and running trade queries do not clear the active log. The app removes older entries as the file approaches 256 KiB. Entries include local time, severity, process ID, and source module. Older entries that end their timestamp with `Z` use UTC. The log excludes screenshots, trade payloads, and private settings. Repeated scan frames do not generate log entries. If the background writer cannot keep up, the app drops new log entries instead of blocking the interface. Logs shows how many entries Settings dropped in this session. On exit, the app waits up to 500 ms for pending writes, including the drop summary. Unsaved entries can be lost if the file stays locked. The app reports an incomplete flush to standard error when it is available. Logs shows a warning if the Settings window could not save activity. Earlier entries stay visible if the file can still be read.

## Price a waystone or tablet profile

1. Copy [examples/waystone.json](examples/waystone.json) or [examples/tablet.json](examples/tablet.json). Edit the filters in your copy.
2. Run `cargo run --release --locked -- --trade-query examples/waystone.json` to inspect the query without sending it. Use the path to your copy for a custom profile.
3. Run `cargo run --release --locked -- --trade-price examples/waystone.json` for a live estimate. Allow about 30 seconds for the price feed and trade lookup.

Profiles accept `and`, `or`, and `not` groups. Copy exact mod text from `assets/waystones/mods.json` or `assets/tablets/mods.json`. Set `kind` for a tablet profile. By default the lookup counts Instant Buyout offers. Add `--include-online` to include online premium-stash offers.

The command checks up to ten listings. If at least four have a known price, it uses the second cheapest. This command does not generate in-game stash search text.

## Price an item in-game

1. Hover over a waystone or tablet in the English game client. Use standard popup size and do not hold Shift or Ctrl.
2. Press and release **Ctrl+Shift+F10**. Keep the pointer over the item until the estimate appears on the tooltip.

The app sends one query with the values it can read, without using saved profiles. `…` means the request is in progress. `–` means no priced listing was found. `!` means the request failed. The app waits at least 12 seconds between lookups and pauses after errors.

## Build and check

- `cargo fmt --check` checks Rust formatting.
- `cargo clippy --locked --all-targets --all-features -- -D warnings` checks the Windows build and tests for lint warnings.
- `cargo test --release --locked` checks Ritual, stash, Expedition rewards, and Island Rumours with guide images. It also checks price conversion and unique variant selection.
- `cargo run --release --locked -- --prices` checks the live market feed without opening the overlay.
- `cargo build --release --locked` creates `target/release/price-oxide.exe`. This build starts the overlay by default.
- `cargo build --release --locked --features desktop-launcher` builds the desktop EXE at `target/release/price-oxide.exe`. Copy `assets/` next to the EXE.

### Windows delayed-dialog regression

Run this check on an interactive Windows desktop after changing overlay startup or error dialog handling. It is separate from `cargo test`.

1. Exit Price Oxide, including the tray overlay. Build the desktop EXE with `desktop-launcher`.
2. Install `pywin32` in your test Python environment: `python -m pip install pywin32`.
3. Run `python tests/windows/late_overlay_dialog.py` from the repository root. Pass an EXE path to test a different build.

The check opens a test error dialog 1.5 seconds after the overlay starts. It verifies that recovery closes the dialog and leaves the overlay running.

Run `python tests/windows/tray_menu.py` with the same setup to check that repeated tray events do not trap the menu.

## Port status

| Feature | Rust status |
|---|---|
| Ritual Favours | In-game display confirmed. Reroll tracking and tooltip recovery are not ported. |
| Special stash tabs | Templates for Orbs, Essence, Delirium, Breach, Ritual, Abyss, Expedition, Tablets, and Socketables. Only the Orbs screenshot has been verified. |
| Expedition remnants | Prices for visible English rewards. Rune chains, German OCR, and scroll tracking are not ported. |
| Island Rumours and trade | English ratings and personal tier overrides. Profile prices through the CLI. Manual English tooltip pricing with Ctrl+Shift+F10 at standard popup size. Island tracking, automatic tooltip pricing, and stash search text are not ported. |
| Desktop controls | Notification-area menu, settings window with live logs, automatic scan, price refresh, and manual toggle. Automatic startup and updates are not ported. |

The overlay reads visible desktop pixels. Keep the game in the foreground and unobstructed. Popups and greyed-out items can prevent or affect recognition.

See [LICENSE](LICENSE) for the MIT notice. Game art belongs to Grinding Gear Games.
