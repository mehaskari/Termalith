Built-in Unix commands for Windows (M-015 step B, ADR-046).

The Windows release builds put Microsoft Coreutils (MIT,
https://github.com/microsoft/coreutils) here as coreutils.exe, downloaded
at a pinned version and checked against its SHA-256 by
scripts/fetch-coreutils.ps1. Its license and notices are in
website/docs/third-party.md. Other builds ship only this file; Termalith
then uses installed tools instead.
