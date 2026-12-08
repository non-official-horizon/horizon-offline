# Milestones

- **Offline Account Manager:** Added an in-game menu to save and switch between offline accounts without restarting Horizon.
- **Portable Windows Launcher:** Added `Run.exe` as the entry point for the portable build. It starts the game without showing a console window and keeps game data in the `game/` folder alongside the bundled `resources/`.
- **Clumps Items and XP together:** Merges nearby compatible item stacks and XP orbs, and removes the XP pickup delay in order to reduce lag.
- **Client Hack Modules:** Press **Right Shift** to open it, left-click a module to toggle it, or right-click to configure its shortcut.
  - **Auto Sprint:** Automatically starts sprinting when moving forward if the game allows it.
  - **Inventory Walk:** Lets you move and jump while your inventory or a container is open.
  - **X-Ray:** Outlines nearby ores through walls in chunks already loaded by the client.
- **Extra Commands:** Added `horizon-command-extras` for commands specific to this fork. These commands are available in single-player and LAN worlds.
  - **`/gm <mode> [player]`** — Changes the game mode. Requires the same permission as `/gamemode` (level 2).
    - **`<mode>` (required):** `survival` or `0`, `creative` or `1`, `adventure` or `2`, `spectator` or `3`. Other values are invalid. Numeric shortcuts are available only with `/gm`.
    - **`[player]` (optional):** A player name or a selector that targets players, such as `@a`. If omitted, the command follows `/gamemode` and uses the executing player when there is one.
    - **Examples:** `/gm 1` sets your own mode to Creative; `/gm survival Alex` sets Alex's mode to Survival; `/gm 2 @a` sets all players to Adventure; `/execute as Alex run gm 3` sets Alex's mode to Spectator.
  - **`/coords`** shows your location only in your chat (e.g. `X: 120, Y: 64, Z: -350 · Nether`). Click the coordinates to copy `120 64 -350`.
  - **`/coords share <player>`** sends your location only to that online player.
  - **`/coords share`** posts your location in world chat for everyone in the LAN session. In single-player, only you see it.
- **Commands by Server:** Added [multiplayer command profiles](docs/native-client.md#commands-by-server) under **Options → Horizon Settings → Commands by Server**. Add commands to autocomplete, hide commands from its list, or append or replace argument suggestions. Profiles are saved as JSON in `<game-dir>/custom-commands/`, can be shared across addresses using aliases, and take effect on reconnect. The server still decides which commands and permissions it accepts.
- **Multiplayer Proxy:** The **Proxy** button at the top right of the Multiplayer server list opens its settings: **No proxy** by default, or an HTTP, HTTPS, SOCKS4, SOCKS4a or SOCKS5 proxy with its address, port, optional credentials and, for SOCKS5, remote DNS.
- **Fullscreen Screenshots:** **F2** saves the frame in `screenshots/` in fullscreen as in a window.
