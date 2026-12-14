# Installation

Download available packages from [GitHub Releases](https://github.com/forby-dev/forby/releases).

| Platform | Package |
| --- | --- |
| Windows x64 | NSIS installer (.exe) |
| Linux x64 | Portable archive (.tar.gz), built on Ubuntu 24.04 |
| macOS / Android | In development; check Releases for availability |

## Windows

Download the Windows x64 installer and follow the installation prompts.

## Linux

Extract the archive and run the `forby` executable inside it. Keep the bundled `xray/` directory alongside the executable.

System proxy integration currently targets GNOME. TUN may require polkit and administrator permissions.

## Verify the download

Compare the SHA-256 digest of your package against `SHA256SUMS.txt` from the same release.

::: warning
Current releases are experimental. A successful build does not guarantee every connection mode works on every device.
:::

Continue to [Connecting](./connect.md).
