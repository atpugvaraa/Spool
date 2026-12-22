# Where the engine came from

`engine/` began as a copy of [storytold/figcraft](https://github.com/storytold/figcraft), the
ArtCraft Team's open-source Rust design editor. Spool changes it freely and no longer pulls from
upstream.

| | |
|---|---|
| Imported revision | `5d9000fb51f9f57c79f9e705cb4f5b2bf853c428` (0.20.0, 2026-12-12) |
| First imported | `9e28e119548745adf9dbf09e96588ce79a9d83d9` (0.6.0, 2026-10-17) |
| License | MIT **OR** Apache-2.0 (dual) |

Upstream's egui frontend, desktop, web and command-line apps, AI agent crate, docs and release
tooling were removed when Spool took ownership. The last Spool commit that holds them is
`95a48b412`, under `vendor/figcraft/`.

## Licensing

Figcraft is `MIT OR Apache-2.0`, the same license Spool releases under. Spool
inherits whichever option is chosen.

- `LICENSE-MIT` and `LICENSE-APACHE` in this directory are the upstream license
  texts and must be preserved verbatim in any redistribution.
- `NOTICE` and `ATTRIBUTION.md` describe upstream third-party material and are
  reproduced here from upstream.
- **The ArtCraft name, wordmark and logos are trademarks of
  the ArtCraft Team, are *not* open source, and are not covered by the upstream
  license.** Spool does not redistribute or use them. They are not in this tree.
- Upstream's optional embedded fonts (`CRAFT_FONTS_DIR`) are **not** included;
  Spool relies on system fonts. See upstream `NOTICE` for the font licenses that
  would apply if that build input is ever adopted.

Figcraft's `.fig` importer/exporter (`crates/format/src/fig/`) is an
independent reverse-engineering effort against the public `.fig` container
format. It is flagged for legal review before any public Spool release.