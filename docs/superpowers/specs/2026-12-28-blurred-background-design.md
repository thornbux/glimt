# A blurred copy of the image behind it

## Why

An image with another shape than the window has black fields beside it. A blurred, dark copy of the
image there gives the window the image's own colours, as music and TV programs do.

## Approaches

- **A small copy made in the decode worker, chosen:** 64 pixels on the longest side, blurred, and
  stretched by the graphics card. It is made of the pixels already decoded, beside the histogram, so
  the setting needs no new decode when it is turned on.
- A blur in a shader: sharper control, but code for the graphics card that Glimt does not have.
- The thumbnail, darkened: nothing to make, but sharp enough to disturb, and not always there.

## What it does

- Behind one image, in the window and in full screen, at a quarter of its brightness. The maintainer
  chose that over 45 %, which draws more attention from the image.
- It turns with the image, fades with it in a slideshow, and stays while the next image is decoded,
  except for a video with no thumbnail yet, which has the background colour until its first frame.
- The background colour stays for a transparent image, which the copy would shine through, for several
  panes and Compare, and on the projector.
- One setting, `blurred_background`, in Preferences → Look, off by default: a neutral ground is best
  for judging an image, and an update changes nobody's window.

Measured with a 12 MP photo in a 1280×800 window, six starts each: 162 MB (RSS) with it on and
162–164 MB with it off, and the first image after 237–261 ms on and 241–326 ms off, no difference.
