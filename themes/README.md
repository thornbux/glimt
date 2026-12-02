# Glimt themes

Each `.theme` file here is a theme for [Glimt](../README.md). The ones in this folder are built
in; to add another, save its file in `~/.config/glimt/themes/` and choose it in
View → Theme (or Preferences). View → Theme → Save as Theme… writes the look shown now as a file
to start from.

A theme is `key=value` lines; `#` starts a comment. Every key may be left out: the light or
dark style and the accent colour then follow the desktop, the rest Glimt's defaults.

| Key | Value | What |
|---|---|---|
| `dark` | `true` or `false` | Dark or light style |
| `accent` | `#rrggbb` | Selection, links, toggled buttons; darkened or lightened only as far as their text needs to read (4.5:1) |
| `panel` | `#rrggbb` | The file list, toolbar and panels |
| `window` | `#rrggbb` | Dialogs and menus |
| `field` | `#rrggbb` | Text fields |
| `faint` | `#rrggbb` | The days of Pan view's calendar (striped rows are worked out from `panel`, `window` and `text`) |
| `hover` | `#rrggbb` | A button under the pointer |
| `active` | `#rrggbb` | A button being pressed |
| `border` | `#rrggbb` | Edges of windows; when set, of fields and buttons too |
| `text` | `#rrggbb` | Text, except on the selection (black or white, whichever reads on the accent) and on a button while it is pressed |
| `radius` | `0`–`20` | Roundness of corners |
| `text_size` | `10`–`24` | Body text in points; the rest in proportion |

High Contrast (white on black) and High Contrast Light (black on white) are meant for low vision.
Themes are welcome as pull requests.
