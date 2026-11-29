Built-in X server for Windows (M-014 step B, ADR-047).

The Windows release builds put yserver (MIT, https://github.com/joske/yserver)
here: yserver.exe with its xkb keyboard data and licenses, downloaded at a
pinned version and checked against its SHA-256 by scripts/fetch-yserver.ps1.
Its licenses are in website/docs/third-party.md. Other builds ship only this
file; Termalith then starts an installed VcXsrv or Xming instead.
