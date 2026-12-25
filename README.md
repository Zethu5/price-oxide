<h1 align="center">
  <img src="assets/app-icon.png" alt="" width="72" height="72"><br>
  <img src="assets/app-name.png" alt="Price Oxide" width="216" height="72">
</h1>

Price Oxide is a Windows price overlay and desktop reference for Path of Exile 2.

## Download and run

1. Download `price-oxide.exe` from [Releases](../../releases/latest).
2. Double-click `price-oxide.exe`. Settings opens and starts the overlay in the background.

Use 64-bit Windows 10 version 2004 or later. No installer or separate assets folder is necessary.

Select **Check for updates** at the bottom right of Settings. If a new version is available, select **Update now** in the same place. Price Oxide verifies the download before it closes and restarts.

Official releases also check at startup and every five minutes. You can install an update from the tray menu in an official release. Updating a local desktop build replaces that executable with the official release.

## App tabs

### Settings

Select your league and currency, set a minimum price, and choose what the overlay scans. Turn on **Scan automatically** to scan without pressing **Alt+F**.

Hover over an imprisoned monster to see a market price beside each recognized essence. The overlay shows **No price** when no quote is available.

![Settings tab showing price controls, scan options, and hotkeys](docs/screenshots/settings.png)

### Rumours

Compare community ratings for Island Rumours. Set personal ratings to use instead of community ratings.

![Rumours tab showing the community ratings table and personal rating controls](docs/screenshots/rumours.png)

### Runes

Look up Expedition runes, their effects, and their classes.

![Runes tab showing rune icons, effects, and color-coded classes](docs/screenshots/runes.png)

### Info

Check game support and overlay hotkeys. See what price labels such as `<` and `?` mean.

![Info tab showing game support, hotkeys, and price label meanings](docs/screenshots/info.png)

### Logs

Check recent app activity and errors, with the newest entries first.

![Logs tab showing recent activity from a sample session](docs/screenshots/logs.png)

## In game

- **Alt+F** toggles prices in your inventory, Ritual Favours, supported stash tabs, unique vendor offers, and Expedition remnants. It also shows Island Rumour ratings and possible loot above Trial of the Sekhemas cache titles.
- Currency prices appear in the center of each item slot. A `?` means the overlay cannot identify the variant or find its price.
- Use the fixed slots in the Orbs stash tab to price regular, Greater, and Perfect orbs with identical icons.
- Standard 12×12 keyboard stash tabs show prices for unique items that Price Oxide recognizes by their artwork.
- Enable **Stash and inventory** to scan **Corpse** and price recognized uniques in **Buy or Sell** and **War Spoils**.
- A `?` in the **Corpse** panel marks an item without a reliable price. Other equipment slots are not scanned.
- The unique catalog includes the [PoE2DB unique index](https://poe2db.tw/us/Unique_item) and [Conquerors of Wraeclast uniques](https://poe2db.tw/us/Conquerors_of_Wraeclast_uniques). Prices come from poe.ninja.
- Inventory prices apply to one item, not the full stack. A `?` can mark an icon shared by several items.
- **Ctrl+Shift+F10** checks the price of a waystone or tablet under the pointer. Use the standard tooltip size.
- In the Gem Stash tab, sort by **Gem Level**. The overlay prices uncut gems in the first row below each visible level heading.
- Use windowed or borderless mode. Expedition, Island Rumours, the Gem Stash tab, tooltip pricing, and Sekhemas cache captions require Windows **English (United States)** text recognition.
- Right-click the tray icon to refresh prices or exit.

## Publish a release

Each push to `main` builds the next patch version, for example `v1.0.4` after `v1.0.3`. A successful build publishes `price-oxide.exe` as the latest release.

Each release lists the commit titles since the previous version and links to the full changelog.

The workflow sets the Cargo version for the build without committing back to `main`. Reruns do not replace published releases.

[MIT license](LICENSE). Game art belongs to Grinding Gear Games.
