# Collecta

[![CI](https://github.com/GeoLang/collecta/actions/workflows/ci.yml/badge.svg)](https://github.com/GeoLang/collecta/actions)
[![License: AGPL-3.0](https://img.shields.io/badge/License-AGPL--3.0-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2024_edition-orange.svg)](https://www.rust-lang.org/)

Collecta is a field data collection server and form library. It imports
XLSForm definitions, validates and stores submissions in SQLite, and serves
ODK Collect over OpenRosa. The CLI can queue submissions offline.

## Quick Start

From a checkout with Rust and OpenSSL installed:

```sh
COLLECTA_JWT_SECRET="$(openssl rand -hex 32)" cargo run -p collecta-server
```

The server listens on port 3000 by default. Try the
[site inspection example](docs/reference.md#create-a-form) to create a user,
sign in, and create and list a form. Tagged releases publish
`ghcr.io/geolang/collecta`.

## Documentation

- [Container setup and form creation](docs/reference.md#quick-start)
- [XLSForm import](docs/reference.md#xlsform-import) and [ODK Collect setup](docs/reference.md#openrosa-odk-collect)
- [REST API](docs/reference.md#rest-api) and [offline sync](docs/reference.md#sync-protocol)
- [Publishing submissions to Ptolemy](docs/reference.md#publishing-to-ptolemy)
- [GitHub Pages](https://geolang.github.io/collecta/)

## License

AGPL-3.0-or-later, see [LICENSE](LICENSE).

Copyright (C) 2026 Grok Image Compression Inc.
