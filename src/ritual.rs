use crate::assets;
use crate::{Result, anchor::Anchor};
use image::{GenericImageView, RgbImage, RgbaImage, imageops};
use serde::Deserialize;
use std::collections::BTreeMap;

const CELL: f32 = 70.18;
const COLUMNS: u32 = 12;
const RITUAL_ROWS: u32 = 10;
const INVENTORY_ROWS: u32 = 5;
const VENDOR_ROWS: u32 = 11;
const STASH_ROWS: u32 = 12;
const STASH_CELL: u32 = 70;
const W: usize = 16;
const H: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub(crate) fn overlaps(self, other: Self) -> bool {
        self.x < other.x + other.w
            && other.x < self.x + self.w
            && self.y < other.y + other.h
            && other.y < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Grid(u32, u32, u32);

impl Grid {
    fn slot(self, x: u32, y: u32, w: u32, h: u32) -> Rect {
        let at = |n| {
            if self.2 == STASH_ROWS {
                STASH_CELL * n
            } else {
                (CELL * n as f32).round() as u32
            }
        };
        Rect {
            x: self.0 + at(x),
            y: self.1 + at(y),
            w: at(x + w) - at(x),
            h: at(y + h) - at(y),
        }
    }

    pub fn bounds(self) -> Rect {
        self.slot(0, 0, COLUMNS, self.2)
    }
}

#[derive(Deserialize)]
struct Catalog {
    items: Vec<Item>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    id: String,
    name_en: String,
    kind: String,
    #[serde(default)]
    art: String,
    image: String,
    width: u32,
    height: u32,
}

impl Item {
    fn color_distinguishes_variants(&self) -> bool {
        self.kind == "currency"
            && (self.width, self.height) == (1, 1)
            && !self.name_en.starts_with("Uncut ")
            && !self.name_en.contains("Reliquary Key")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PricePosition {
    Middle,
    Top,
    BottomRight,
}

pub struct Match<'a> {
    pub name: &'a str,
    pub rect: Rect,
    pub ambiguous: bool,
    score: f32,
}

pub struct Reader {
    anchor: Anchor,
    inventory_corner: Anchor,
    vendor_title: Anchor,
    stash_corners: (Anchor, Anchor),
    item_socket: Anchor,
    item_corners: (Anchor, Anchor),
    deferred_corners: (Anchor, Anchor),
    socket_refs: BTreeMap<(u32, u32), Vec<Reference>>,
    corpse_title: (Anchor, Anchor),
    war_spoils_title: (Anchor, Anchor),
    items: Vec<Item>,
    refs: BTreeMap<(u32, u32), Vec<Reference>>,
    unique_refs: BTreeMap<(u32, u32), Vec<Reference>>,
    shared_slot: Vec<Reference>,
    tablet_refs: Vec<Reference>,
    deferred_badge: Anchor,
    deferred_refs: Vec<Reference>,
}

impl Reader {
    #[cfg(test)]
    pub(crate) fn test_fixture() -> &'static Self {
        static READER: std::sync::OnceLock<Reader> = std::sync::OnceLock::new();
        READER.get_or_init(|| Self::load().unwrap())
    }

    #[cfg(windows)]
    pub fn essence_names(&self) -> impl Iterator<Item = &str> {
        self.items
            .iter()
            .filter(|item| item.kind == "currency" && crate::essence::is_name(&item.name_en))
            .map(|item| item.name_en.as_str())
    }

    pub fn load() -> Result<Self> {
        let items =
            serde_json::from_slice::<Catalog>(assets::bytes("catalog/catalog.json")?)?.items;
        let anchor = Anchor::load("ui/favours-tribute-bar.png")?;
        let inventory_corner = Anchor::load("ui/inventory-grid-corner.png")?;
        let vendor_title = Anchor::load("ui/unique-vendor-title.png")?;
        let corpse_title = (
            Anchor::scaled("ui/corpse-title.png", 3)?,
            Anchor::load("ui/corpse-title.png")?,
        );

        let mut refs = BTreeMap::<_, Vec<_>>::new();
        let mut unique_refs = BTreeMap::<_, Vec<_>>::new();
        let mut socket_refs = BTreeMap::<_, Vec<_>>::new();
        let mut shared_slot = Vec::new();
        let mut tablet_refs = Vec::new();
        let mut deferred_refs = Vec::new();
        for (id, item) in items.iter().enumerate() {
            let (w, h) = (item.width, item.height);
            let grid_size = (1..=4).contains(&w) && (1..=4).contains(&h);
            let shared = matches!(
                item.name_en.as_str(),
                "Head of the King" | "Petition Splinter"
            );
            if !grid_size && !shared {
                continue;
            }
            let art = assets::image(&format!("catalog/{}", item.image))?.into_rgba8();
            if shared && let Some(reference) = Reference::new(id, &art, 2, 1, 1., (0., 0.)) {
                shared_slot.push(reference);
            }
            if !grid_size {
                continue;
            }
            let variants: &[(f32, f32, f32)] = if item.id.starts_with("Omen_") {
                &[
                    (1., 0., 0.),
                    (0.96, -0.025, 0.),
                    (0.96, -0.025, -0.025),
                    (0.78, 0., 0.),
                ]
            } else if item.id.starts_with("Diluted_Liquid_") {
                // The inventory renders these icons slightly smaller and off center.
                &[
                    (1., 0., 0.),
                    (0.98, -0.01, -0.01),
                    (0.98, 0., -0.016),
                    (0.78, 0., 0.),
                ]
            } else if item.kind == "currency" && w == 1 && h == 1 {
                &[(1., 0., 0.), (0.78, 0., 0.)]
            } else {
                &[(1., 0., 0.)]
            };
            for &(scale, dx, dy) in variants {
                if let Some(reference) = Reference::new(id, &art, w, h, scale, (dx, dy)) {
                    if item.kind == "unique" {
                        let (xs, y, rx, ry): (&[f32], _, _, _) = match (w, h) {
                            (2, 2) => (&[7.5], 10.5, 3.4, 5.1),
                            (2, 3) => (&[3.5, 11.5], 11., 3.8, 4.),
                            _ => (&[], 0., 1., 1.),
                        };
                        if !xs.is_empty()
                            && let Some(masked) = Reference::from_samples(
                                id,
                                reference
                                    .samples
                                    .iter()
                                    .copied()
                                    .filter(|(i, _)| {
                                        xs.iter().all(|x| {
                                            (((i % W) as f32 - x) / rx).powi(2)
                                                + (((i / W) as f32 - y) / ry).powi(2)
                                                > 1.
                                        })
                                    })
                                    .collect(),
                            )
                        {
                            socket_refs.entry((w, h)).or_default().push(masked);
                        }
                        unique_refs
                            .entry((w, h))
                            .or_default()
                            .push(reference.clone());
                    }
                    // The two-digit use count can cover the lower right of the tablet.
                    if (w, h) == (1, 1)
                        && item.art.contains("/PrecursorTablets/")
                        && let Some(tablet) = Reference::from_samples(
                            id,
                            reference
                                .samples
                                .iter()
                                .copied()
                                .filter(|(i, _)| i % W < 8 || i / W < 13)
                                .collect(),
                        )
                    {
                        tablet_refs.push(tablet);
                    }
                    // Deferred rewards have gray art, a bright border, and a badge over the art.
                    if (w, h) == (1, 1)
                        && let Some(deferred) = Reference::from_samples(
                            id,
                            reference
                                .samples
                                .iter()
                                .copied()
                                .filter(|(i, _)| {
                                    let (x, y) = (i % W, i / W);
                                    (2..14).contains(&x)
                                        && (3..21).contains(&y)
                                        && (x < 9 || y < 13)
                                })
                                .map(|(i, mut p)| {
                                    p.color = [0.; 3];
                                    (i, p)
                                })
                                .collect(),
                        )
                    {
                        deferred_refs.push(deferred);
                    }
                    refs.entry((w, h)).or_default().push(reference);
                }
            }
            // Ritual can show Kalandra's Touch mirrored.
            if item.id == "Kalandras_Touch"
                && let Some(reference) =
                    Reference::new(id, &imageops::flip_horizontal(&art), w, h, 1., (0., 0.))
            {
                refs.entry((w, h)).or_default().push(reference);
            }
            // The vendor can show larger 2-by-3 art to the right of center.
            if item.kind == "unique"
                && (w, h) == (2, 3)
                && let Some(reference) = Reference::new(id, &art, w, h, 1.06, (0.03, 0.))
            {
                unique_refs.entry((w, h)).or_default().push(reference);
            }
        }
        if refs.is_empty() {
            return Err("No Ritual item references".into());
        }
        Ok(Self {
            anchor,
            inventory_corner,
            vendor_title,
            stash_corners: (
                Anchor::load("ui/stash-grid-top-left.png")?,
                Anchor::load("ui/stash-grid-bottom-right.png")?,
            ),
            item_socket: Anchor::load("ui/item-socket.png")?,
            item_corners: (
                Anchor::load("ui/item-footprint-top-left.png")?,
                Anchor::load("ui/item-footprint-bottom-right.png")?,
            ),
            deferred_corners: (
                Anchor::load("ui/ritual-deferred-top-left.png")?,
                Anchor::load("ui/ritual-deferred-bottom-right.png")?,
            ),
            socket_refs,
            corpse_title,
            war_spoils_title: (
                Anchor::scaled("ui/war-spoils-title.png", 3)?,
                Anchor::load("ui/war-spoils-title.png")?,
            ),
            items,
            refs,
            unique_refs,
            shared_slot,
            tablet_refs,
            deferred_badge: Anchor::load("ui/ritual-deferred-badge.png")?,
            deferred_refs,
        })
    }

    // Use the tribute bar artwork rather than text so both game languages can match it.
    pub fn locate(&self, frame: &RgbImage) -> Option<Grid> {
        let mut best = (0.70, None);
        for (top, dx, dy) in [(356, 30, 705), (411, 31, 706)] {
            let edge = Grid(0, 0, RITUAL_ROWS).bounds().w;
            let Some(right) = frame.width().checked_sub(edge) else {
                continue;
            };
            if let Some((x, y, score)) = self.anchor.find(
                frame,
                dx..=right + dx,
                top + dy - 16..=top + dy + 16,
                best.0,
            ) {
                best = (score, Some(Grid(x - dx, y - dy, RITUAL_ROWS)));
            }
        }
        best.1
    }

    pub fn locate_inventory(&self, frame: &RgbImage) -> Option<Grid> {
        // shortcut: Scan the right-side layout. Add anchors for other layouts when fixtures exist.
        let (dx, dy) = (810, 35);
        let bounds = Grid(0, 0, INVENTORY_ROWS).bounds();
        let (x, y, _) = self.inventory_corner.find(
            frame,
            dx.max(frame.width().saturating_sub(100))..=frame.width().checked_sub(52)?,
            700..=frame.height().checked_sub(dy + bounds.h)?,
            0.83,
        )?;
        Some(Grid(x - dx, y + dy, INVENTORY_ROWS))
    }

    pub fn locate_unique_vendor(&self, frame: &RgbImage) -> Option<Grid> {
        // shortcut: Match the English title. Add templates when localized fixtures are available.
        let (dx, dy) = (317, 109);
        let bounds = Grid(0, 0, VENDOR_ROWS).bounds();
        let (x, y, _) = self.vendor_title.find(
            frame,
            dx..=frame.width().checked_sub(bounds.w)? + dx,
            0..=frame.height().checked_sub(dy + bounds.h)?,
            0.88,
        )?;
        Some(Grid(x - dx, y + dy, VENDOR_ROWS))
    }

    pub fn locate_stash_grid(&self, frame: &RgbImage) -> Option<Grid> {
        // shortcut: Use the standard keyboard stash position. Add other layouts when fixtures exist.
        let (top, bottom) = &self.stash_corners;
        let mut best = (0.85, None);
        top.visit(frame, 0..=120, 110..=300, |x, y, score| {
            if score > best.0
                && bottom
                    .find(frame, x + 845..=x + 849, y + 850..=y + 854, 0.88)
                    .is_some()
            {
                best = (score, Some(Grid(x + 12, y + 12, STASH_ROWS)));
            }
        });
        best.1
    }

    pub fn locate_war_spoils(&self, frame: &RgbImage) -> Option<Grid> {
        // shortcut: Match the English title and standard grid until other fixtures are available.
        let (dx, dy) = (350, 56);
        let bounds = Grid(0, 0, STASH_ROWS).bounds();
        let (x, y) = locate_title(
            frame,
            &self.war_spoils_title,
            dx..=frame.width().checked_sub(bounds.w)? + dx,
            0..=frame.height().checked_sub(bounds.h + dy)?,
        )?;
        Some(Grid(x - dx, y + dy, STASH_ROWS))
    }

    pub fn scan_corpse(&self, frame: &RgbImage) -> Option<(Rect, Vec<(Rect, Option<&str>)>)> {
        // shortcut: Use the English title and standard layout until other fixtures are available.
        let (dx, dy, w, h) = (290, 17, 714, 550);
        let (x, y) = locate_title(
            frame,
            &self.corpse_title,
            dx..=frame.width().checked_sub(w)? + dx,
            dy..=frame.height().checked_sub(h)? + dy,
        )?;
        let bounds = Rect {
            x: x - dx,
            y: y - dy,
            w,
            h,
        };
        let mut items = Vec::new();
        let weapons = &[(1, 2), (1, 3), (1, 4), (2, 2), (2, 3), (2, 4)][..];
        for (x, y, w, h, sizes) in [
            (20, 106, 142, 282, weapons),
            (572, 106, 142, 282, weapons),
            (298, 91, 139, 140, &[(2, 2)]),
            (298, 247, 139, 209, &[(2, 3)]),
            (124, 405, 138, 140, &[(2, 2)]),
            (470, 404, 139, 140, &[(2, 2)]),
            (297, 474, 139, 71, &[(2, 1)]),
            (193, 317, 71, 70, &[(1, 1)]),
            (469, 317, 70, 70, &[(1, 1)]),
            (469, 230, 70, 71, &[(1, 1)]),
        ] {
            let rect = Rect {
                x: bounds.x + x,
                y: bounds.y + y,
                w,
                h,
            };
            let ground = imageops::crop_imm(frame, rect.x + 6, rect.y + 6, w - 12, h - 12)
                .pixels()
                .filter(|(_, _, pixel)| item_ground(pixel.0))
                .count();
            if ground * 5 < ((w - 12) * (h - 12)) as usize {
                continue;
            }
            let mut matches = sizes.iter().filter_map(|&(iw, ih)| {
                let (aw, ah) = (
                    (CELL * iw as f32).round() as u32,
                    (CELL * ih as f32).round() as u32,
                );
                let art = Rect {
                    x: rect.x + w / 2 - aw / 2,
                    y: rect.y + h / 2 - ah / 2,
                    w: aw,
                    h: ah,
                };
                self.match_art(
                    frame,
                    art,
                    self.unique_refs.get(&(iw, ih))?,
                    &[],
                    (0.75, 0.10),
                    true,
                )
            });
            let name = matches
                .next()
                .filter(|m| !m.ambiguous && matches.next().is_none())
                .map(|m| m.name);
            items.push((rect, name));
        }
        Some((bounds, items))
    }

    fn has_deferred_badge(&self, frame: &RgbImage, rect: Rect) -> bool {
        self.deferred_badge
            .find(
                frame,
                rect.x + 40..=rect.x + 46,
                rect.y + 39..=rect.y + 45,
                0.90,
            )
            .is_some()
    }

    #[cfg(windows)]
    pub fn hovered_reward(
        &self,
        frame: &RgbImage,
        grid: Grid,
        pointer: Rect,
        ocr: &crate::ocr::Ocr,
    ) -> Option<(Rect, &str)> {
        let slot = (0..RITUAL_ROWS)
            .flat_map(|y| (0..COLUMNS).map(move |x| grid.slot(x, y, 1, 1)))
            .find(|slot| slot.overlaps(pointer))?;
        if !occupied(frame, slot) || slot.y < 70 {
            return None;
        }
        // shortcut: Read the tooltip above the reward. Add other positions when captures show them.
        let x = slot.x.saturating_sub(700);
        let y = slot.y.saturating_sub(800);
        let right = (slot.x + 770).min(frame.width());
        let crop = imageops::crop_imm(frame, x, y, right - x, slot.y - y).to_image();
        let mut lines = ocr.read(&crop).ok()?;
        for line in &mut lines {
            line.left += x as f32;
            line.right += x as f32;
            line.y += y as f32;
        }
        self.reward_from_tooltip(&lines, grid, pointer)
    }

    #[cfg(windows)]
    fn reward_from_tooltip(
        &self,
        lines: &[crate::ocr::Line],
        grid: Grid,
        pointer: Rect,
    ) -> Option<(Rect, &str)> {
        let mut found = None;
        for title in lines {
            let name = title.text.trim().replace('’', "'");
            let center = (title.left + title.right) * 0.5;
            for item in self
                .items
                .iter()
                .filter(|item| item.name_en.eq_ignore_ascii_case(&name))
            {
                let (w, h) = (item.width, item.height);
                if !(1..=COLUMNS).contains(&w) || !(1..=RITUAL_ROWS).contains(&h) {
                    continue;
                }
                for rect in (0..=RITUAL_ROWS - h)
                    .flat_map(|y| (0..=COLUMNS - w).map(move |x| grid.slot(x, y, w, h)))
                    .filter(|rect| rect.overlaps(pointer))
                {
                    // The title is centered above the reward. Its Tribute cost ends near the top edge.
                    if (rect.x as f32 + rect.w as f32 * 0.5 - center).abs() > 25.
                        || !lines.iter().any(|cost| {
                            let gap = rect.y as f32 - cost.y;
                            title.y < cost.y
                                && (0. ..=65.).contains(&gap)
                                && cost.text.to_ascii_lowercase().contains("tribute")
                                && cost.text.bytes().any(|b| b.is_ascii_digit())
                        })
                    {
                        continue;
                    }
                    let candidate = (rect, item.name_en.as_str());
                    if found.is_some() && found != Some(candidate) {
                        return None;
                    }
                    found = Some(candidate);
                }
            }
        }
        found
    }

    pub fn scan(&self, frame: &RgbImage, grid: Grid) -> Vec<Match<'_>> {
        let rows = grid.2;
        let bounds = grid.bounds();
        let refs_by_size = if matches!(rows, VENDOR_ROWS | STASH_ROWS) {
            &self.unique_refs
        } else {
            &self.refs
        };
        let occupied: [[bool; COLUMNS as usize]; STASH_ROWS as usize] = std::array::from_fn(|y| {
            std::array::from_fn(|x| {
                y < rows as usize && occupied(frame, grid.slot(x as u32, y as u32, 1, 1))
            })
        });
        let mut footprints = self.marked_footprints(frame, grid, refs_by_size, &occupied);
        let uncontested: Vec<_> = footprints
            .iter()
            .copied()
            .filter(|&(item, _)| {
                !footprints
                    .iter()
                    .any(|&(other, _)| item != other && item.overlaps(other))
            })
            .collect();
        let mut proposals = Vec::new();
        for y in 0..rows {
            for x in 0..COLUMNS {
                for (&(w, h), refs) in refs_by_size {
                    if (rows == RITUAL_ROWS && w > 2)
                        || x + w > COLUMNS
                        || y + h > rows
                        || !(y..y + h).all(|r| (x..x + w).all(|c| occupied[r as usize][c as usize]))
                    {
                        continue;
                    }
                    let rect = grid.slot(x, y, w, h);
                    if uncontested
                        .iter()
                        .any(|&(item, _)| item != rect && item.overlaps(rect))
                    {
                        continue;
                    }
                    if rows == VENDOR_ROWS
                        && (!vendor_corner(frame, rect.x, rect.y, 40)
                            || !vendor_corner(
                                frame,
                                rect.x + rect.w - 12,
                                rect.y + rect.h - 12,
                                24,
                            ))
                    {
                        continue;
                    }
                    let thresholds = if rows == STASH_ROWS {
                        (0.82, 0.10)
                    } else if w * h == 1 {
                        match rows {
                            INVENTORY_ROWS => (0.75, 0.05),
                            // Weak Ritual matches can be parts of larger items.
                            RITUAL_ROWS => (0.71, 0.04),
                            _ => (0.50, 0.04),
                        }
                    } else if uncontested.contains(&(rect, true)) {
                        // Gray art makes variants harder to separate. Require a strong full-item match.
                        (0.92, 0.035)
                    } else if rows == RITUAL_ROWS {
                        // Dim Ritual art can score below 0.75 and still have a clear match.
                        (0.65, 0.10)
                    } else {
                        (0.75, 0.10)
                    };
                    let deferred = rows == RITUAL_ROWS
                        && (w, h) == (1, 1)
                        && self.has_deferred_badge(frame, rect);
                    let (refs, thresholds) = if deferred {
                        (self.deferred_refs.as_slice(), (0.84, 0.055))
                    } else {
                        (refs.as_slice(), thresholds)
                    };
                    let mut item =
                        self.match_art(frame, rect, refs, &[], thresholds, rows != RITUAL_ROWS);
                    if matches!(rows, INVENTORY_ROWS | STASH_ROWS)
                        && item.is_none()
                        && let Some(refs) = self.socket_refs.get(&(w, h))
                    {
                        // Ignore the covered art only when all sockets in the layout are visible.
                        let (xs, y, min): (&[u32], _, _) = if h == 2 {
                            (&[48], 43, 0.88)
                        } else {
                            (&[12, 82], 77, 0.67)
                        };
                        if xs.iter().all(|&x| {
                            self.item_socket
                                .find(
                                    frame,
                                    rect.x + x - 2..=rect.x + x + 2,
                                    rect.y + y - 2..=rect.y + y + 2,
                                    min,
                                )
                                .is_some()
                        }) {
                            item = self.match_art(frame, rect, refs, &[], thresholds, true);
                        }
                    }
                    if let Some(item) = item
                        && (rows != INVENTORY_ROWS
                            || footprints.contains(&(rect, false))
                            || !art_crosses_edge(frame, rect, bounds))
                    {
                        proposals.push(item);
                    }
                }
            }
        }
        proposals.sort_by(|a, b| b.score.total_cmp(&a.score));
        // Use the strongest full art match to resolve corners paired across adjacent items.
        for item in &proposals {
            if footprints.iter().any(|&(rect, _)| rect == item.rect) {
                footprints.retain(|&(rect, _)| rect == item.rect || !rect.overlaps(item.rect));
            }
        }
        // shortcut: Greedy selection can miss overlapping matches. Port the partitioner if fixtures show this problem.
        let mut found: Vec<Match<'_>> = Vec::new();
        for item in proposals {
            if footprints
                .iter()
                .all(|&(rect, _)| rect == item.rect || !rect.overlaps(item.rect))
                && found.iter().all(|other| !item.rect.overlaps(other.rect))
            {
                found.push(item);
            }
        }
        found
    }

    fn marked_footprints(
        &self,
        frame: &RgbImage,
        grid: Grid,
        refs: &BTreeMap<(u32, u32), Vec<Reference>>,
        occupied: &[[bool; COLUMNS as usize]; STASH_ROWS as usize],
    ) -> Vec<(Rect, bool)> {
        let mut corners = Vec::new();
        for y in 0..grid.2 {
            for x in 0..COLUMNS {
                if !occupied[y as usize][x as usize] {
                    continue;
                }
                let slot = grid.slot(x, y, 1, 1);
                let near = |anchor: &Anchor, x: u32, y: u32| {
                    anchor
                        .find(
                            frame,
                            x.saturating_sub(2)..=x + 2,
                            y.saturating_sub(2)..=y + 2,
                            0.9,
                        )
                        .is_some()
                };
                for (deferred, (top, bottom)) in
                    [(false, &self.item_corners), (true, &self.deferred_corners)]
                {
                    if deferred && grid.2 != RITUAL_ROWS {
                        continue;
                    }
                    let top = near(top, slot.x, slot.y);
                    let bottom = near(bottom, slot.x + slot.w - 20, slot.y + slot.h - 20);
                    if top || bottom {
                        corners.push((x, y, top, bottom, deferred));
                    }
                }
            }
        }
        let mut footprints = Vec::new();
        for &(x, y, _, _, deferred) in corners.iter().filter(|corner| corner.2) {
            for &(w, h) in refs.keys() {
                if w * h == 1
                    || x + w > COLUMNS
                    || y + h > grid.2
                    || !(y..y + h).all(|r| (x..x + w).all(|c| occupied[r as usize][c as usize]))
                {
                    continue;
                }
                // Do not pair corners from separate items.
                let (right, bottom) = (x + w - 1, y + h - 1);
                if corners.contains(&(right, bottom, false, true, deferred))
                    && corners.iter().all(|&(cx, cy, ..)| {
                        (cx, cy) == (x, y)
                            || (cx, cy) == (right, bottom)
                            || cx < x
                            || cx > right
                            || cy < y
                            || cy > bottom
                    })
                {
                    footprints.push((grid.slot(x, y, w, h), deferred));
                }
            }
        }
        footprints
    }

    pub fn price_position(&self, name: &str) -> PricePosition {
        if self
            .items
            .iter()
            .any(|item| item.name_en == name && item.kind == "currency")
        {
            PricePosition::Middle
        } else if self
            .items
            .iter()
            .any(|item| item.name_en == name && item.art.contains("/PrecursorTablets/"))
        {
            PricePosition::Top
        } else {
            PricePosition::BottomRight
        }
    }

    pub fn tablet(&self, frame: &RgbImage, rect: Rect) -> Option<&str> {
        if !occupied(frame, rect) {
            return None;
        }
        self.match_art(frame, rect, &self.tablet_refs, &[], (0.75, 0.05), false)
            .map(|item| item.name)
    }

    pub fn stash_item(
        &self,
        frame: &RgbImage,
        rect: Rect,
        alternatives: &[String],
    ) -> Option<&str> {
        let size = (
            (rect.w as f32 / CELL).round() as u32,
            (rect.h as f32 / CELL).round() as u32,
        );
        let refs = if size == (2, 1) && !alternatives.is_empty() {
            &self.shared_slot
        } else {
            self.refs.get(&size)?
        };
        self.match_art(frame, rect, refs, alternatives, (0.68, 0.07), true)
            .filter(|item| !item.ambiguous)
            .map(|item| item.name)
    }

    fn match_art(
        &self,
        frame: &RgbImage,
        rect: Rect,
        refs: &[Reference],
        alternatives: &[String],
        (min, lead): (f32, f32),
        group_shared_art: bool,
    ) -> Option<Match<'_>> {
        let crop = imageops::crop_imm(frame, rect.x, rect.y, rect.w, rect.h).to_image();
        let seen = describe(&imageops::resize(
            &crop,
            W as u32,
            H as u32,
            imageops::FilterType::Triangle,
        ));
        let mut best = (0., usize::MAX);
        let mut next = best;
        let same = |a: usize, b: usize| {
            a == b
                || self
                    .items
                    .get(a)
                    .zip(self.items.get(b))
                    .is_some_and(|(a, b)| {
                        a.name_en == b.name_en
                            || a.image == b.image
                                && (group_shared_art
                                    || a.kind == "currency"
                                        && b.kind == "currency"
                                        && (a.width, a.height) == (1, 1))
                    })
        };
        for reference in refs {
            if !alternatives.is_empty() && !alternatives.contains(&self.items[reference.id].name_en)
            {
                continue;
            }
            let item = &self.items[reference.id];
            // Keep the original color weight in Ritual, where item art can appear dim.
            let more_color_weight = group_shared_art && item.color_distinguishes_variants();
            let scored = (reference.score(&seen, more_color_weight), reference.id);
            if scored.0 > best.0 {
                if !same(best.1, scored.1) {
                    next = best;
                }
                best = scored;
            } else if !same(best.1, scored.1) && scored.0 > next.0 {
                next = scored;
            }
        }
        let lead = if group_shared_art
            && best.0 >= 0.91
            && self.items[best.1].color_distinguishes_variants()
        {
            lead.min(0.02)
        } else {
            lead
        };
        (best.0 >= min && best.0 - next.0 >= lead).then(|| Match {
            name: &self.items[best.1].name_en,
            rect,
            ambiguous: refs.iter().any(|r| {
                let other = &self.items[r.id];
                same(r.id, best.1)
                    && other.name_en != self.items[best.1].name_en
                    && (alternatives.is_empty() || alternatives.contains(&other.name_en))
            }),
            score: best.0,
        })
    }
}

