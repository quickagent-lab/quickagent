---
name: js-libs
description: Use built-in Node.js compatibility modules (fs, crypto, path, url, os, querystring, assert, yaml) and install/reuse pure-JS npm packages directly inside run_js without Node.js installed.
---

# Pure-JS Libraries & Node.js Compatibility in `run_js`

## Built-in Node.js modules (always ready via `require(...)`)
- `require("fs")` / `require("node:fs")` / `require("fs/promises")`: permission-guarded shim backed by `io.*` (`readFileSync`, `writeFileSync`, `appendFileSync`, `existsSync`, `statSync`, `readdirSync`, `mkdirSync`, `unlinkSync`, `rmSync`, `renameSync`, `copyFileSync`, and `fs.promises.*`).
- `require("crypto")` / `require("node:crypto")`: `createHash('sha256'|'sha512'|'md5')`, `createHmac`, `randomUUID`, `randomBytes`, `timingSafeEqual`.
- `require("path")`, `require("url")`, `require("os")`, `require("querystring")`, `require("assert/strict")`, `require("yaml")` / `require("js-yaml")`.

## Installing & Reusing Pure-JS npm Packages
- Call `libs.list({})` to inspect already-installed packages.
- Call `libs.install({ package: "dayjs", scope: "user" })` (or `libs.save({ name, code, scope })`) to download/save and smoke-test a pure-JS CJS/UMD bundle into `.quickagent/libs/`.
- Immediately load it in `run_js` or inside `BP.*` / `BP.user.*` modules via `const dayjs = require("dayjs");`.
