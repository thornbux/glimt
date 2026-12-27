# Buttons over the image

## Why

With the mouse alone there is no button for the next image: the toolbar's arrows go back and
forward between folders. In full screen there are no buttons at all, also not for the zoom.

## Approaches

- **A, chosen by the maintainer:** Previous and Next at the sides of the image, and the zoom in a
  bar at the bottom in full screen only, as the toolbar has it in the window.
- B: all in one bar at the bottom. One place, but smaller buttons over the middle of the image.
- C: Previous and Next alone. The least code, but still no zoom in full screen.

## What it does

- They show while the pointer has moved over the image in the last two seconds, and stay while it
  is on one of them. Nothing is drawn again while the pointer is still.
- Previous and Next always change the image, also a zoomed one, where the arrow keys move the view.
  An end of the list has no button that way, but its place still takes the click. A slideshow has
  both.
- Clicks on a button never turn full screen on or off, as a double click on the image does,
  also when the first of two quick clicks reaches the end of the list.
- None in a kiosk, while cropping, with a dialog open, or in an area too small for them.
- The zoom's bar lies over the place of the film strip, which shows with the pointer near the bottom.
- One setting, `image_buttons`, on by default, in Preferences → Image.
