The source code for my blog: [rodrigodd.github.io](https://rodrigodd.github.io/)

The site is built by a small static site generator written in Rust, in `src/`.

# Running locally

You need [Rust](https://rustup.rs/). Then:

```
cargo run -- serve
```

This builds the site, serves it on http://localhost:4000, and rebuilds and
reloads the page whenever a file changes. Use `--bind <ip>` (repeatable) and
`--port <port>` to listen on other addresses, e.g. `cargo run -- serve --bind
0.0.0.0` to open the site from another device on the network.

To only build the site into `_site/`, run `cargo run --release -- build`. Add
`--deny-warnings` to fail if the build has any warnings, as CI does.

Both commands minify the generated CSS; pass `--no-minify` to keep it
readable.

# Organization

- `site.toml`: site configuration (title, URL, social links, ...).
- `posts/`: the blog posts, in Markdown. The file name is `YYYY-MM-DD-slug.md`,
  and the post URL is `/YYYY/MM/DD/slug.html`, using the `date` from the front
  matter. Link to another post using its file name, e.g.
  `[part 1](2022-10-16-bf_compiler-part1.md)`. Don't change the `date` or the
  file name of a published post: they define its URL and its id in the feed, and
  feed readers would show it as a new post.

  Footnotes go in a list at the end of the post by default. With `footnotes:`
  in the front matter they are rendered where their definition is written,
  after the block before it: `inline` (an aside), `fold` (a `<details>`), or
  `sidenote, inline` / `sidenote, fold` (in the right margin on wide screens,
  falling back to the second option). Warnings point at footnotes that would
  end up away from their reference; see `src/footnotes.rs`.
- `code/`: reference code of posts, as git submodules (clone with
  `--recurse-submodules`, or run `git submodule update --init`). A post points
  to one with `source: code/<repo>` in its front matter (optionally at a
  revision, `source: code/<repo>@main`; `HEAD` by default), and a code block names
  the file it comes from, at an optional commit, with
  ```` ```rust source="src/main.rs@Blinking an LED" ````. The commit is named by
  its subject, looked up in the history of that revision, so rewriting
  that history doesn't break the post (a hash or tag also works). The block gets a header with
  the path, linking to the file on GitHub at the lines the snippet was found at
  (or at `lines="10-25"`). A warning is printed if the file or snippet isn't
  found; see `src/code_source.rs` for how snippets are matched.

  A `console` block with ```` ```console source="<dir>@<commit>" ```` can be
  regenerated with `cargo run -- console posts/<post>.md` (`--check` to only
  report changes, `--line <n>` for a single block): its `$ ` commands run with
  `sh` in `<dir>` of a temporary checkout of the commit, and their output
  replaces the lines after them. Hidden commands, like a build before
  `readelf`, are written as `# $ cmd`: they run, but are not rendered. See
  `src/run_console.rs`.

  A long code block can be collapsed with ```` ```rust collapse ````: it is
  shown with a limited height, scrolling vertically, and a button below it
  expands it.
- `pages/`: other pages (Markdown or HTML), with a `layout` in the front matter.
- `templates/`: [minijinja](https://docs.rs/minijinja) templates.
- `sass/`: the stylesheet, including the vendored [minima](https://github.com/jekyll/minima) theme.
- `static/`: files copied as they are (images, favicon, ...).
- `grammars/`: vendored tree-sitter grammars for code highlighting, for
  languages arborium doesn't ship. Compiled by `build.rs`.
- `src/`: the generator:
  - `markdown.rs`: Markdown to HTML, using [comrak](https://docs.rs/comrak);
  - `highlight.rs`: syntax highlighting with [arborium](https://github.com/bearcove/arborium)
    (to support another language, enable its `lang-*` feature in `Cargo.toml`),
    and `highlight/fallback.rs`: hand-written highlighters for languages that
    arborium doesn't support (Brainfuck and Cranelift IR);
  - `code_source.rs`: the headers of code blocks with a `source`;
  - `feed.rs`: the Atom feed;
  - `build.rs`, `serve.rs`: the commands.

The site is deployed to GitHub Pages by `.github/workflows/deploy.yml` on every
push to `master`.
