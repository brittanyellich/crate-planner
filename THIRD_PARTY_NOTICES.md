# Attribution and third-party assets

Planner was originally authored by Brittany Ellich. The standalone repository starts from the Planner files at source revision `2163a662ed5ebbe82add776d069515f062ec4a27`.

The browser bundles Fraunces and Plus Jakarta Sans as WOFF2 files. Both use the SIL Open Font License 1.1. The [font notices](web/weekly/FONT-LICENSES.txt) contain the copyright notices and full licenses. The container copies that file alongside the runtime.

The standalone Planner logo is original geometric artwork created for this extraction. The two PWA PNGs are rasterizations of the same SVG.

Cargo.lock pins the Rust dependencies. Cargo downloads their source from the registry during a clean build. The repository carries no vendored dependency source.
