# Changelog

All notable changes are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/).

## [Unreleased]

### Added
* Seven-step wizard: start, basics, boot screen designer, system/kernel settings, virtual-machine testing, USB export, share recipes.
* OSKit kernel and boot program in Rust for Intel/AMD and ARM64, with an optional standalone mode (own keyboard and serial drivers, Intel/AMD only).
* Linux-based systems (BusyBox) for both CPU types; import any ISO to test or copy to USB.
* QEMU testing with serial log, snapshots and restart-fresh.
* USB writing with drive filtering, typed confirmation and read-back verification.
* GitHub workflow building Windows, macOS (Apple Silicon and Intel) and Linux (x64 and ARM64) downloads.