fn locate_title(
    frame: &RgbImage,
    (coarse, exact): &(Anchor, Anchor),
    x_range: std::ops::RangeInclusive<u32>,
    y_range: std::ops::RangeInclusive<u32>,
) -> Option<(u32, u32)> {
    // Filter before decimation so the title does not depend on screen position modulo three.
    let small = imageops::resize(
        frame,
        frame.width().div_ceil(3),
        frame.height().div_ceil(3),
        imageops::FilterType::Triangle,
    );
    let refine = |n: u32, range: &std::ops::RangeInclusive<u32>| {
        (*range.start()).max((3 * n).saturating_sub(2))..=(*range.end()).min(3 * n + 2)
    };
    let mut best = (0.90, None);
    coarse.visit(
        &small,
        x_range.start() / 3..=x_range.end().div_ceil(3),
        y_range.start() / 3..=y_range.end().div_ceil(3),
        |x, y, score| {
            if score >= 0.65
                && let Some((x, y, score)) =
                    exact.find(frame, refine(x, &x_range), refine(y, &y_range), best.0)
            {
                best = (score, Some((x, y)));
            }
        },
    );
    best.1
}

pub(crate) fn item_ground([red, green, blue]: [u8; 3]) -> bool {
    let [red, green, blue] = [red, green, blue].map(f32::from);
    blue > 1.3 * red + 4. && blue > 1.15 * green + 3.
        || red > 1.3 * green.max(blue) + 4.
        || green > 1.3 * red.max(blue) + 4.
}

