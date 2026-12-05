# Milestones

- **Offline Account Manager:** Added an in-game menu to save and switch between offline accounts without restarting Horizon.
- **Portable Windows Launcher:** Added `Run.exe` as the entry point for the portable build. It starts the game without showing a console window and keeps game data in the `game/` folder alongside the bundled `resources/`.
- **Extra Commands:** Added `horizon-command-extras` for commands specific to this fork. These commands are available in single-player and LAN worlds.
  - **`/gm <mode> [player]`** — Changes the game mode. Requires the same permission as `/gamemode` (level 2).
    - **`<mode>` (required):** `survival` or `0`, `creative` or `1`, `adventure` or `2`, `spectator` or `3`. Other values are invalid. Numeric shortcuts are available only with `/gm`.
    - **`[player]` (optional):** A player name or a selector that targets players, such as `@a`. If omitted, the command follows `/gamemode` and uses the executing player when there is one.
    - **Examples:** `/gm 1` sets your own mode to Creative; `/gm survival Alex` sets Alex's mode to Survival; `/gm 2 @a` sets all players to Adventure; `/execute as Alex run gm 3` sets Alex's mode to Spectator.
    - **`/coords`** — Available to any player without operator permissions. All forms use your own current block coordinates and dimension.
    - **`/coords`** shows your location only in your chat (e.g. `X: 120, Y: 64, Z: -350 · Nether`). Click the coordinates to copy `120 64 -350`.
    - **`/coords share <player>`** sends your location only to that online player. For example, `/coords share Alex` sends it to Alex; if Alex is offline or unknown, only you see the error.
    - **`/coords share`** posts your location in world chat for everyone in the LAN session. In single-player, only you see it.
