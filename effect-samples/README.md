# Create a wallpaper effect

The app scans the `effects` and `effect-samples` folders beside the executable. Each effect belongs in its own subfolder. Effects from both folders appear in the **Effect** menu.

Select a display before assigning an effect. Double-click the display or choose **Configure effect** to preview another effect and adjust speed, brightness, and saturation. The renderer applies these controls to custom effects too. Speed scales the playback clock and the color controls apply before widgets are drawn. Saved values are remembered per effect and display in `wallpaper-settings.ini` beside the executable.

## Start from a sample

1. Copy `01-ripple-shader` into `effects` and give the copy a new folder name, such as `my-ripples`.
2. Open `effect.ini` in a text editor and change `name` to the label you want in the menu. The optional `description` appears in the activity log when you select the effect.
3. The ripple sample declares a ring frequency control in `effect.ini`. In `effect.hlsl`, `asset_params.x` reads it and `2.2` is the default animation pace. The `float3` values represent red, green, and blue in the range 0 to 1.
4. Click **Reload Files**, select your new effect, and click **Start**. While it plays, save edits and click **Reload Files** again to preview them.

## Files and shader inputs

| File | Role |
| --- | --- |
| `effect.ini` | UTF-8 settings with `name`, `renderer`, `description`, and optional `param.<id>` declarations. |
| `effect.hlsl` | HLSL source with `vertex_main` and `pixel_main` entry points for Direct3D 11 Shader Model 5. Copy the sample vertex shader for a full-screen effect. |
| `image.png` | Texture for `renderer=image`. See `02-animated-image` for the texture and sampler declarations and try replacing its PNG. |

Use `renderer=shader` for procedural drawing or `renderer=image` for an image-based effect. The app binds `Frame` at `b0` with the monitor resolution in pixels and elapsed playback time in seconds. Keep the constant buffer layout from the samples. In the pixel shader, `position.xy / resolution` gives normalized coordinates with the origin at the top left. Return an RGBA color with alpha 1 for an opaque wallpaper. For image effects, the app binds the PNG at `t0` and a linear clamp sampler at `s0`.

## Declare custom controls

Add up to four `param.<id>` lines to `effect.ini`. The editor uses their declaration order for the four components of `asset_params`. The app saves choices by ID, so you can reorder controls if you update the shader to match. Use a stable ID made of letters, digits, underscores, or hyphens.

```ini
param.spacing=Ring frequency|int|12|120|48
param.glow=Show glow|bool|true
param.palette=Palette|choice|Blue,Green,Amber|0
```

Integers specify minimum, maximum, and default. Booleans specify `true` or `false`. Choices specify comma-separated labels and a zero-based default index. HLSL receives integers, `0` or `1` for booleans, and zero-based indexes for choices. Unused components are zero. The sample's `b0` layout is `float2 resolution`, `float time`, `uint reserved`, `float4 reserved_color`, and `int4 asset_params`.

Each shader file compiles on its own. Put helper functions in that file. Use the activity log to find shader errors. If an edit fails to compile during playback, the last successful version keeps playing.

## Edit an existing effect

The folders under `effects` contain the original shaders and artwork. Aurora and Jellyfish have an extra `geometry.hlsl` file whose buffer layout matches the app's Rust simulation. Slow Fire has a shader and three PNG files for the logs, occlusion mask, and flames. Use **Reload Files** after editing any of these files. Changes to the Rust simulations themselves require a new application build.
