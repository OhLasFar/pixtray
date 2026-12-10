# Landing page (L2)

One static page: `index.html` + `assets/`. No build step, no script, no
tracker, no external request (fonts are the system ones). It follows
the system light or dark mode.

Preview: open `site/index.html` in a browser. `{{TAG}}`, `{{VERSION}}`
and `{{SIZE}}` stay as is locally; the deploy fills them in.

## Publish

Published on GitHub Pages: https://ohlasfar.github.io/pixtray/ .
`.github/workflows/pages.yml` deploys `site/` on every push to `main`
that touches it (no build step). A custom domain can come later (E3);
then update the `canonical`, `og:url` and `og:image` URLs.

Each release refreshes the page by itself: publishing a release starts
the workflow again on `main`, which fills `{{TAG}}`, `{{VERSION}}` and
`{{SIZE}}` (installer size in MB) from the latest published release.
Pre-releases are not "latest", so they leave the page alone.

## Still to do

- **Hero demo (20 s)**, recorded with PixTray itself (Video in the
  capture overlay), English UI, demo data only:
  1. A small web app shows an error after "Continue".
  2. `Ctrl+Print Screen` on the error, then a second capture of the form.
  3. Gallery: select both > Bundle (the path is copied).
  4. Paste into Claude Code: "this is the bug" + the bundle path.
  5. The agent reads the bundle, names the cause, and annotates the
     capture back (box on the error, numbered steps).
  Export `assets/demo.mp4` (and a GIF fallback), then swap the hero
  `<img>` for the commented `<video>` in `index.html`.
- **Screenshots**: `assets/*.png` are the English ones from
  `docs/images` (synthetic demo data, English interface, dark theme).
  The French ones stay in `docs/images/fr` for `README.fr.md`.
- **Comparison table**: re-check every cell the week of the launch (L3).
