# Create a desktop widget

Widgets appear on the selected displays when wallpaper playback starts. The app draws them over the visual effect on the surface behind the Windows desktop icons. The clock defaults to 24-hour local Windows time with seconds and keeps ticking when you pause the wallpaper. **Stop** removes the wallpaper and widgets together.

In Settings, choose a display and click a widget on the map or choose it from the **Widget** list. Drag to position it. Double-click it or choose **Configure widget** to edit exact pixel values or replace it with an installed widget that is currently hidden on that display. Both changes preview before saving. Select a widget from the list and click **Remove widget** to remove it from that display. **Add widget** restores its saved layout and options. Layout and visibility overrides live in `wallpaper-settings.ini` beside the executable. The manifest supplies the defaults for new displays and layouts.

## Start from the clock

1. Open the `widgets` folder beside the executable you run. Copy the `clock` folder and rename the copy, for example to `my-widget`.
2. Edit `widget.ini` in the copy. Give it a new name and change its corner or offsets so it has space.
3. Edit the `widget_pixel` function in `widget.hlsl`. Try changing the `ink` colors first.
4. Click **Reload Files**. The app draws new or changed widgets while playback is active. Read the activity log for shader messages. An edit that fails to compile leaves the previous version of that widget visible.

## Widget settings

Use UTF-8 text with one `key=value` per line.

| Key | Values |
| --- | --- |
| `name` | A display name for the widget list and map. |
| `enabled` | `true` or `false`. Sets initial visibility for displays without an override. |
| `anchor` | `top-left`, `top-right`, `bottom-left`, or `bottom-right`. |
| `width`, `height` | Positive size in device-independent pixels. |
| `offset_x`, `offset_y` | Nonnegative margins from the chosen default corner in device-independent pixels. In Settings, X and Y are editable display pixels with positive left/top and negative right/bottom offsets. |
| `param.<id>` | Up to four custom controls declared in order. |

The clock declares a format picker and a seconds checkbox using these lines in `widget.ini`.

```ini
param.format=Time format|choice|24-hour,12-hour|0
param.seconds=Show seconds|bool|true
```

Use `Label|int|min|max|default` for a number, `Label|bool|true` or `false` for a checkbox, and `Label|choice|First,Second|0` for a picker. Choices use zero-based indexes. The shader receives `0` or `1` for a checkbox. IDs use letters, digits, underscores, or hyphens. Keep IDs stable for saved settings and match the declaration order to the shader components.

Folders draw in alphabetical order. If two widgets overlap, the later folder draws on top.

## Shader inputs

Use the clock's `widget_vertex` and `widget_pixel` entry points with Direct3D 11 Shader Model 5. The vertex entry draws a triangle inside the widget's viewport. The pixel entry receives normalized `uv` coordinates with the origin at the top left. Return premultiplied RGBA for correct blending. For example, `float4(rgb * alpha, alpha)` draws color at the given opacity, and `float4(0, 0, 0, 0)` leaves the wallpaper visible.

| Buffer | Layout |
| --- | --- |
| `b0` | `float2 resolution` for the full display in pixels, `float time` for wallpaper playback in seconds, and `uint reserved`. |
| `b2` | `float2 widget_size` for the viewport in pixels, `uint2 reserved`, `uint4 local_time` for hour, minute, second, and millisecond, and `int4 asset_params` for custom values in declaration order. |

Widgets redraw with normal wallpaper playback and approximately once per second when paused. The app supplies time and layout to the shader. This format supports drawing widgets such as clocks, timers based on playback time, and decorative overlays.
