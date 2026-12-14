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

## Accessibility

- [observed] Toggles expose a checkbox name and state. Focused toggles show an outline. Dropdowns link to their labels.
- [observed] The app uses text as well as color for errors.
- [inferred confidence=medium] Keep keyboard focus visible. Test layout at Windows display scaling settings before changing text or control sizes.

## Source Evidence & Confidence

- [observed] path: `src/ui.rs`
  sha256: `4b83b918ac7bccbd2f2c3426a084fc5849d7120b626d5d782b7c058b5e10ff99`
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

- [observed] This baseline covers the Windows Settings interface. The legacy HTML guide and in-game overlay are separate surfaces.
- [inferred confidence=low] Screen reader output, high-DPI clipping, and contrast have not been measured for this draft.
