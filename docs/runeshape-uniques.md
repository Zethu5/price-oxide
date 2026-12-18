# Runeshape reward detection

[`recipes.tsv`](../src/remnant/recipes.tsv) lists all 324 recipe entries in [PoE2DB](https://poe2db.tw/us/Runeshape_Combinations), including entries that repeat a rune sequence at different area levels. The columns are reward type, reward name, quantity, area level, and rune sequence.

The overlay reads the reward text. It does not read the rune icons or use them to infer a gem level. Known rewards without a market price show `No price`. The price floor still hides prices below the configured minimum.

## Unique estimates

Price Oxide checks the current league price of each candidate in [`unique_items.rs`](../src/remnant/unique_items.rs). It uses the highest available price. Unique estimates do not count toward the gold highlight.

The PoE 2 1.0 catalog covers all 22 named equipment reward types. Jewellery uses the ring and amulet lists. One-hand and two-hand maces use separate lists. The catalog does not apply an area-level filter.

The game data does not identify the exact pool of named items for each recipe. The catalog treats listed equipment without a known special source as a world-drop candidate. An unlisted restriction can make an estimate too high. Price Oxide shows `No estimate` for Rare Unique Item and Very Rare Unique Item because their drop pools are not documented.

## Catalog sources

- [Runeshape recipe names](https://pathofexile2.th.gl/db/expedition) and [jewellery classes](https://www.poe2wiki.net/wiki/Equipment).
- [ExileDB 1.0 unique-item data](https://exiledb.com/raw/uniques.json) for names and recorded exclusive sources. Check [RePoE unique item art](https://repoe-fork.github.io/poe2/uniques.html) for mace handedness.
- [Conquerors of Wraeclast uniques](https://poe2db.tw/us/Conquerors_of_Wraeclast_uniques) and [1.0 release notes](https://poe2db.tw/us/Version_1.0.0) for new items without base data in ExileDB.
- [Item acquisition](https://www.poe2wiki.net/wiki/Drop-restricted_item) and the [disabled-item list](https://www.poe2wiki.net/wiki/List_of_drop-disabled_items) for documented restrictions.

Exclude boss and encounter drops, quest rewards, special crafting rewards, and unavailable items. ExileDB does not record every restriction. Check sources such as [The Bodach](https://www.poe2wiki.net/wiki/The_Bodach#Drops), [The Raven Trickster](https://www.poe2wiki.net/wiki/The_Raven_Trickster#Drops), [The Aberration](https://www.poe2wiki.net/wiki/The_Aberration#Drops), and [Runeforging](https://www.poe2wiki.net/wiki/Runeforging).
