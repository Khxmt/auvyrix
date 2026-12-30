# Security Policy

Auvyrix is a Windows desktop music player (Rust + Tauri 2, Svelte frontend in
WebView2). It parses untrusted input by design: local audio files and their
tags and artwork, playlist files, and metadata and files fetched from
streaming sources. That parsing, and the boundary between the webview and
Rust, is the security surface.

## Supported versions

Only the current release line is supported. There is one maintainer and no
backporting.

| Version   | Supported          |
| --------- | ------------------ |
| 2.5.x     | :white_check_mark: |
| < 2.5.0   | :x:                |

If you are reporting against an older version, state that in the report, but
expect the fix, if any, to land in a current build.

## Reporting a vulnerability

**Do not open a public issue for a security problem.**

Report privately through GitHub private vulnerability reporting:

<https://github.com/Khxmt/auvyrix/security/advisories/new>

Maintainer note: this link works only once private vulnerability reporting is
enabled for this repository (Settings → Security → Private vulnerability
reporting). Until it is enabled, that page is not a usable reporting channel.

Please include as much of the following as you can:

- Auvyrix version and Windows version (including build, if you know it)
- What the problem is, in concrete terms: which input, which component, and
  what happens (crash, out-of-bounds read/write, arbitrary file access,
  credential disclosure, code execution, denial of service)
- Steps to reproduce, or a minimal proof of concept
- The impact you believe it has, and any suggested fix if you have one

For a crashing input file, a small generated sample that reproduces the
crash is worth more than a description. Do not attach copyrighted audio, and
do not attach credentials, tokens, or a real client's ID. If a sample must be
large or sensitive, say so in the private report instead of attaching it
publicly anywhere.

Logs help too: set `AUVYRIX_LOG=info`, start Auvyrix, reproduce, and include
the log in the private report. Logs can contain absolute paths from your
library and recent track titles — remove anything you do not want shared
before sending them, even privately.

## What is in scope

Reports against the shipped application, in particular:

- **File parsing** — audio decoding (Symphonia), tag reading (lofty), and
  artwork decoding. Artwork is size-checked and dimension-capped *before*
  decode, and tag lengths are not trusted; bypasses of those limits are in
  scope.
- **The webview boundary** — Tauri commands and capabilities
  (`src-tauri/capabilities/`), the Content Security Policy in
  `tauri.conf.json`, and the asset protocol. The asset scope is widened at
  runtime only to the artwork cache, the photo caches, and the music folders
  the user configured — never to `**`. Anything that lets the webview read
  files outside that scope, or run script the CSP forbids, is in scope.
- **Streaming and downloads** — network input is untrusted: bounded requests,
  saved-file naming derived from remote names nobody vouched for, and
  checksums that come from the same server as the file (a consistency check,
  not a trust anchor). Path traversal, unbounded reads, or writes outside
  the chosen download folder are in scope.
- **Secrets handling** — third-party client IDs and similar secrets belong
  in Windows Credential Manager (`src-tauri/src/os/credentials.rs`), never
  in the repository, settings files, or logs. Disclosure of them is in
  scope; a report that requires the reporter to have published their own
  secret first is not.

## Out of scope

- Problems that require already having arbitrary code execution or
  administrator rights on the machine
- Denial of service that requires physical access or control of the audio
  device or driver
- Reports against dependencies with no path to affect Auvyrix as shipped —
  please still report the upstream issue upstream
- Absence of a feature, including unsigned builds, automatic updates, or a
  sandbox; these are gaps, not vulnerabilities

## Handling

This is a single-maintainer project, so there is no guaranteed response
time and no bug bounty. Reports are handled on a best-effort basis in this
order of priority:

1. Private reports that put other users' machines or data at risk
2. Crashes from malformed files reachable through normal use (opening a
   file, scanning a folder, playing a stream, importing a playlist)
3. Everything else, including hardening suggestions

Fixes are published in a release with release notes that credit the reporter
unless they ask not to be named. Please give a fix a chance to ship before
disclosing details publicly, and do not open a public issue to follow up on
a private report.
