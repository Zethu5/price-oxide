---
name: "Price Oxide for Windows"
colors:
  background: "#121315"
  surface: "#191A1D"
  input: "#212226"
  border: "#71757E"
  text: "#F0EFEB"
  muted: "#B0B3BA"
  primary: "#E7C27A"
  error: "#FF9E96"
---

# Design System: Price Oxide for Windows

## Visual Theme & Atmosphere

- [observed] The Rust desktop app uses an eframe/egui dark theme. The app uses separate images for its brand mark and name.
- [inferred confidence=high] Keep the content neutral. Use gold for selection, focus-related feedback, and links, not as a background color.

## Color Palette & Roles

- [observed] Use the background for the main canvas, the surface color for panels, and the input color for controls.
- [observed] Use primary text for content and muted text for supporting labels. Use the error color with an explanatory message.
- [observed] Inactive controls use the border color. Hovered controls use a lighter fill and muted border. Active and open controls use a gold border.

## Typography Rules

- [observed] Use Segoe UI for proportional text when Windows provides it. Otherwise, use the egui default font.
- [observed] Page titles use 27 points. Section labels use bold 15-point text. Captions use muted 12-point text.
- [observed] The Logs view uses the egui monospace style for log entries.

## Component Stylings

- [observed] Section panels use an 8-point corner radius and a 14-point inner margin. Controls use 6-point corners.
- [observed] Settings uses labeled dropdowns and toggles. Keep the label with its control. The Prices in menu has a maximum height of 360 logical points.
- [observed] The header stacks a centered 112-point square brand mark above the app name and version. The Windows window icon uses the brand mark.

## Layout Principles

- [observed] The default window is 900 by 936 logical points and is not resizable. Main content uses 24-point side gutters.
- [observed] A shared header holds five tabs: Settings, Rumours, Runes, Info, and Logs. A shared footer reports the current status.
- [inferred confidence=high] When the header height changes, keep the navigation and footer usable. Let the existing content region scroll.

## Motion & Interaction

- [observed] The theme disables UI transitions. The footer shows a spinner while it waits for overlay rates.
- [observed] Settings saves changes automatically and reports save errors in the footer. Logs shows loading, empty, and error states.
- [observed] The Settings footer shows update status and a spinner while the app prepares an update.

## Accessibility

- [observed] Toggles expose a checkbox name and state. Focused toggles show an outline. Dropdowns link to their labels.
- [observed] The app uses text as well as color for errors.
- [inferred confidence=medium] Keep keyboard focus visible. Test layout at Windows display scaling settings before changing text or control sizes.

## In-game Overlay

- [observed] The overlay lets pointer input pass through to the game. Prices stay in separate labels from the game text.
- [observed] Standard labels use bold Segoe UI on a dark background. The font size changes with the Windows display scale.
- [observed] Runeshape rewards use bordered plaques beside their rows. Gold marks the highest price. Purple and the words “Up to” mark estimates.
- [observed] Essence encounters use a compact column of dark, bordered badges. The badges show prices or the words “No price.”
- [inferred confidence=high] Align new price badges with their source rows. Keep item names and icons clear. Use text to indicate a missing price.

## Source Evidence & Confidence

- [observed] path: `src/ui.rs`
  sha256: `7776dea9aeb8a5ee067aaa719e5888143cc679398c1dd09e16b2806b3c3c88d9`
  confidence: high
- [observed] path: `src/windows.rs`
  sha256: `59028a1b94918996165703d1d10d5c32be363dbbd79a0b767122acf1b887b661`
  confidence: high
- [observed] path: `assets/app-icon.png`
  sha256: `e6b8526a9bc2a597853a4d24b75138390dd33c53fb31273cf340f78c52cae503`
  confidence: high
- [observed] path: `assets/app-name.png`
  sha256: `732ef027dc15185202c41df065e676e6d78183fbd3f7f056e555dedee9bae6a8`
  confidence: high
- [observed] path: `Cargo.toml`
  sha256: `a55b5be9dae6e2c70cf472e3145125af0994da97e0c1baedd0bb5b06e76d1e29`
  confidence: high

## Known Gaps & Exceptions

- [observed] This baseline covers Windows Settings and in-game price labels. It does not cover the legacy HTML guide.
- [inferred confidence=low] This guide does not establish screen reader behavior, clipping at high display scales, or measured contrast.
