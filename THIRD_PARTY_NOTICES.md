# Third-party notices

panel-lib-gpui is MIT-licensed (see LICENSE). It includes or links the following, under their own licences.

| Component | Where | Licence |
|---|---|---|
| [gpui](https://github.com/zed-industries/zed/tree/main/crates/gpui) (Zed Industries) | `native/vendor/gpui`, with local patches | Apache-2.0 (`native/vendor/gpui/LICENSE-APACHE`) |
| [gpui-component](https://github.com/longbridge/gpui-component) (Longbridge) | `native/vendor/gpui-component`, with local patches | Apache-2.0 (`native/vendor/gpui-component/LICENSE-APACHE`) |
| [gpui-kit-assets](https://crates.io/crates/gpui-kit-assets) / [Lucide](https://lucide.dev/) icons | Bundled via `gpui-kit-assets` crate | Apache-2.0 (crate); ISC, and MIT for Feather-derived icons (`native/crates/panel_host/assets/LICENSE-Lucide.txt`) |
| [xattr](https://github.com/Stebalien/xattr) | `native/vendor/xattr`, with local patches | MIT or Apache-2.0 (`native/vendor/xattr/LICENSE-*`) |
| [Inter](https://rsms.me/inter/) font | `native/crates/panel_host/assets/fonts` | SIL Open Font License 1.1 (`LICENSE-Inter.txt`) |
| [OpenMono](https://openmono.com) (Anomaly; built on Iosevka) | `native/crates/panel_host/assets/fonts`, subset to Latin and symbols | SIL OFL 1.1 (`LICENSE-OpenMono.txt`) |
| [Font Awesome Free](https://fontawesome.com/) solid font | `native/crates/panel_host/assets/fonts` | SIL OFL 1.1 for the font, CC BY 4.0 for the icons (`LICENSE-Font-Awesome.txt`) |

The native library also links other Rust crates from crates.io under their own (mostly MIT / Apache-2.0) licences;
`native/Cargo.lock` lists them. No GPL-licensed Zed crates are used.

Minecraft is a trademark of Mojang AB. This project is not affiliated with Mojang or Microsoft.
