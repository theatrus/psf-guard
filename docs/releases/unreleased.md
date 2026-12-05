# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes
- PSF Studio runs on Linux, with X11 or Wayland and a Vulkan GPU driver.
  The release has two downloads. The `.tar.gz` archive's `install.sh` adds
  Studio to the applications menu and registers it for **Open in PSF
  Studio** links. The AppImage runs without installing. Start the AppImage
  with `--mcp` to run its MCP server. See the PSF Studio guide's Linux
  section.
