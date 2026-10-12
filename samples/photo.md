# A walk by the lake

This file exists to try emi's pictures. In a terminal that draws kitty
graphics, the photo below is drawn under its caption; anywhere else it is a
placeholder, and `Alt-I` names the file it points at.

![A lake under mountains, early in the morning](photo.jpg)

The picture is scaled to the window: as wide as it is, up to the window's
width, and at most half the window tall. Scroll with the arrows and it
scrolls with the text, cropped at the top of the window. `Alt-V` splits the
window and the photo appears in both halves. `Ctrl-T` opens the outline over
it and it goes away until the outline closes.

## What a missing picture looks like

![This one does not exist](nope.png)

A file that is not there stays a placeholder, and `Alt-I` on it says why.

## What a remote picture looks like

![emi never fetches this](https://example.com/far-away.jpg)

A URL is never fetched, by design: a document should not reach out to the
network because it was opened.

## The rest of the document, for scale

- [ ] press `Space` to tick this
- [x] this one is done
- a plain item

| what | key |
| --- | --- |
| help | `Ctrl-?` |
| quit | `Ctrl-Q` |

```rust
fn main() {
    println!("the code block pans with Left and Right when it is wider than the window");
}
```

> [!TIP]
> `Enter` opens the source of this file; `Esc` comes back to the rendering.