fn vendor_corner(frame: &RgbImage, x: u32, y: u32, minimum: usize) -> bool {
    imageops::crop_imm(frame, x, y, 12, 12)
        .pixels()
        .filter(|(_, _, pixel)| {
            let [r, g, b] = pixel.0.map(u16::from);
            r > 90 && 4 * r > 5 * g && 20 * g > 27 * b
        })
        .count()
        >= minimum
}

fn art_crosses_edge(frame: &RgbImage, r: Rect, bounds: Rect) -> bool {
    // Sample beside the grid line to exclude it.
    // shortcut: This check needs bright art. Use an item boundary detector if dark art causes false matches.
    [
        (r.x, r.y, r.h, true, r.x > bounds.x),
        (r.x + r.w, r.y, r.h, true, r.x + r.w < bounds.x + bounds.w),
        (r.y, r.x, r.w, false, r.y > bounds.y),
        (r.y + r.h, r.x, r.w, false, r.y + r.h < bounds.y + bounds.h),
    ]
    .into_iter()
    .any(|(edge, start, len, vertical, inner)| {
        inner
            && (edge - 1..=edge + 1).any(|edge| {
                (start + 6..start + len - 6)
                    .filter(|&along| {
                        [edge - 4, edge + 4].into_iter().all(|across| {
                            let (x, y) = if vertical {
                                (across, along)
                            } else {
                                (along, across)
                            };
                            frame[(x, y)].0.iter().all(|&channel| channel >= 30)
                        })
                    })
                    .take(12)
                    .count()
                    == 12
            })
    })
}

