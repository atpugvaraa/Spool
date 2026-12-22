# Third-party notices

Spool includes code from the open-source projects below. Their licences require these notices to
stay with any copy of Spool, source or built.

## figcraft

`engine/` began as a copy of [storytold/figcraft](https://github.com/storytold/figcraft), and most of
`app/src/engine/` and the interface translations in `app/locales/` are adapted from it. Spool has changed both.

> Copyright (c) 2026 ArtCraft Team and the FigCraft contributors.
> Licensed under the MIT License or the Apache License, Version 2.0, at your option.

The full texts are in [engine/LICENSE-MIT](engine/LICENSE-MIT) and
[engine/LICENSE-APACHE](engine/LICENSE-APACHE). figcraft's own notices are in
[engine/NOTICE](engine/NOTICE) and [engine/ATTRIBUTION.md](engine/ATTRIBUTION.md), and the imported
revision is in [engine/UPSTREAM.md](engine/UPSTREAM.md).

## Libraries

Rust and JavaScript dependencies keep their own licences. They are listed in `Cargo.lock` and
`website/bun.lock`. The interface is built on [GPUI](https://gpui.rs),
[gpui-component](https://github.com/longbridge/gpui-component),
[swiftui-rs](https://github.com/atpugvaraa/swiftui-rs) (a fork of Allui by Philip Kluz) and
[Ely](https://github.com/ELY-Open-Source/Ely-GPUI-Components).
