# Themes

Choose **Settings > Look > Theme**. The Default theme follows your choice of Dark,
Light or System. Other themes have their own light or dark colours. For the older layout, see
[Themes in 0.11.1](https://github.com/candygoogy/featherplay/blob/v0.11.1/docs/themes.md).

Built in and your own themes are by [babaruh](https://github.com/babaruh)
([#28](https://github.com/candygoogy/featherplay/pull/28)).

## Built in

| Theme | Light or dark | Accent |
|---|---|---|
| Default | As Appearance | From the cover |
| Catppuccin Mocha | Dark | Mauve |
| Catppuccin Latte | Light | Mauve |
| Dracula | Dark | Purple |
| Nord | Dark | Frost |
| Gruvbox Dark | Dark | Orange |
| Gruvbox Light | Light | Orange |

**High contrast** is a switch under the themes. It is black and white, dark or light as
Appearance says, with a yellow accent on dark and a deep blue one on light.

While a list or discussion loads, the shapes that mark its rows let the background
colour show through. High contrast adds an outline. Quick reads skip the shapes.

The [built-in palettes](../apps/featherplay/src/ui/theme/palette.rs) adapt each theme's
colours for readability. featherplay can adjust the accent's lightness for contrast.

Under **Accent**, choose **From the cover**, a fixed colour or **Custom…**. For a custom one
the window follows as you drag, and the row shows the colour that you get in the dark and in
the light, each with its code. A theme with an
accent of its own has it as the first choice, **From the theme**. High contrast always uses
its own accent. While a Windows contrast theme is on, its colours are used and the row says so.

On Windows 11 22H2 or later, [Mica and Mica Alt](features.md#make-it-yours) work with the Default
theme. Other themes use a solid background and keep your choice for when you switch back.
If your selected theme file is missing or can't be read, the window uses the Default
colours on **Solid** until you repair the file or choose Default.

## Your own

Beside **Theme** in **Settings > Look**, choose **Open folder**.
featherplay creates the folder if needed. If it has no theme yet, it gets `example.toml`,
which names every colour you can set. Files that are there stay as they are.

| System | Folder |
|---|---|
| Windows | `%APPDATA%\featherplay\themes` |
| Linux | `~/.config/featherplay/themes` (or `$XDG_CONFIG_HOME/featherplay/themes`) |
| macOS | `~/Library/Application Support/featherplay/themes` |

With `FEATHERPLAY_HOME` set, it's `config/themes` in that folder. Save the following as
`pink.toml`, choose **Reload** and select **Pink Mocha** among the themes.

```toml
name = "Pink Mocha"
extends = "catppuccin-mocha"
accent = "#F5C2E7"
```

- `extends` starts from `catppuccin-mocha`, `catppuccin-latte`, `dracula`, `nord`,
  `gruvbox-dark`, `gruvbox-light`, `default-dark`, `default-light`, `high-contrast-dark`
  or `high-contrast-light`.
- Without `extends`, give every colour below and `dark = true` or `false`.
- `name` is what Settings calls the theme. Without it, that is the file name without `.toml`.

With only `extends` and an optional `name`, the file follows the built-in theme,
including its new colours. As soon as you set a colour or `dark`, featherplay uses
the original palette as the base so existing custom themes keep their colours.
That first edit can change more than the colour you set.

Write colours as `"#RRGGBB"` or `"#RGB"`. Keys accept `-` or `_`.

| Key | What |
|---|---|
| `ground` | The page |
| `sidebar` | The sidebar and the row at the top, which frame the page |
| `bar` | Panels and the player bar |
| `card` | Raised surfaces |
| `menu` | Menus, dialogs and tips |
| `toast` | Messages over the player bar |
| `field` | What you can type in |
| `cover-empty` | A cover that is missing or loading |
| `text1`, `text2`, `text3` | Text, from the most to the least prominent |
| `solid`, `on-solid` | Filled buttons and their text |
| `ink` | Borders, hover and selection |
| `accent` | Progress, the playing marks, focus |
| `error` | Errors |
| `ok` | Something working: the dot under **Draw with** |

With `extends`, leave out `sidebar`, `menu`, `toast`, `field`, `cover-empty` or `text3` and
featherplay works them out from the other colours.

featherplay looks at the folder when it starts, when you open **Settings > Look**, when its
window comes back from the tray or the taskbar, and on **Reload**. It reads the files again
only if one was added, removed or changed. A file can be up to 64 KB.

A file that can't be used has no tile. A line under the themes names it. Choose ⓘ beside
**Theme** to see which keys, colours or values to fix. If it
is the theme you chose, the Default theme shows until the file is right.

### Contrast

Aim for at least 4.5:1 between:

- `text1`, `text2` or `text3` and each of `ground`, `sidebar`, `bar`, `card`, `menu`, `toast`
  and `field`;
- `accent` and each of `ground`, `sidebar`, `bar`, `card` and `menu`;
- `on-solid` and `solid`, and `error` and `toast`.

You can still use a theme that misses one of these. Settings then says that it is hard to
read in places. Choose ⓘ beside the warning under the theme tiles to see where and by
how much. featherplay makes such colours a little lighter or darker where it can.
It doesn't use a surface on which no text could be read.