fn occupied(frame: &RgbImage, r: Rect) -> bool {
    let (mut ground, mut bright, mut count) = (0, 0, 0);
    for y in (r.y + 6..r.y + r.h - 8).step_by(2) {
        for x in (r.x + 6..r.x + r.w - 8).step_by(2) {
            let pixel = frame[(x, y)].0;
            ground += item_ground(pixel) as u32;
            bright += (*pixel.iter().max().unwrap() > 65) as u32;
            count += 1;
        }
    }
    ground * 100 > count * 14 || bright * 100 > count * 8
}

#[derive(Clone, Copy, Default)]
struct Pixel {
    gray: f32,
    edge: f32,
    color: [f32; 3],
}

fn describe(img: &RgbImage) -> [Pixel; W * H] {
    let mut pixels = [Pixel::default(); W * H];
    for (p, rgb) in pixels.iter_mut().zip(img.pixels()) {
        let [r, g, b] = rgb.0.map(f32::from);
        p.gray = 0.299 * r + 0.587 * g + 0.114 * b;
        let sum = r + g + b;
        if sum >= 100. {
            p.color = [r / sum, g / sum, b / sum];
        }
    }
    for y in 1..H - 1 {
        for x in 1..W - 1 {
            let g = |dx: isize, dy: isize| {
                pixels[y.wrapping_add_signed(dy) * W + x.wrapping_add_signed(dx)].gray
            };
            let dx = g(1, -1) + 2. * g(1, 0) + g(1, 1) - g(-1, -1) - 2. * g(-1, 0) - g(-1, 1);
            let dy = g(-1, 1) + 2. * g(0, 1) + g(1, 1) - g(-1, -1) - 2. * g(0, -1) - g(1, -1);
            pixels[y * W + x].edge = dx.abs() + dy.abs();
        }
    }
    pixels
}

#[derive(Clone)]
struct Reference {
    id: usize,
    samples: Vec<(usize, Pixel)>,
    norm: [f32; 2],
}

impl Reference {
    fn new(
        id: usize,
        art: &RgbaImage,
        w: u32,
        h: u32,
        scale: f32,
        shift: (f32, f32),
    ) -> Option<Self> {
        let (aw, ah) = art.dimensions();
        let slot = w as f32 / h as f32;
        let aspect = aw as f32 / ah as f32;
        let (cw, ch) = if aspect < slot * 0.9 {
            ((ah as f32 * slot).round() as u32, ah)
        } else if aspect > slot * 1.1 {
            (aw, (aw as f32 / slot).round() as u32)
        } else {
            (aw, ah)
        };
        let mut canvas = RgbaImage::new(cw, ch);
        let art = imageops::resize(
            art,
            (aw as f32 * scale).round().max(1.) as u32,
            (ah as f32 * scale).round().max(1.) as u32,
            imageops::FilterType::Triangle,
        );
        let x = ((cw as f32 - art.width() as f32) / 2. + shift.0 * cw as f32).round() as i64;
        let y = ((ch as f32 - art.height() as f32) / 2. + shift.1 * ch as f32).round() as i64;
        imageops::overlay(&mut canvas, &art, x, y);
        let rgba = imageops::resize(&canvas, W as u32, H as u32, imageops::FilterType::Triangle);
        let rgb = RgbImage::from_fn(W as u32, H as u32, |x, y| {
            let [r, g, b, a] = rgba[(x, y)].0;
            image::Rgb([r, g, b].map(|c| (u16::from(c) * u16::from(a) / 255) as u8))
        });
        let pixels = describe(&rgb);
        let mut samples = Vec::new();
        for y in 1..H - 1 {
            for x in 1..W - 1 {
                if w * h == 1 && ((x < 5 && y < 8) || (x > 10 && y > 15)) {
                    continue;
                }
                if rgba[(x as u32, y as u32)][3] > 80 {
                    samples.push((y * W + x, pixels[y * W + x]));
                }
            }
        }
        Self::from_samples(id, samples)
    }

    fn from_samples(id: usize, mut samples: Vec<(usize, Pixel)>) -> Option<Self> {
        if samples.len() < 12 {
            return None;
        }
        let n = samples.len() as f32;
        let gray = samples.iter().map(|p| p.1.gray).sum::<f32>() / n;
        let edge = samples.iter().map(|p| p.1.edge).sum::<f32>() / n;
        let mut norm = [0., 0.];
        for (_, p) in &mut samples {
            p.gray -= gray;
            p.edge -= edge;
            norm[0] += p.gray * p.gray;
            norm[1] += p.edge * p.edge;
        }
        Some(Self { id, samples, norm })
    }

