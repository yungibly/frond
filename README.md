# frond

A terminal reader for old books.

It opens on words. Each day there is a new leaf: a few lines that somebody wrote on this very date, in a diary, a letter, a ship's log, or a novel told in dated entries. It says when, and not who. Press `enter` to find out, and the book opens at that page. Looking into a book this way never loses your own place in it, and one you don't have goes on the shelf only if you read on. `←` and `→` turn to others written on the same day. Below are your own books, and each speaks for itself when you come to it: the words where you stopped, or the ones it begins with.

Search the Project Gutenberg catalog, nearly eighty thousand books in more than fifty languages, pull one, and read it a page at a time. `hugo in french` finds him in French, and with nothing typed there are a few things to go looking for. A catalog more than a month old is replaced when you next look in it. Books stay on disk once pulled, and frond remembers your place. Illustrations show in terminals that support the kitty graphics protocol, and so do the pictures on pages from the web, which are otherwise drawn in blocks.

Or press `r` and be handed something you didn't ask for. It may be a page from the old hand-made web, by way of [Wiby](https://wiby.me), shown the way it was made, with its own colours, tables, pictures and links. It may be a picture from the open collection of the [Cleveland Museum of Art](https://www.clevelandart.org), hung by itself on a dark wall with a small label. It may be a poem, by way of [PoetryDB](https://poetrydb.org), with a page to itself. Or it may be a day out of somebody's life, which comes even when there is no network. Wander on from there, press `r` for another, or `k` to keep one on the shelf.

In a book, every word is a door. Press `f`, move to one with the arrows or point at it with the mouse, and press `enter` to follow it: to the other books on your shelf that use it, to people who wrote it on other days, to old pictures and poems, and out to the hand-made web. `q` walks you back the way you came. Or press `k` to keep the sentence the word is in. The cat remembers what you keep. Stroke it with `p`, and it brings a line back.

The page fills the window and nothing else is on it. To make the type larger, zoom your terminal: the page follows, and a wide window shows two pages side by side. Press `?` in a book for the keys.

```
brew install yungibly/tap/frond
frond
```

Or, with Rust installed, `cargo install --git https://github.com/yungibly/frond`.

frond was called leaf at first. The first time you open it, your books and your places in them come along.

`frond today` prints one of the day's leaves and nothing else, which is a pleasant thing to find at the top of a new terminal. Put it at the end of your shell's startup file.

The lines were chosen by hand from some two hundred books at Project Gutenberg, and come inside the program. Nothing goes over the network until you ask for something. Following a word sends that word to Wiby, PoetryDB and the Cleveland Museum of Art, and your books and what you keep never leave your machine.
