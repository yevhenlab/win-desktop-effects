# Live Wallpaper for Windows 11

A native Rust app that runs animated wallpapers and widgets behind the Windows desktop icons. Choose a different effect for each display, then control playback from Settings or the notification area.

## Run the app

On Windows 11 x64, open `dist\live-wallpaper.exe` from a portable build. Keep the `effects`, `effect-samples`, and `widgets` folders beside the executable. For a source checkout, follow [Build from source](#build-from-source).

1. Choose a monitor from **Display** or click its tile on the map.
2. Enable **Play wallpaper on this display**, choose an effect, and click **Start**. The primary display starts enabled.
3. Double-click the display tile to configure its effect. Changes preview immediately. **Save** keeps them, and **Cancel** restores the previous values.

**Pause** freezes the effect while the clock keeps ticking. **Stop** removes the live wallpaper and reveals the Windows background. Close or minimize Settings to send it to the notification area. Right-click the tray icon for **Open Settings** or **Exit**.

Clear **Hide Windows wallpaper while playing** to let your Windows background show through the effect.

## Effects

Every effect has speed, brightness, and saturation controls. The editor also shows controls specific to the selected effect.

| Effect | Custom controls |
| --- | --- |
| Aurora | Stars and curtain glow |
| Ripples | Ring frequency |
| Starfield | Star density and glow |
| Color Waves | Wave count and width |
| Jellyfish | Jellyfish glow and underwater light rays |
| Solar Eclipse | Eclipse size and corona glow |
| Lava Lamp | Blob size and count |
| Matrix Rain | Sequence density and font size |
| Slow Fire | Flame height and sparks |

The [effect samples](effect-samples/README.md) show how to add an HLSL shader or an animated image. Put each effect in its own folder with its manifest and choose **Reload Files** to discover it.

## Widgets and layout

Select a display, choose a widget from the **Widget** dropdown, then click **Add widget** or **Remove widget**. This works even when the widget is hard to click on the map. Adding it again restores its saved placement and options.

Drag a widget on the display map to move it. Widgets snap to display edges and other widgets. Double-click a widget to edit its dimensions, position, and custom options. Positive X and Y measure from the left and top edges. Negative values measure from the right and bottom edges. Use `-0` to align flush with the right or bottom.

The included clock supports 12-hour and 24-hour time, with optional seconds. Use the [widget guide](widgets/README.md) to create another widget and declare its controls.

The portable app stores per-display settings in `wallpaper-settings.ini` beside the executable. During development, the file is in the project root.

## Read resource use and diagnostics

The **App total** readout shows a rolling average over up to ten minutes. CPU is the share of total logical processor time, GPU is utilization of the app's busiest engine, and RAM is the process's resident working set. The percentages on the display map show each display, effect, and widget's share of sampled CPU submission and GPU rendering work across the active displays. Each display total includes its effect and widgets. A dash means no reading is available.

Click or tab into the activity log to expand it. Move focus away to collapse it. You can copy shader compilation errors and playback messages from there. If Windows Explorer restarts, reopen Settings and click **Start** again.

## Build from source

Install the stable x64 MSVC Rust toolchain and the Visual Studio C++ build tools with a Windows SDK. [Rust installation guide](https://doc.rust-lang.org/book/ch01-01-installation.html)

```powershell
cargo run --release --locked --target x86_64-pc-windows-msvc
```

The app uses Win32 for the controls and desktop integration, and Direct3D 11 and DirectComposition for rendering. Playback runs on a dedicated thread.

| Folder | Contents |
| --- | --- |
| `src/` | Rust app, desktop integration, renderer, and tests |
| `effects/` | Shipped effect manifests, shaders, and artwork |
| `effect-samples/` | Example effects and authoring guide |
| `widgets/` | Clock widget and authoring guide |

### Build the portable package

From a fresh checkout, run the following in PowerShell. If updating an existing portable build, exit it from the tray before replacing its executable.

```powershell
$ErrorActionPreference = 'Stop'
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static -C strip=symbols'
cargo build --release --locked --target x86_64-pc-windows-msvc
if ($LASTEXITCODE -ne 0) { throw 'The release build failed.' }

New-Item -ItemType Directory -Path dist -Force | Out-Null
Copy-Item -LiteralPath 'target\x86_64-pc-windows-msvc\release\live-wallpaper.exe' -Destination dist -Force
Copy-Item -LiteralPath 'effects', 'effect-samples', 'widgets' -Destination dist -Recurse -Force
```

The portable package consists of the executable and those three asset folders. Git excludes local builds, packages, and saved user settings.

### Run checks

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Run the desktop integration tests from an interactive Windows 11 session with Explorer and a Direct3D device. They briefly open test windows and render on the desktop.

```powershell
cargo test --locked -- --include-ignored --test-threads=1
```

## License

[Apache License 2.0](LICENSE).

## Artwork

The built-in GPT image tool generated the [fire bed](effects/09-slow-fire/slow-fire.png) and [flame textures](effects/09-slow-fire/slow-fire-flames.png) for Slow Fire.

<details>
<summary>Slow Fire image prompt</summary>

> Create a photorealistic 16:9 live wallpaper background for a close-up low-burning campfire at night. A small pile of real charred split logs over softly glowing coals in a glade, seen at low seated eye height. Place the entire pile centered horizontally in the lower third. The ember bed should run horizontally around 72% of image height, filling about 35% of the image width. Natural charcoal cracks and softly glowing red-orange embers light the bark and a few surrounding stones. The central area above the logs is empty dark woodland air with a few out-of-focus tree trunks at the sides. No standing flames, no smoke, and no airborne sparks, since all three will be animated on top of this exact image. Keep background almost black with subtle cool tones, clean photographic texture, real lighting falloff, no text or watermark.

</details>

<details>
<summary>Flame texture image prompt</summary>

> Photorealistic fire-element atlas for compositing into a quiet campfire at night. MAKE A SINGLE WIDE 16:9 IMAGE of exactly four SEPARATE equally spaced vertical fire elements on absolutely pure solid black RGB 0 background. Their centers at 12.5%, 37.5%, 62.5%, 87.5% image width. Each flame rises from the same baseline, 90% from top, ending near 10% from top. Leave black padding between all elements and around the top/bottom, flame width at most 18% of image width. Each is a tall irregularly curled small natural campfire tongue, with fine filaments, folds and jagged translucent edges, each a different silhouette. Colors naturally flame-emissive golden orange, apricot and near-white warm yellow in hotter narrow folds, with dim dark-red fine tips. Sharp photographic flame details, realistic internal structure, like high-speed fire-element studio photography on black. Fire only: no wood, no ground plane, no reflection, no floating sparks, no smoke, no swatches, no grid lines, no letters or watermark.

</details>