    fn score(&self, seen: &[Pixel; W * H], more_color_weight: bool) -> f32 {
        // Single precision can give flat crops an invalid correlation above one.
        let (mut sum, mut sq, mut dot) = ([0.; 2], [0.; 2], [0.; 2]);
        let (mut distance, mut saturation, mut colors) = (0., 0., 0.);
        for &(i, b) in &self.samples {
            let a = seen[i];
            let gray = f64::from(a.gray);
            let edge = f64::from(a.edge);
            sum[0] += gray;
            sum[1] += edge;
            sq[0] += gray * gray;
            sq[1] += edge * edge;
            dot[0] += gray * f64::from(b.gray);
            dot[1] += edge * f64::from(b.edge);
            if a.color[0] > 0. && b.color[0] > 0. {
                let [r, g, blue] = a.color;
                saturation += r.max(g).max(blue) - r.min(g).min(blue);
                distance +=
                    (r - b.color[0]).abs() + (g - b.color[1]).abs() + (blue - b.color[2]).abs();
                colors += 1.;
            }
        }
        let n = self.samples.len() as f64;
        let corr = |i: usize| {
            (dot[i]
                / (f64::from(self.norm[i]) * (sq[i] - sum[i] * sum[i] / n))
                    .max(1.)
                    .sqrt()) as f32
        };
        let penalty = if colors > 6. && more_color_weight {
            1.25 * distance / colors
        } else if colors > 6. && saturation / colors > 0.10 {
            0.45 * distance / colors
        } else {
            0.
        };
        0.70 * corr(0) + 0.30 * corr(1) - penalty
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_currency_catalog_art() {
        let reader = Reader::test_fixture();
        let grid = Grid(0, 0, INVENTORY_ROWS);
        let mut failures = Vec::new();
        let mut counts = [0; 3];
        for item in reader.items.iter().filter(|item| item.kind == "currency") {
            let rect = grid.slot(0, 0, item.width, item.height);
            let art = assets::image(&format!("catalog/{}", item.image))
                .unwrap()
                .into_rgba8();
            let scale = (f64::from(rect.w) / f64::from(art.width()))
                .min(f64::from(rect.h) / f64::from(art.height()));
            let art = imageops::resize(
                &art,
                (f64::from(art.width()) * scale).round() as u32,
                (f64::from(art.height()) * scale).round() as u32,
                imageops::FilterType::Triangle,
            );
            let mut cell = RgbaImage::from_pixel(rect.w, rect.h, image::Rgba([5, 5, 25, 255]));
            imageops::overlay(
                &mut cell,
                &art,
                i64::from((rect.w - art.width()) / 2),
                i64::from((rect.h - art.height()) / 2),
            );
            let frame = image::DynamicImage::ImageRgba8(cell).into_rgb8();
            let refs = &reader.refs[&(item.width, item.height)];
            let shared = refs.iter().any(|r| {
                let other = &reader.items[r.id];
                other.image == item.image && other.name_en != item.name_en
            });
            let thresholds = if (item.width, item.height) == (1, 1) {
                (0.75, 0.05)
            } else {
                (0.75, 0.10)
            };
            let found = reader.match_art(&frame, rect, refs, &[], thresholds, true);
            match found {
                Some(found)
                    if shared
                        && found.ambiguous
                        && reader.items.iter().any(|other| {
                            other.name_en == found.name && other.image == item.image
                        }) =>
                {
                    counts[1] += 1
                }
                Some(found) if !shared && !found.ambiguous && found.name == item.name_en => {
                    counts[0] += 1;
                }
                // These keys have nearly identical icons. Do not price an uncertain match.
                None if item.name_en.contains("Reliquary Key") => counts[2] += 1,
                found => failures.push((&item.name_en, found.map(|m| m.name))),
            }
            assert!(occupied(&frame, grid.slot(0, 0, 1, 1)), "{}", item.name_en);
            assert_eq!(reader.price_position(&item.name_en), PricePosition::Middle);
        }
        assert!(failures.is_empty(), "{failures:#?}");
        assert_eq!(counts, [633, 143, 13]);
    }

    #[test]
    fn recognizes_all_catalogued_tablets_in_stash_cells() {
        let reader = Reader::test_fixture();
        let stash =
            image::load_from_memory(include_bytes!("../tests/fixtures/stash-tablet-grid.png"))
                .unwrap()
                .into_rgba8();
        let cell = imageops::crop_imm(&stash, 122, 315, 65, 65).to_image();
        let rect = Rect {
            x: 0,
            y: 0,
            w: 65,
            h: 65,
        };
        let tablets: Vec<_> = reader
            .items
            .iter()
            .filter(|item| item.art.contains("/PrecursorTablets/"))
            .collect();
        assert_eq!(tablets.len(), 17);
        for item in tablets {
            let art = assets::image(&format!("catalog/{}", item.image))
                .unwrap()
                .into_rgba8();
            let art = imageops::resize(&art, 64, 64, imageops::FilterType::Triangle);
            let mut frame = cell.clone();
            imageops::overlay(&mut frame, &art, 0, 0);
            // Copy the fixture digit twice to simulate a two-digit use count.
            for y in 40..59 {
                for x in 48..58 {
                    let p = stash[(x + 57, y + 315)];
                    if p[0] > 155 && p[1] > 155 && p[2] > 155 {
                        frame[(x, y)] = p;
                        frame[(x - 10, y)] = p;
                    }
                }
            }
            let frame = image::DynamicImage::ImageRgba8(frame).into_rgb8();
            assert_eq!(
                reader.tablet(&frame, rect),
                Some(item.name_en.as_str()),
                "{}",
                item.name_en
            );
        }
    }

    #[test]
    fn detects_the_corpse_at_its_live_screen_position() {
        let reader = Reader::test_fixture();
        let panel = image::load_from_memory(include_bytes!("../tests/fixtures/corpse-live.png"))
            .unwrap()
            .into_rgb8();
        let mut frame = RgbImage::new(2560, 1440);
        imageops::replace(&mut frame, &panel, 450, 285);
        let (bounds, items) = reader
            .scan_corpse(&frame)
            .expect("Corpse title in the live frame");
        assert_eq!((bounds.x, bounds.y), (470, 302));
        assert_eq!(items[0].1, Some("Seske's Spoon"));
    }

    #[test]
    fn detects_and_reads_the_corpse() {
        let reader = Reader::test_fixture();
        let frame = image::load_from_memory(include_bytes!("../tests/fixtures/corpse.png"))
            .unwrap()
            .into_rgb8();
        let mut padded = RgbImage::new(900, 680);
        for (x, y) in [(51, 61), (52, 62), (53, 63)] {
            imageops::replace(&mut padded, &frame, x.into(), y.into());
            let (bounds, items) = reader.scan_corpse(&padded).expect("Corpse title");
            assert_eq!((bounds.x, bounds.y), (x, y));
            assert_eq!(
                items
                    .iter()
                    .map(|(r, _)| (r.x - x, r.y - y))
                    .collect::<Vec<_>>(),
                [
                    (20, 106),
                    (298, 91),
                    (298, 247),
                    (124, 405),
                    (470, 404),
                    (297, 474),
                    (193, 317),
                    (469, 317),
                    (469, 230)
                ],
            );
            assert_eq!(items[0].1, Some("Seske's Spoon"));
        }
        let item = reader
            .items
            .iter()
            .find(|i| i.name_en == "Glowswarm")
            .unwrap();
        let icon = assets::image(&format!("catalog/{}", item.image))
            .unwrap()
            .into_rgba8();
        let icon = imageops::resize(&icon, 70, 70, imageops::FilterType::Triangle);
        let mut slot = RgbaImage::from_pixel(70, 70, image::Rgba([5, 5, 25, 255]));
        imageops::overlay(&mut slot, &icon, 0, 0);
        let slot = image::DynamicImage::ImageRgba8(slot).into_rgb8();
        imageops::replace(&mut padded, &slot, 53 + 469, 63 + 317);
        let (_, items) = reader.scan_corpse(&padded).unwrap();
        assert!(
            items
                .iter()
                .any(|(r, name)| r.x == 53 + 469 && r.y == 63 + 317 && *name == Some("Glowswarm"))
        );
        imageops::replace(&mut padded, &RgbImage::new(160, 40), 53 + 289, 63 + 16);
        assert!(reader.scan_corpse(&padded).is_none());
    }

    #[test]
    fn multi_cell_uniques_do_not_get_duplicate_inventory_prices() {
        check_multi_cell_unique_prices(INVENTORY_ROWS);
    }

    #[test]
    fn multi_cell_uniques_do_not_get_duplicate_ritual_prices() {
        check_multi_cell_unique_prices(RITUAL_ROWS);
    }

    #[test]
    fn multi_cell_uniques_do_not_get_duplicate_stash_prices() {
        check_multi_cell_unique_prices(STASH_ROWS);
    }

    fn check_multi_cell_unique_prices(rows: u32) {
        let reader = Reader::test_fixture();
        let top = assets::image("ui/item-footprint-top-left.png")
            .unwrap()
            .into_rgba8();
        let bottom = assets::image("ui/item-footprint-bottom-right.png")
            .unwrap()
            .into_rgba8();
        let grid = Grid(0, 0, rows);
        let bounds = grid.bounds();
        for item in reader
            .items
            .iter()
            .filter(|item| item.kind == "unique" && item.width * item.height > 1)
        {
            let rect = grid.slot(1, 1, item.width, item.height);
            let icon = assets::image(&format!("catalog/{}", item.image))
                .unwrap()
                .into_rgba8();
            let scale = (f64::from(rect.w) / f64::from(icon.width()))
                .min(f64::from(rect.h) / f64::from(icon.height()));
            let icon = imageops::resize(
                &icon,
                (f64::from(icon.width()) * scale).round() as u32,
                (f64::from(icon.height()) * scale).round() as u32,
                imageops::FilterType::Triangle,
            );
            let mut slot = RgbaImage::from_pixel(rect.w, rect.h, image::Rgba([5, 5, 25, 255]));
            imageops::overlay(
                &mut slot,
                &icon,
                ((rect.w - icon.width()) / 2).into(),
                ((rect.h - icon.height()) / 2).into(),
            );
            for marked in [false, true] {
                if marked {
                    imageops::replace(&mut slot, &top, 0, 0);
                    imageops::replace(
                        &mut slot,
                        &bottom,
                        (rect.w - bottom.width()).into(),
                        (rect.h - bottom.height()).into(),
                    );
                }
                let mut frame = RgbImage::new(bounds.w, bounds.h);
                let crop = image::DynamicImage::ImageRgba8(slot.clone()).into_rgb8();
                imageops::replace(&mut frame, &crop, rect.x.into(), rect.y.into());
                let matches = reader.scan(&frame, grid);
                assert!(
                    matches.len() <= 1 && (!marked || matches.iter().all(|m| m.rect == rect)),
                    "{}: {rows} rows, marked={marked}",
                    item.name_en
                );
            }
        }
    }

    #[test]
    fn sword_capture_has_no_duplicate_prices() {
        let reader = Reader::test_fixture();
        let sword =
            image::load_from_memory(include_bytes!("../tests/fixtures/inventory-sword.png"))
                .unwrap()
                .into_rgb8();
        for rows in [INVENTORY_ROWS, STASH_ROWS, RITUAL_ROWS, VENDOR_ROWS] {
            for x in 6..=8 {
                for y in 3..=5 {
                    let grid = Grid(x, y, rows);
                    let bounds = grid.bounds();
                    let mut frame = RgbImage::new(bounds.x + bounds.w, bounds.y + bounds.h);
                    imageops::replace(&mut frame, &sword, 0, 0);
                    let matches = reader.scan(&frame, grid);
                    let whole = grid.slot(0, 0, 2, 3);
                    assert!(matches.len() <= 1, "{rows} rows at ({x}, {y})");
                    assert!(matches.iter().all(|m| m.rect == whole));
                    if rows == RITUAL_ROWS && (x, y) == (7, 5) {
                        assert_eq!(matches[0].name, "Bluetongue");
                    }
                }
            }
        }
        let grid = Grid(0, 0, RITUAL_ROWS);
        let bounds = grid.bounds();
        let mut frame = RgbImage::new(bounds.w, bounds.h);
        let sword = imageops::crop_imm(&sword, 7, 5, 140, 211).to_image();
        for x in [0, 2] {
            imageops::replace(&mut frame, &sword, grid.slot(x, 0, 2, 3).x.into(), 0);
        }
        let matches = reader.scan(&frame, grid);
        assert_eq!(matches.len(), 2);
        assert!(matches.iter().all(|m| m.name == "Bluetongue"));
    }

    #[test]
    fn inventory_does_not_price_part_of_an_item() {
        let reader = Reader::test_fixture();
        let mut frame = image::load_from_memory(include_bytes!(
            "../tests/fixtures/inventory-partial-item.png"
        ))
        .unwrap()
        .into_rgb8();
        let grid = Grid(5, 8, INVENTORY_ROWS);
        let belt = grid.slot(7, 2, 2, 1);
        for x in 4..=6 {
            let shifted = Grid(x, 8, INVENTORY_ROWS);
            assert!(art_crosses_edge(
                &frame,
                shifted.slot(8, 2, 1, 1),
                shifted.bounds()
            ));
        }
        let omen = grid.slot(10, 2, 1, 1);
        let item = reader
            .items
            .iter()
            .find(|item| item.name_en == "Omen of the Blessed")
            .unwrap();
        let icon = assets::image(&format!("catalog/{}", item.image))
            .unwrap()
            .into_rgba8();
        let icon = imageops::resize(&icon, omen.w, omen.h, imageops::FilterType::Triangle);
        let mut slot = RgbaImage::from_pixel(omen.w, omen.h, image::Rgba([5, 5, 25, 255]));
        imageops::overlay(&mut slot, &icon, 0, 0);
        let slot = image::DynamicImage::ImageRgba8(slot).into_rgb8();
        imageops::replace(&mut frame, &slot, omen.x.into(), omen.y.into());

        let matches = reader.scan(&frame, grid);
        assert!(matches.iter().all(|m| !m.rect.overlaps(belt)));
        assert!(
            matches
                .iter()
                .any(|m| m.rect == omen && m.name == "Omen of the Blessed" && !m.ambiguous)
        );
        assert!(matches.iter().any(|m| m.name == "Birthright Buckle"));
    }

    #[test]
    fn reads_inventory_currency() {
        let reader = Reader::test_fixture();
        let frame =
            image::load_from_memory(include_bytes!("../tests/fixtures/inventory-currency.png"))
                .unwrap()
                .into_rgb8();
        let mut padded = RgbImage::new(882, 372);
        imageops::replace(&mut padded, &frame, 0, 0);
        let grid = Grid(17, 20, INVENTORY_ROWS);
        for (x, name) in [(2, "Crimson Iron"), (3, "Scarlet Hide")] {
            let item = reader
                .items
                .iter()
                .find(|item| item.name_en == name)
                .unwrap();
            let rect = grid.slot(x, 0, 1, 1);
            let icon = assets::image(&format!("catalog/{}", item.image))
                .unwrap()
                .into_rgba8();
            let icon = imageops::resize(&icon, rect.w, rect.h, imageops::FilterType::Triangle);
            let mut slot = RgbaImage::from_pixel(rect.w, rect.h, image::Rgba([5, 5, 25, 255]));
            imageops::overlay(&mut slot, &icon, 0, 0);
            let slot = image::DynamicImage::ImageRgba8(slot).into_rgb8();
            imageops::replace(&mut padded, &slot, rect.x.into(), rect.y.into());
        }
        let matches = reader.scan(&padded, grid);
        for (x, y, name) in [
            (0, 0, "Orb of Augmentation"),
            (1, 0, "Exalted Orb"),
            (0, 2, "Orb of Transmutation"),
        ] {
            assert!(
                matches.iter().any(|m| m.rect == grid.slot(x, y, 1, 1)
                    && m.ambiguous
                    && m.name.ends_with(name)),
                "Expected {name}"
            );
        }
        for (x, y, name) in [
            (0, 1, "Crimson Leather"),
            (1, 1, "Crimson Silver"),
            (0, 3, "Crimson Copper"),
            (2, 0, "Crimson Iron"),
            (3, 0, "Scarlet Hide"),
        ] {
            assert!(
                matches
                    .iter()
                    .any(|m| m.rect == grid.slot(x, y, 1, 1) && !m.ambiguous && m.name == name),
                "Expected {name}; got {:?}",
                matches.iter().map(|m| (m.name, m.rect)).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn reads_forgemark_and_bloodmark_currency() {
        let reader = Reader::test_fixture();
        let grid = Grid(0, 0, INVENTORY_ROWS);
        let bounds = grid.bounds();
        let mut frame = RgbImage::new(bounds.w, bounds.h);
        let vermilion =
            image::load_from_memory(include_bytes!("../tests/fixtures/vermilion-gold.png"))
                .unwrap()
                .into_rgb8();
        imageops::replace(&mut frame, &vermilion, 0, 0);
        let names = [
            "Vermilion Gold",
            "Auric Gold",
            "Eternal Gold",
            "Sanguine Iron",
            "Sovereign Iron",
            "Incurable Hide",
            "Undying Hide",
            "Raw Bloodstone",
            "Bloodvial of Komaki",
            "Bloodvial of Eldra",
            "Bloodvial of Rithva",
            "Bloodvial of Sevira",
            "Bloodstone of Sevira",
        ];
        let slot = |i| grid.slot(i % COLUMNS, i / COLUMNS, 1, 1);
        for (i, name) in names.iter().enumerate().skip(1) {
            let item = reader
                .items
                .iter()
                .find(|item| item.name_en == *name)
                .unwrap();
            let rect = slot(i as u32);
            let icon = assets::image(&format!("catalog/{}", item.image))
                .unwrap()
                .into_rgba8();
            let icon = imageops::resize(&icon, rect.w, rect.h, imageops::FilterType::Triangle);
            let mut background =
                RgbaImage::from_pixel(rect.w, rect.h, image::Rgba([5, 5, 25, 255]));
            imageops::overlay(&mut background, &icon, 0, 0);
            let cell = image::DynamicImage::ImageRgba8(background).into_rgb8();
            imageops::replace(&mut frame, &cell, rect.x.into(), rect.y.into());
        }
        let matches = reader.scan(&frame, grid);
        for (i, name) in names.iter().enumerate() {
            assert!(
                matches
                    .iter()
                    .any(|m| m.rect == slot(i as u32) && !m.ambiguous && m.name == *name),
                "Expected {name} at inventory slot {i}"
            );
        }
    }

    #[test]
    fn reads_diluted_liquid_greed_in_inventory() {
        let reader = Reader::test_fixture();
        let inventory = image::load_from_memory(include_bytes!(
            "../tests/fixtures/inventory-liquid-greed.png"
        ))
        .unwrap()
        .into_rgb8();
        let mut frame = RgbImage::new(2560, 1440);
        imageops::replace(&mut frame, &inventory, 1670, 740);
        let grid = reader.locate_inventory(&frame).expect("Inventory corner");
        let matches = reader.scan(&frame, grid);
        assert!(matches.iter().any(|item| {
            item.rect == grid.slot(4, 2, 1, 1)
                && item.name == "Diluted Liquid Greed"
                && !item.ambiguous
        }));
    }

    #[test]
    fn detects_and_reads_the_inventory_grid() {
        let reader = Reader::test_fixture();
        let fixture = image::load_from_memory(include_bytes!("../tests/fixtures/inventory.png"))
            .unwrap()
            .into_rgb8();
        let mut frame = RgbImage::new(2560, 1440);
        assert!(reader.locate_inventory(&frame).is_none());
        imageops::replace(&mut frame, &fixture, 1678, 815);
        let grid = reader.locate_inventory(&frame).expect("Inventory corner");
        assert_eq!(
            grid.bounds(),
            Rect {
                x: 1695,
                y: 858,
                w: 842,
                h: 351
            }
        );
        let matches = reader.scan(&frame, grid);
        for (name, x, y, w, h) in [
            ("Lesser Storm Rune", 0, 0, 1, 1),
            ("Artificer's Orb", 0, 3, 1, 1),
            ("Blacksmith's Whetstone", 3, 3, 1, 1),
            ("Scroll of Wisdom", 0, 4, 1, 1),
            ("Crown of Thorns", 1, 3, 2, 2),
        ] {
            assert!(
                matches
                    .iter()
                    .any(|m| m.name == name && m.rect == grid.slot(x, y, w, h)),
                "Expected {name}"
            );
        }
        for ignored in [grid.slot(4, 0, 8, 5), grid.slot(1, 0, 2, 2)] {
            assert!(matches.iter().all(|m| !m.rect.overlaps(ignored)));
        }
    }

    #[test]
    fn detects_a_socketed_unique_in_the_inventory() {
        let reader = Reader::test_fixture();
        let inventory = image::load_from_memory(include_bytes!(
            "../tests/fixtures/inventory-socketed-unique.png"
        ))
        .unwrap()
        .into_rgb8();
        let mut frame = RgbImage::new(2560, 1440);
        imageops::replace(&mut frame, &inventory, 1676, 745);
        let grid = reader.locate_inventory(&frame).expect("Inventory corner");
        let matches = reader.scan(&frame, grid);
        for (name, rect) in [
            ("Wake of Destruction", grid.slot(3, 1, 2, 2)),
            ("Glowswarm", grid.slot(0, 2, 1, 1)),
            ("Sanguis Heroum", grid.slot(0, 3, 1, 1)),
        ] {
            assert!(
                matches
                    .iter()
                    .any(|item| item.rect == rect && item.name == name && !item.ambiguous),
                "Expected {name}"
            );
        }
    }

    #[test]
    fn detects_oaksworn_with_two_sockets() {
        assert_grid_item(
            include_bytes!("../tests/fixtures/oaksworn-two-sockets.png"),
            "Oaksworn",
            2,
            3,
        );
    }

    #[test]
    fn detects_splinter_of_lorrata() {
        assert_grid_item(
            include_bytes!("../tests/fixtures/splinter-of-lorrata.png"),
            "Splinter of Lorrata",
            1,
            4,
        );
    }

    fn assert_grid_item(bytes: &[u8], name: &str, w: u32, h: u32) {
        let reader = Reader::test_fixture();
        let art = image::load_from_memory(bytes).unwrap().into_rgb8();
        for rows in [STASH_ROWS, INVENTORY_ROWS] {
            let grid = Grid(0, 0, rows);
            let bounds = grid.bounds();
            let mut frame = RgbImage::new(bounds.w, bounds.h);
            imageops::replace(&mut frame, &art, 0, 0);
            let rect = grid.slot(0, 0, w, h);
            assert!(
                reader
                    .scan(&frame, grid)
                    .iter()
                    .any(|item| { item.name == name && item.rect == rect && !item.ambiguous }),
                "Expected {name} in a {rows}-row grid"
            );
        }
    }

    #[test]
    fn detects_uniques_in_a_regular_stash_tab() {
        let reader = Reader::test_fixture();
        let stash = image::load_from_memory(include_bytes!("../tests/fixtures/stash-uniques.png"))
            .unwrap()
            .into_rgb8();
        let mut frame = RgbImage::new(1600, 1440);
        imageops::replace(&mut frame, &stash, 37, 15);
        let grid = reader
            .locate_stash_grid(&frame)
            .expect("Standard stash grid");
        assert_eq!(
            grid.bounds(),
            Rect {
                x: 60,
                y: 184,
                w: 840,
                h: 840
            }
        );
        let matches = reader.scan(&frame, grid);
        for (name, rect) in [
            ("Glowswarm", grid.slot(0, 0, 1, 1)),
            ("Wake of Destruction", grid.slot(0, 2, 2, 2)),
            ("Sanguis Heroum", grid.slot(1, 6, 1, 1)),
        ] {
            assert!(
                matches
                    .iter()
                    .any(|m| m.name == name && m.rect == rect && !m.ambiguous),
                "Expected {name}"
            );
        }
        assert_eq!(matches.len(), 3);
        imageops::replace(&mut frame, &RgbImage::new(40, 40), 885, 1014);
        assert!(reader.locate_stash_grid(&frame).is_none());
    }

    #[test]
    fn ritual_matches_rise_of_the_phoenix() {
        let reader = Reader::test_fixture();
        let crop =
            image::load_from_memory(include_bytes!("../tests/fixtures/ritual-fire-shield.png"))
                .unwrap()
                .into_rgb8();
        let mut frame = RgbImage::new(1920, 1440);
        imageops::replace(&mut frame, &crop, 82, 221);
        let grid = reader.locate(&frame).expect("Ritual tribute bar");
        let shield = grid.slot(0, 2, 2, 3);
        let matches = reader.scan(&frame, grid);
        let mut overlapping = matches.iter().filter(|m| m.rect.overlaps(shield));
        assert!(overlapping.next().is_some_and(|m| {
            m.rect == shield && m.name == "Rise of the Phoenix" && !m.ambiguous
        }));
        assert!(overlapping.next().is_none());
    }

    #[test]
    fn ritual_matches_gloves_and_ring_with_conflicting_corners() {
        let reader = Reader::test_fixture();
        let crop = image::load_from_memory(include_bytes!(
            "../tests/fixtures/ritual-demon-stitcher.png"
        ))
        .unwrap()
        .into_rgb8();
        let grid = Grid(49, 44, RITUAL_ROWS);
        let bounds = grid.bounds();
        let mut frame = RgbImage::new(bounds.x + bounds.w, bounds.y + bounds.h);
        imageops::replace(&mut frame, &crop, 0, 0);
        let matches = reader.scan(&frame, grid);
        for (name, rect) in [
            ("Demon Stitcher", grid.slot(0, 5, 2, 2)),
            ("Ming's Heart", grid.slot(1, 3, 1, 1)),
        ] {
            let overlapping: Vec<_> = matches.iter().filter(|m| m.rect.overlaps(rect)).collect();
            assert!(
                matches!(overlapping.as_slice(), [m] if m.rect == rect && m.name == name && !m.ambiguous),
                "Expected only {name} at {rect:?}"
            );
        }
    }

    #[test]
    fn detects_and_reads_war_spoils() {
        let reader = Reader::test_fixture();
        let panel = image::load_from_memory(include_bytes!("../tests/fixtures/war-spoils.png"))
            .unwrap()
            .into_rgb8();
        let mut frame = RgbImage::new(1920, 1440);
        imageops::replace(&mut frame, &panel, 83, 247);
        let grid = reader.locate_war_spoils(&frame).expect("War Spoils title");
        assert_eq!(
            grid.bounds(),
            Rect {
                x: 117,
                y: 328,
                w: 840,
                h: 840
            }
        );
        let matches = reader.scan(&frame, grid);
        assert_eq!(matches.len(), 6);
        for (name, (x, y, w, h)) in [
            ("Titanrot Cataphract", (0, 0, 2, 3)),
            ("Atziri's Disdain", (2, 0, 2, 2)),
            ("Torchoak Step", (0, 3, 2, 2)),
            ("Idle Hands", (0, 5, 2, 2)),
            ("Wings of Caelyn", (0, 7, 2, 2)),
            ("Necromantle", (0, 9, 2, 3)),
        ] {
            assert!(
                matches
                    .iter()
                    .any(|m| m.name == name && !m.ambiguous && m.rect == grid.slot(x, y, w, h)),
                "Expected {name} at ({x}, {y})"
            );
        }
        imageops::replace(&mut frame, &RgbImage::new(144, 29), 467, 272);
        assert!(reader.locate_war_spoils(&frame).is_none());
    }

    #[test]
    fn detects_and_reads_the_unique_vendor() {
        let reader = Reader::test_fixture();
        let vendor = image::load_from_memory(include_bytes!("../tests/fixtures/unique-vendor.png"))
            .unwrap()
            .into_rgb8();
        let mut frame = RgbImage::new(1000, 1204);
        imageops::replace(&mut frame, &vendor, 84, 246);
        let grid = reader
            .locate_unique_vendor(&frame)
            .expect("Buy or Sell title");
        assert_eq!(
            grid.bounds(),
            Rect {
                x: 117,
                y: 364,
                w: 842,
                h: 772
            }
        );
        let matches = reader.scan(&frame, grid);
        for (name, (x, y, w, h)) in [
            ("The Empty Roar", (0, 0, 2, 4)),
            ("Pillar of the Caged God", (2, 0, 2, 4)),
            ("Atsak's Sight", (4, 0, 2, 2)),
            ("Grip of Winter", (4, 2, 2, 2)),
            ("The Empty Roar", (0, 4, 2, 4)),
            ("Rampart Raptor", (2, 4, 2, 4)),
            ("Redbeak", (0, 8, 2, 3)),
            ("Feathered Fortress", (2, 8, 2, 3)),
        ] {
            assert!(
                matches
                    .iter()
                    .any(|m| m.name == name && !m.ambiguous && m.rect == grid.slot(x, y, w, h)),
                "Expected {name} at ({x}, {y}): {:?}",
                matches
                    .iter()
                    .map(|m| (m.name, m.rect, m.score))
                    .collect::<Vec<_>>()
            );
        }
        assert_eq!(matches.len(), 8);
        imageops::replace(&mut frame, &RgbImage::new(80, 32), 434, 255);
        assert!(reader.locate_unique_vendor(&frame).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn reads_the_hovered_deferred_omen_tooltip() {
        let Ok(ocr) = crate::ocr::Ocr::english() else {
            return;
        };
        let reader = Reader::test_fixture();
        let frame = image::load_from_memory(include_bytes!(
            "../tests/fixtures/ritual-deferred-tooltip.png"
        ))
        .unwrap()
        .into_rgb8();
        let grid = Grid(317, 315, RITUAL_ROWS);
        let rect = grid.slot(0, 0, 1, 1);
        let pointer = Rect {
            x: 350,
            y: 350,
            w: 1,
            h: 1,
        };
        assert_eq!(
            reader.hovered_reward(&frame, grid, pointer, &ocr),
            Some((rect, "Omen of Dextral Annulment"))
        );
        assert_eq!(
            reader.hovered_reward(&frame, grid, Rect { x: 420, ..pointer }, &ocr),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn ritual_tooltip_identifies_other_reward_sizes() {
        use crate::ocr::Line;
        let reader = Reader::test_fixture();
        let grid = Grid(200, 350, RITUAL_ROWS);
        for (name, w, h) in [("Divine Orb", 1, 1), ("Atziri's Acuity", 2, 2)] {
            let rect = grid.slot(1, 1, w, h);
            let center = rect.x as f32 + rect.w as f32 * 0.5;
            let lines = [
                Line {
                    text: name.into(),
                    left: center - 80.,
                    right: center + 80.,
                    y: rect.y as f32 - 220.,
                },
                Line {
                    text: "1,500 Tribute".into(),
                    left: center - 60.,
                    right: center + 60.,
                    y: rect.y as f32 - 24.,
                },
            ];
            let pointer = Rect {
                x: rect.x + rect.w - 10,
                y: rect.y + rect.h - 10,
                w: 1,
                h: 1,
            };
            assert_eq!(
                reader.reward_from_tooltip(&lines, grid, pointer),
                Some((rect, name))
            );
            assert_eq!(reader.reward_from_tooltip(&lines[..1], grid, pointer), None);
        }
    }

    #[test]
    fn recognizes_adjacent_deferred_and_green_ritual_rewards() {
        let reader = Reader::test_fixture();
        let frame = image::load_from_memory(include_bytes!(
            "../tests/fixtures/ritual-deferred-multi.png"
        ))
        .unwrap()
        .into_rgb8();
        for grid in [Grid(2, 3, RITUAL_ROWS), Grid(3, 4, RITUAL_ROWS)] {
            let deferred = grid.slot(0, 0, 2, 3);
            let matches = reader.scan(&frame, grid);
            let mut top_left = matches.iter().filter(|m| m.rect.overlaps(deferred));
            let palm = top_left.next().expect("Deferred Guiding Palm");
            assert_eq!(palm.rect, deferred);
            assert_eq!(palm.name, "Guiding Palm of the Eye");
            assert!(!palm.ambiguous);
            assert_eq!(reader.price_position(palm.name), PricePosition::BottomRight);
            assert!(top_left.next().is_none());
            assert!(matches.iter().any(|m| {
                m.rect == grid.slot(0, 3, 1, 1) && m.name == "Hinekora's Sight" && !m.ambiguous
            }));
        }
    }

    #[test]
    fn recognizes_deferred_ritual_reward() {
        let reader = Reader::test_fixture();
        let reward =
            image::load_from_memory(include_bytes!("../tests/fixtures/ritual-deferred.png"))
                .unwrap()
                .into_rgb8();
        for (x, y) in [(10, 13), (10, 14), (11, 15)] {
            let grid = Grid(x, y, RITUAL_ROWS);
            let bounds = grid.bounds();
            let mut frame = RgbImage::new(bounds.x + bounds.w, bounds.y + bounds.h);
            imageops::replace(&mut frame, &reward, 0, 0);
            let matches = reader.scan(&frame, grid);
            assert_eq!(matches.len(), 1);
            assert_eq!(matches[0].rect, grid.slot(0, 0, 1, 1));
            assert_eq!(matches[0].name, "Omen of Sinistral Annulment");
            assert!(!matches[0].ambiguous);
        }
    }

    #[test]
    fn recognizes_mirrored_kalandras_touch_in_ritual() {
        let reader = Reader::test_fixture();
        let crop = image::load_from_memory(include_bytes!(
            "../tests/fixtures/ritual-kalandras-touch.png"
        ))
        .unwrap()
        .into_rgb8();
        let mut frame = RgbImage::new(846, 708);
        imageops::replace(&mut frame, &crop, 0, 0);
        for grid in [Grid(2, 2, RITUAL_ROWS), Grid(3, 3, RITUAL_ROWS)] {
            let matches = reader.scan(&frame, grid);
            for (name, rect) in [
                ("Kalandra's Touch", grid.slot(0, 0, 1, 1)),
                ("Silverthorne", grid.slot(1, 0, 2, 2)),
            ] {
                assert!(
                    matches
                        .iter()
                        .any(|m| { m.rect == rect && m.name == name && !m.ambiguous }),
                    "Expected {name} at {rect:?}"
                );
            }
        }
    }

    #[test]
    fn recognizes_gatecrasher_in_ritual() {
        let reader = Reader::test_fixture();
        let item =
            image::load_from_memory(include_bytes!("../tests/fixtures/ritual-gatecrasher.png"))
                .unwrap()
                .into_rgb8();
        let grid = Grid(0, 0, RITUAL_ROWS);
        let bounds = grid.bounds();
        let mut frame = RgbImage::new(bounds.w, bounds.h);
        imageops::replace(&mut frame, &item, 0, 0);
        let matches = reader.scan(&frame, grid);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].name, "Gatecrasher");
        assert_eq!(matches[0].rect, grid.slot(0, 0, 2, 4));
        assert!(!matches[0].ambiguous);
    }

    #[test]
    fn ritual_boots_do_not_get_prices_for_small_items() {
        let reader = Reader::test_fixture();
        let boots =
            image::load_from_memory(include_bytes!("../tests/fixtures/ritual-torchoak-step.png"))
                .unwrap()
                .into_rgb8();
        let grid = Grid(15, 11, RITUAL_ROWS);
        let bounds = grid.bounds();
        let mut frame = RgbImage::new(bounds.x + bounds.w, bounds.y + bounds.h);
        imageops::replace(&mut frame, &boots, 0, 0);
        let matches = reader.scan(&frame, grid);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].name, "Torchoak Step");
        assert_eq!(matches[0].rect, grid.slot(0, 0, 2, 2));
    }

    #[test]
    fn detects_and_reads_the_ritual_guide_frame() {
        let reader = Reader::test_fixture();
        let guide = image::load_from_memory(include_bytes!("../tests/fixtures/ritual.png"))
            .unwrap()
            .into_rgb8();
        // The guide uses a crop at about 59.6 pixels per cell.
        let factor = CELL / 59.6;
        let guide = imageops::resize(
            &guide,
            (guide.width() as f32 * factor).round() as u32,
            (guide.height() as f32 * factor).round() as u32,
            imageops::FilterType::Triangle,
        );
        let mut frame = RgbImage::new(1920, 1440);
        imageops::replace(&mut frame, &guide, 350, 155);
        let grid = reader.locate(&frame).expect("Ritual tribute bar");
        assert_eq!((grid.0, grid.1), (416, 356));
        let matches = reader.scan(&frame, grid);
        for (name, slot) in [
            ("Dunkelhalt", (5, 0, 2, 2)),
            ("The Sentry", (4, 6, 2, 4)),
            ("Doomgate", (6, 2, 2, 4)),
            ("Omen of Bartering", (1, 9, 1, 1)),
        ] {
            let (x, y, w, h) = slot;
            assert!(
                matches
                    .iter()
                    .any(|m| m.name == name && m.rect == grid.slot(x, y, w, h)),
                "Expected {name} at {slot:?}"
            );
        }
        assert!(
            matches
                .iter()
                .all(|m| !m.rect.overlaps(grid.slot(8, 0, 4, 10)))
        );
        frame
            .rows_mut()
            .skip(1058)
            .for_each(|row| row.for_each(|pixel| *pixel = image::Rgb([0; 3])));
        assert!(
            reader.locate(&frame).is_none(),
            "Ignore the item grid without the tribute bar"
        );
    }
}
