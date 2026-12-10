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

- [observed] The Rust desktop app uses an eframe/egui dark theme. The app uses an image for its brand mark.
- [inferred confidence=high] Keep the content neutral. Use gold for selection, focus-related feedback, and links, not as a background color.

## Color Palette & Roles

- [observed] Use the background for the main canvas, the surface color for panels, and the input color for controls.
- [observed] Use primary text for content and muted text for supporting labels. Use the error color with an explanatory message.
- [observed] Inactive controls use the border color. Hovered controls use a lighter fill and muted border. Active and open controls use a gold border.

## Typography Rules

- [observed] Use Segoe UI for proportional text when Windows provides it. Otherwise, use the egui default font.
- [observed] Page titles use 27 points. Brand text uses 18 points. Section labels use bold 15-point text. Captions use muted 12-point text.
- [observed] The Logs view uses the egui monospace style for log entries.

## Component Stylings

- [observed] Section panels use an 8-point corner radius and a 14-point inner margin. Controls use 6-point corners.
- [observed] Settings uses labeled dropdowns and toggles. Keep the label with its control. The Prices in menu has a maximum height of 360 logical points.
- [observed] The header uses a centered square brand mark beside the app name. The Windows window icon uses the same source image.

## Layout Principles

- [observed] The default window is 900 by 720 logical points and is not resizable. Main content uses 24-point side gutters.
- [observed] A shared header holds five tabs: Settings, Rumours, Runes, Info, and Logs. A shared footer reports the current status.
- [observed] Settings groups prices, scanning, and hotkeys. Logs uses a scrollable list with the newest entries first.
- [inferred confidence=high] When the header height changes, keep the navigation and footer usable. Let the existing content region scroll.

## Motion & Interaction

- [observed] The theme disables UI transitions. The header shows a spinner while it waits for overlay rates.
- [observed] Settings saves changes automatically and reports save errors in the footer. Logs shows loading, empty, and error states.

## Accessibility

- [observed] Toggles expose a checkbox name and state. Focused toggles show an outline. Dropdowns link to their labels.
- [observed] Truncated log entries show the full text on hover. The app uses text as well as color for errors.
- [inferred confidence=medium] Keep keyboard focus visible and test the layout at Windows display scaling settings before changing text or control sizes.

## Source Evidence & Confidence

- [observed] path: `src/ui.rs`
  sha256: `248ae37abf4b4c052a077ea7fc72c8bedf94e180df70bc92e6fbd7f5f8c70710`
  confidence: high
- [observed] path: `assets/app-icon.png`
  sha256: `e6b8526a9bc2a597853a4d24b75138390dd33c53fb31273cf340f78c52cae503`
  confidence: high
- [observed] path: `Cargo.toml`
  sha256: `a6ca23f12e2a360dd060623b1f0718b75d4adfd6a9f990bf16fe49b3152d872d`
  confidence: high

## Known Gaps & Exceptions

- [observed] This baseline covers the Windows Settings interface. The legacy HTML guide and in-game overlay labels are separate surfaces.
- [inferred confidence=low] Screen reader output, high-DPI clipping, and contrast have not been measured for this draft.
