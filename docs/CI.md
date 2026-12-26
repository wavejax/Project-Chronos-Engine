# CI and release builds

Everything in this fork builds from public sources. The upstream project links a
converter from a private repository and therefore builds its editor there; here
that converter is replaced by [`pcd-core`](../editor/crates/pcd-core/README.md).

| Workflow | Runs | Purpose |
|---|---|---|
| `library-tools.yml` | On changes to the crates or console code | Rust tests on Linux and Windows, the full-size library test, the CD interoperability test, and the `chronos-bulk` program for Windows |
| `editor-windows.yml` | On changes to the editor application, or manually | The complete editor for Windows, as an installer and a portable program |
| `build.yml` | On changes to the editor | Frontend tests |
| `recovery-linux.yml` | Manually | The Linux recovery application |

## What the library tests cover

- **Full-size library:** builds an entry for every game in the bundled table from
  synthetic files, then opens each menu with the catalogue reader that runs on the
  console (`console-mod/hook-src/tests/read_library.c`). It proves that the
  library respects the console's limits, not how fast or stable a real console is.
- **CD interoperability:** converts a synthetic disc with both `pcd-core` and the
  older public `pecd` tool and lets each read the other's result. The tool is
  fetched at a fixed revision for the test and is not redistributed.

No game, BIOS or console data is used or uploaded. Never add such files to a test
or a workflow artifact.

## Releases

Artifacts from successful runs can be downloaded from the Actions page. Nothing is
published automatically. Before publishing a program, test it on a real library
and record the commit it was built from.
