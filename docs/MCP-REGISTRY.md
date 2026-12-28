# AppWrap MCP Registry listing

AppWrap 1.17.1 is an offline-first Windows 11 x64 installer authoring application with a local MCP server. This listing describes the existing stable release; it does not publish a new application or offer a hosted MCP endpoint.

## Install and connect

1. Download the [stable v1.17.1 release](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.17.1). Use the MSI or the PortableApps package. Verify the downloaded asset against the matching SHA-256 below before opening it.
2. Install or extract to a location you choose.
3. Configure an MCP client to start the actual installed or extracted executable with the single argument --mcp. The [release-specific MCP reference](https://github.com/SeanShaffer88/AppWrap/blob/v1.17.1/docs/MCP.md) includes configuration examples, protocol versions, and the full 32-tool reference.

| File | SHA-256 |
| --- | --- |
| AppWrap-v1.17.1-x64-Setup.msi | 35ad346e642d98bb425617a89837a05a50bc0034c92a745c1218d913094fb5af |
| AppWrap-v1.17.1-x64-Portable.paf.exe | 0193882a87fe2c272b4b2ceb0c6e78e74fc4d4e06daa6a9082f74a40c50abaab |

There is no standalone MCP package; this is a custom installation path. MCP uses local standard input/output. No subscription or hosted MCP service is required. Nothing is uploaded by its local telemetry feature. Optional update and signing workflows have their own requirements.

## What tools can do

AppWrap has 32 tools, including package validation, source inspection, installer compilation, preview, verification, and broad access to CLI commands.

**This is not a read-only server or an operating-system sandbox.** Compiling writes output; installation, uninstallation, updates, rollback, signing, file export and finish actions can modify the host or launch programs. Explicitly authorize those actions separately, inspect the target paths, and use preview or dry-run where supported. The ordinary CLI approval flags are still required for privileged actions and plugins. Headless mode refuses elevation rather than opening UAC.

Only use trusted installers, source files, keys, and clients. Do not expose the local server to untrusted remote clients or provide credentials in tool arguments. Closing stdin stops the server.

## Maintainer publication

The manual registry workflow publishes metadata only, for the already-released exact tag v1.17.1. It uses the official registry publisher with GitHub OIDC (no long-lived token). It refuses a different release, duplicate listing, or execution on another branch. To publish a future version, review its release and deliberately update both the manifest and the fixed workflow checks; do not retag this release.

Registry documentation: [custom installation path and manifest](https://github.com/modelcontextprotocol/registry/blob/v1.8.1/docs/reference/server-json/generic-server-json.md), [automating publishing](https://modelcontextprotocol.io/registry/github-actions).
